pub mod cache;
pub mod crash;
pub mod store;
pub mod text;

use std::cell::Cell;
use std::ffi::OsString;
use std::io::Cursor;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use image::ImageFormat;
use pdfium_render::prelude::*;
use serde::Serialize;

pub use store::{Bookmark, Highlight, ReadingState, Store, ZoomMode};
pub use text::TextPageInfo;

use cache::{bucket_for_scale, bucket_scale, CacheKey, RenderCache};

/// Environment variable that redirects the app's data directory. See
/// [`data_dir_override`].
pub const DATA_DIR_ENV: &str = "HEARTHSIDE_DATA_DIR";

/// Resolve the `HEARTHSIDE_DATA_DIR` value into a directory, if set.
///
/// This exists for tests (the e2e harness runs the real app against a
/// throwaway directory instead of the user's library) and for portable
/// installs that keep state beside the executable. It is not a security
/// boundary: anyone able to set the user's environment already controls the
/// process being launched, so honouring it adds no attack surface.
pub fn data_dir_override(var: Option<OsString>) -> Option<PathBuf> {
    let value = var?;
    // Empty means "no override", so callers can pass the variable through
    // without special-casing it.
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

/// Directory holding `library.db` and `crash.log`: the override when set,
/// otherwise `%APPDATA%/hearthside`.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_override(std::env::var_os(DATA_DIR_ENV))
        .or_else(|| dirs::data_dir().map(|d| d.join("hearthside")))
}

/// Process-wide serialization for all PDFium access. PDFium is not
/// thread-safe, and pdfium-render's `sync` feature only marks the types
/// Send + Sync — it does NOT serialize calls (its marshall mutex is taken
/// once at init and held, not per call; parallel tests segfaulted without
/// this). Every FFI interaction — load, render, text extraction, even
/// document/page drops — must hold this lock.
static PDFIUM_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn pdfium_lock() -> PdfiumGuard {
    let guard = PDFIUM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    HOLDS_PDFIUM_LOCK.with(|held| held.set(true));
    PdfiumGuard { _guard: guard }
}

thread_local! {
    /// Whether *this* thread holds PDFIUM_LOCK. A plain `try_lock` cannot
    /// tell "held by me" from "held by another thread that is rendering
    /// right now", and only the first makes closing a document safe.
    static HOLDS_PDFIUM_LOCK: Cell<bool> = const { Cell::new(false) };
}

/// PDFIUM_LOCK guard that also tracks per-thread ownership (see
/// [`LockedDocument`]). Hold it like a `MutexGuard`: `let _pdf = pdfium_lock();`
pub(crate) struct PdfiumGuard {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Drop for PdfiumGuard {
    fn drop(&mut self) {
        // Runs before `_guard` unlocks, so the flag never claims a lock
        // this thread no longer holds.
        HOLDS_PDFIUM_LOCK.with(|held| held.set(false));
    }
}

/// Drops of [`LockedDocument`] on a thread that did not hold PDFIUM_LOCK.
/// Expected to stay 0; exposed only so the hardening tests can observe it.
static UNLOCKED_DOCUMENT_DROPS: AtomicUsize = AtomicUsize::new(0);

/// A loaded document that is always closed under PDFIUM_LOCK:
/// `FPDF_CloseDocument` is FFI too, and PDFium is not thread-safe, so every
/// drop path must hold the lock (lock order: doc → PDFIUM_LOCK).
///
/// If a drop path forgot the lock, `Drop` takes it itself before closing
/// (taking it after `doc` keeps the established lock order) and counts the
/// miss, so tests still flag the faulty path. The check is in release builds
/// too: a thread-local read is negligible next to closing a document.
struct LockedDocument(ManuallyDrop<PdfDocument<'static>>);

impl LockedDocument {
    fn new(document: PdfDocument<'static>) -> Self {
        Self(ManuallyDrop::new(document))
    }
}

impl std::ops::Deref for LockedDocument {
    type Target = PdfDocument<'static>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for LockedDocument {
    fn drop(&mut self) {
        let _late_lock = if HOLDS_PDFIUM_LOCK.with(Cell::get) {
            None
        } else {
            UNLOCKED_DOCUMENT_DROPS.fetch_add(1, Ordering::Relaxed);
            #[cfg(debug_assertions)]
            eprintln!("warning: PdfDocument dropped without PDFIUM_LOCK; taking it now");
            Some(pdfium_lock())
        };
        // SAFETY: `drop` runs exactly once and `self.0` is never touched
        // afterwards; the document is closed while the lock is held.
        unsafe { ManuallyDrop::drop(&mut self.0) };
    }
}

/// Number of loaded documents dropped without PDFIUM_LOCK so far.
#[doc(hidden)]
pub fn unlocked_document_drops() -> usize {
    UNLOCKED_DOCUMENT_DROPS.load(Ordering::Relaxed)
}

/// Thread-safe handle to the loaded PDFium library (see PDFIUM_LOCK for how
/// calls are actually serialized).
static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

fn pdfium() -> Result<&'static Pdfium, String> {
    PDFIUM
        .get_or_init(|| {
            Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
                &pdfium_dir()?,
            ))
            .map(Pdfium::new)
            .map_err(|e| format!("failed to load PDFium: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Locate the directory containing the platform PDFium library.
/// Release builds: `<exe dir>/pdfium/` (bundled resource). Dev builds:
/// `src-tauri/pdfium/` (populated by tools/fetch-pdfium.sh).
fn pdfium_dir() -> Result<PathBuf, String> {
    if let Ok(exe) = std::env::current_exe() {
        let beside_exe = exe
            .parent()
            .expect("executable has no parent directory")
            .join("pdfium");
        if beside_exe.join(Pdfium::pdfium_platform_library_name()).exists() {
            return Ok(beside_exe);
        }
    }
    let dev_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pdfium");
    if dev_dir.join(Pdfium::pdfium_platform_library_name()).exists() {
        return Ok(dev_dir);
    }
    Err("PDFium library not found — run tools/fetch-pdfium.sh".into())
}

const CACHE_CAP_BYTES: usize = 256 * 1024 * 1024;
/// Prefetch runs on ad-hoc threads (PDFium calls serialize on the library
/// mutex anyway); cap them so rapid page turns don't pile up renders for
/// pages the user has already moved past.
const MAX_PREFETCH_THREADS: usize = 2;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    /// Content hash identifying the document (stable across renames).
    pub id: String,
    pub path: String,
    pub file_name: String,
    pub page_count: u16,
    pub page_width: f32,
    pub page_height: f32,
    pub state: Option<ReadingState>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDocInfo {
    pub id: String,
    pub path: String,
    pub file_name: String,
    pub page_count: u16,
    pub last_page: u16,
    pub bookmark_count: i64,
    pub bookmark_color: Option<String>,
    pub exists: bool,
}

struct EngineDoc {
    id: String,
    document: LockedDocument,
    page_count: u16,
}

pub struct EngineState {
    doc: Arc<Mutex<Option<EngineDoc>>>,
    cache: Arc<Mutex<RenderCache>>,
    store: Store,
    prefetch_in_flight: Arc<AtomicUsize>,
}

impl EngineState {
    pub fn new() -> Result<Self, String> {
        Ok(Self::with_store(Store::open()?))
    }

    pub fn with_store(store: Store) -> Self {
        EngineState {
            doc: Arc::new(Mutex::new(None)),
            cache: Arc::new(Mutex::new(RenderCache::new(CACHE_CAP_BYTES))),
            store,
            prefetch_in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Opens `path`, or the bundled development book when `None`. Replaces any
    /// currently open document and clears the render cache.
    ///
    /// Encrypted documents fail with the marker strings `password-required`
    /// (no password given) or `password-wrong` — the frontend turns those into
    /// an unlock prompt.
    pub fn open(&self, path: Option<String>, password: Option<String>) -> Result<DocInfo, String> {
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/dev-book.pdf"),
        };
        if !path.exists() {
            return Err(format!("file not found: {}", path.display()));
        }

        let id = store::content_hash(&path)?;
        let (document, page_count, page_width, page_height) = {
            let _pdf = pdfium_lock();
            // Lazy file-based loading for the common case. The file loader
            // borrows the password for the document's whole lifetime, so the
            // password path loads owned bytes instead (password is only
            // needed during the call).
            let document = match &password {
                None => pdfium()?.load_pdf_from_file(&path, None),
                Some(pw) => {
                    let bytes = std::fs::read(&path)
                        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                    pdfium()?.load_pdf_from_byte_vec(bytes, Some(pw))
                }
            }
            .map_err(|e| match &e {
                PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                    if password.is_some() {
                        "password-wrong".to_string()
                    } else {
                        "password-required".to_string()
                    }
                }
                _ => format!("failed to open {}: {e}", path.display()),
            })?;
            let document = LockedDocument::new(document);

            let (page_count, page_width, page_height) = {
                let pages = document.pages();
                let first = pages
                    .first()
                    .map_err(|_| "document has no pages".to_string())?;
                (pages.len(), first.width().value, first.height().value)
            };
            (document, page_count, page_width, page_height)
        };

        // Restored state survives renames via the content hash; clamp in case
        // the document shrank since it was last opened.
        let state = self.store.load_reading_state(&id).map(|mut s| {
            if s.last_page >= page_count {
                s.last_page = page_count - 1;
            }
            s
        });
        // Every early return from here on must drop `document` while holding
        // PDFIUM_LOCK (FPDF_CloseDocument is FFI and PDFium is not
        // thread-safe) — hence the explicit drops instead of `?`.
        if let Err(e) = self
            .store
            .upsert_document(&id, &path.to_string_lossy(), page_count)
        {
            let _pdf = pdfium_lock();
            drop(document);
            return Err(e);
        }

        let mut guard = match self.doc.lock() {
            Ok(g) => g,
            Err(_) => {
                let _pdf = pdfium_lock();
                drop(document);
                return Err("engine state poisoned".to_string());
            }
        };
        // Replacing the doc drops the old one — FPDF_CloseDocument is FFI
        // too, so take the lock (order: doc → PDFIUM_LOCK).
        let _pdf = pdfium_lock();
        *guard = Some(EngineDoc {
            id: id.clone(),
            document,
            page_count,
        });
        drop(guard);
        drop(_pdf);
        self.cache
            .lock()
            .map_err(|_| "cache poisoned".to_string())?
            .clear();

        Ok(DocInfo {
            id,
            path: path.to_string_lossy().into_owned(),
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            page_count,
            page_width,
            page_height,
            state,
        })
    }

    /// Renders page `index` at `scale` (1.0 = CSS pixels equal PDF points),
    /// serving from the LRU cache when possible and prefetching neighbouring
    /// pages in the background. Returns PNG bytes.
    pub fn render_page_png(&self, index: u16, scale: f32) -> Result<Arc<Vec<u8>>, String> {
        // Callers pass JS numbers through IPC; reject NaN/inf instead of
        // letting them reach the size arithmetic (clamp would mask them).
        if !scale.is_finite() {
            return Err(format!("invalid render scale: {scale}"));
        }
        let scale = scale.clamp(0.25, 4.0);
        let bucket = bucket_for_scale(scale);
        let key: CacheKey = (index, bucket);

        if let Some(hit) = self
            .cache
            .lock()
            .map_err(|_| "cache poisoned".to_string())?
            .get(&key)
        {
            return Ok(hit);
        }

        let png = render_uncached(&self.doc, index, bucket)?;
        self.cache
            .lock()
            .map_err(|_| "cache poisoned".to_string())?
            .insert(key, (*png).clone());
        self.spawn_prefetch(index, bucket);
        Ok(png)
    }

    fn spawn_prefetch(&self, index: u16, bucket: u16) {
        if self
            .prefetch_in_flight
            .fetch_add(1, Ordering::Relaxed)
            >= MAX_PREFETCH_THREADS
        {
            self.prefetch_in_flight.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        let doc = Arc::clone(&self.doc);
        let cache = Arc::clone(&self.cache);
        let counter = Arc::clone(&self.prefetch_in_flight);
        thread::spawn(move || {
            // Most likely next reads first.
            for offset in [1i32, -1, 2, -2] {
                let target = index as i32 + offset;
                if target < 0 {
                    continue;
                }
                let target = target as u16;
                let key = (target, bucket);
                {
                    let mut c = match cache.lock() {
                        Ok(c) => c,
                        Err(_) => break,
                    };
                    if c.get(&key).is_some() {
                        continue;
                    }
                }
                let rendered = {
                    let guard = match doc.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    match guard.as_ref() {
                        Some(d) if target < d.page_count => {
                            render_page_at(&d.document, target, bucket_scale(bucket)).ok()
                        }
                        _ => None,
                    }
                };
                if let Some(png) = rendered {
                    if let Ok(mut c) = cache.lock() {
                        c.insert(key, (*png).clone());
                    }
                }
            }
            counter.fetch_sub(1, Ordering::Relaxed);
        });
    }

    /// Persists the reading position immediately (a 1-row UPDATE is cheap
    /// even on every page turn, so no debounce is needed).
    pub fn set_reading_state(
        &self,
        page: u16,
        zoom_mode: ZoomMode,
        zoom_scale: f32,
    ) -> Result<(), String> {
        let id = {
            let guard = self
                .doc
                .lock()
                .map_err(|_| "engine state poisoned".to_string())?;
            match guard.as_ref() {
                Some(d) => d.id.clone(),
                None => return Ok(()), // no document open; nothing to save
            }
        };
        self.store.save_reading_state(
            &id,
            &ReadingState {
                last_page: page,
                zoom_mode,
                zoom_scale,
            },
        )
    }

    /// Extracts the text layer for a page: positioned lines in displayed page
    /// coordinates for the frontend selection overlay.
    pub fn get_text_page(&self, index: u16) -> Result<TextPageInfo, String> {
        let guard = self
            .doc
            .lock()
            .map_err(|_| "engine state poisoned".to_string())?;
        let doc = guard.as_ref().ok_or("no document open")?;
        text::extract_text_page(&doc.document, index)
    }

    fn current_doc_id(&self) -> Result<String, String> {
        self.doc
            .lock()
            .map_err(|_| "engine state poisoned".to_string())?
            .as_ref()
            .map(|d| d.id.clone())
            .ok_or_else(|| "no document open".to_string())
    }

    /// Auto-caption for a bookmark: first text line of the page.
    fn page_caption(&self, page: u16) -> String {
        self.get_text_page(page)
            .ok()
            .and_then(|tp| {
                tp.lines
                    .iter()
                    .map(|l| l.text.trim())
                    .find(|t| !t.is_empty())
                    .map(|t| t.chars().take(80).collect::<String>())
            })
            .unwrap_or_default()
    }

    /// Returns true if the bookmark was added, false if removed.
    pub fn toggle_bookmark(&self, page: u16, color: Option<String>) -> Result<bool, String> {
        let id = self.current_doc_id()?;
        let exists = self
            .store
            .list_bookmarks(&id)?
            .iter()
            .any(|b| b.page == page);
        let color = color.unwrap_or_else(|| "lavender".to_string());
        let caption = if exists {
            String::new()
        } else {
            self.page_caption(page)
        };
        self.store.toggle_bookmark(&id, page, &color, &caption)
    }

    pub fn list_bookmarks(&self) -> Result<Vec<Bookmark>, String> {
        let id = self.current_doc_id()?;
        self.store.list_bookmarks(&id)
    }

    pub fn set_bookmark_color(&self, page: u16, color: String) -> Result<(), String> {
        let id = self.current_doc_id()?;
        self.store.set_bookmark_color(&id, page, &color)
    }

    pub fn set_bookmark_label(&self, page: u16, label: Option<String>) -> Result<(), String> {
        let id = self.current_doc_id()?;
        self.store.set_bookmark_label(&id, page, label.as_deref())
    }

    pub fn add_highlight(
        &self,
        page: u16,
        color: String,
        quads: Vec<[f32; 4]>,
        text: String,
    ) -> Result<i64, String> {
        let id = self.current_doc_id()?;
        self.store.add_highlight(&id, page, &color, &quads, &text)
    }

    pub fn remove_highlight(&self, highlight_id: i64) -> Result<(), String> {
        let id = self.current_doc_id()?;
        self.store.remove_highlight(&id, highlight_id)
    }

    pub fn list_highlights(&self) -> Result<Vec<Highlight>, String> {
        let id = self.current_doc_id()?;
        self.store.list_highlights(&id)
    }

    /// Recent documents for the shelf view, most recently opened first.
    pub fn list_recent_documents(&self) -> Result<Vec<RecentDocInfo>, String> {
        Ok(self
            .store
            .list_recent_documents(50)?
            .into_iter()
            .map(|d| {
                let path = PathBuf::from(&d.path);
                RecentDocInfo {
                    id: d.id,
                    file_name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    exists: path.exists(),
                    path: d.path,
                    page_count: d.page_count,
                    last_page: d.last_page,
                    bookmark_count: d.bookmark_count,
                    bookmark_color: d.bookmark_color,
                }
            })
            .collect())
    }

    pub fn close(&self) {
        if let Ok(mut guard) = self.doc.lock() {
            let _pdf = pdfium_lock();
            *guard = None;
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.store.get_setting(key)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.store.set_setting(key, value)
    }

    #[doc(hidden)]
    pub fn cached_page_count(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }
}

impl Drop for EngineState {
    /// A prefetch thread may hold the last `Arc` clone of `doc`; whichever
    /// drops the `EngineDoc` last must still close the document under
    /// PDFIUM_LOCK. Taking `doc` before PDFIUM_LOCK keeps the established
    /// lock order (a prefetch thread holds `doc` while it takes PDFIUM_LOCK).
    fn drop(&mut self) {
        let mut guard = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        let _pdf = pdfium_lock();
        *guard = None;
    }
}

fn render_uncached(
    doc: &Arc<Mutex<Option<EngineDoc>>>,
    index: u16,
    bucket: u16,
) -> Result<Arc<Vec<u8>>, String> {
    let guard = doc.lock().map_err(|_| "engine state poisoned")?;
    let doc = guard.as_ref().ok_or("no document open")?;
    render_page_at(&doc.document, index, bucket_scale(bucket))
}

/// Hard cap for one rendered side, in pixels. Page dimensions come from the
/// untrusted PDF, so without a budget a huge MediaBox makes PDFium allocate a
/// multi-GB bitmap (and `as_image()` + PNG encoding allocate more) — merely
/// opening a document could OOM us through prefetch.
const MAX_RENDER_SIDE: f64 = 16_384.0;
/// Hard cap for width × height (≈200 MB as RGBA).
const MAX_RENDER_PIXELS: f64 = 50_000_000.0;
/// Smallest page side we render, in points (the PDF spec's minimum is 3).
/// pdfium-render turns a target width back into a scale factor in f32
/// (target / page width), so a subnormal page width would make that factor
/// infinite and the reconstructed bitmap width i32::MAX.
const MIN_PAGE_SIDE_PT: f64 = 1.0;

fn render_page_at(
    document: &PdfDocument,
    index: u16,
    scale: f32,
) -> Result<Arc<Vec<u8>>, String> {
    let image = {
        let _pdf = pdfium_lock();
        let page = document
            .pages()
            .get(index)
            .map_err(|_| format!("page {index} out of range"))?;

        // Validate untrusted page geometry in f64 before any allocation.
        let page_w = f64::from(page.width().value);
        let page_h = f64::from(page.height().value);
        let scale = f64::from(scale);
        // Written so that NaN fails the check too.
        let side_ok = |s: f64| s.is_finite() && s >= MIN_PAGE_SIDE_PT;
        if !side_ok(page_w) || !side_ok(page_h) {
            return Err(format!("page {index} has invalid dimensions"));
        }
        if !scale.is_finite() || scale <= 0.0 {
            return Err(format!("invalid render scale: {scale}"));
        }

        // Downscale proportionally (never upscale) to fit the budget, so a
        // pathological page still renders — just at lower resolution.
        let want_w = page_w * scale;
        let want_h = page_h * scale;
        // Computing each ratio separately (instead of want_w * want_h)
        // avoids overflow to inf for absurd pages.
        let down = (MAX_RENDER_SIDE / want_w)
            .min(MAX_RENDER_SIDE / want_h)
            .min((MAX_RENDER_PIXELS / want_w / want_h).sqrt())
            .min(1.0);
        // floor() keeps the rounded size inside the budget; `max(1.0)` also
        // absorbs the inf*0 = NaN case for extreme dimensions.
        let width = (want_w * down).floor().max(1.0).min(MAX_RENDER_SIDE) as i32;
        let height = (want_h * down).floor().max(1.0).min(MAX_RENDER_SIDE) as i32;

        let bitmap = page
            .render_with_config(
                &PdfRenderConfig::new()
                    .set_target_width(width)
                    .set_target_height(height),
            )
            .map_err(|e| format!("render failed: {e}"))?;
        bitmap.as_image() // plain buffer copy, but keep it inside the lock
    };

    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(Arc::new(png.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_override_is_ignored() {
        assert_eq!(data_dir_override(None), None);
    }

    #[test]
    fn empty_override_is_ignored() {
        assert_eq!(data_dir_override(Some(OsString::new())), None);
    }

    #[test]
    fn non_empty_override_is_used_verbatim() {
        let raw = if cfg!(windows) {
            r"C:\Users\tester\AppData\Local\Temp\hearthside-e2e"
        } else {
            "/tmp/hearthside-e2e"
        };
        assert_eq!(
            data_dir_override(Some(OsString::from(raw))),
            Some(PathBuf::from(raw))
        );
    }

    #[test]
    fn relative_override_is_not_resolved_against_cwd() {
        // The harness passes absolute paths; keep the resolver pure.
        let path = PathBuf::from("hearthside-data");
        assert_eq!(
            data_dir_override(Some(path.clone().into_os_string())),
            Some(path)
        );
    }
}
