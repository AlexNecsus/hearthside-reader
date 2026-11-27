pub mod cache;
pub mod store;

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use image::ImageFormat;
use pdfium_render::prelude::*;
use serde::Serialize;

pub use store::{ReadingState, Store, ZoomMode};

use cache::{bucket_for_scale, bucket_scale, CacheKey, RenderCache};

/// Thread-safe handle to the loaded PDFium library. PDFium itself is not
/// thread-safe; the crate's `sync` feature guards every call with a global
/// mutex and marks the engine objects Send + Sync.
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    pub path: String,
    pub file_name: String,
    pub page_count: u16,
    pub page_width: f32,
    pub page_height: f32,
    pub state: Option<ReadingState>,
}

struct EngineDoc {
    id: String,
    document: PdfDocument<'static>,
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
    pub fn open(&self, path: Option<String>) -> Result<DocInfo, String> {
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/dev-book.pdf"),
        };
        if !path.exists() {
            return Err(format!("file not found: {}", path.display()));
        }

        let id = store::content_hash(&path)?;
        let document = pdfium()?
            .load_pdf_from_file(&path, None)
            .map_err(|e| format!("failed to open {}: {e}", path.display()))?;

        let pages = document.pages();
        let first = pages
            .first()
            .map_err(|_| "document has no pages".to_string())?;
        let page_count = pages.len();
        let (page_width, page_height) = (first.width().value, first.height().value);

        // Restored state survives renames via the content hash; clamp in case
        // the document shrank since it was last opened.
        let state = self.store.load_reading_state(&id).map(|mut s| {
            if s.last_page >= page_count {
                s.last_page = page_count - 1;
            }
            s
        });
        self.store
            .upsert_document(&id, &path.to_string_lossy(), page_count)?;

        let mut guard = self
            .doc
            .lock()
            .map_err(|_| "engine state poisoned".to_string())?;
        *guard = Some(EngineDoc {
            id,
            document,
            page_count,
        });
        drop(guard);
        self.cache
            .lock()
            .map_err(|_| "cache poisoned".to_string())?
            .clear();

        Ok(DocInfo {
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

    pub fn close(&self) {
        if let Ok(mut guard) = self.doc.lock() {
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

fn render_uncached(
    doc: &Arc<Mutex<Option<EngineDoc>>>,
    index: u16,
    bucket: u16,
) -> Result<Arc<Vec<u8>>, String> {
    let guard = doc.lock().map_err(|_| "engine state poisoned")?;
    let doc = guard.as_ref().ok_or("no document open")?;
    render_page_at(&doc.document, index, bucket_scale(bucket))
}

fn render_page_at(
    document: &PdfDocument,
    index: u16,
    scale: f32,
) -> Result<Arc<Vec<u8>>, String> {
    let page = document
        .pages()
        .get(index)
        .map_err(|_| format!("page {index} out of range"))?;

    let width = (page.width().value * scale).round().max(1.0) as i32;
    let height = (page.height().value * scale).round().max(1.0) as i32;

    let bitmap = page
        .render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(width)
                .set_target_height(height),
        )
        .map_err(|e| format!("render failed: {e}"))?;

    let mut png = Cursor::new(Vec::new());
    bitmap
        .as_image()
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(Arc::new(png.into_inner()))
}
