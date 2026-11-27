use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use image::ImageFormat;
use pdfium_render::prelude::*;
use serde::Serialize;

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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    pub path: String,
    pub page_count: u16,
    pub page_width: f32,
    pub page_height: f32,
}

#[derive(Default)]
pub struct EngineState {
    inner: Mutex<Option<EngineDoc>>,
}

struct EngineDoc {
    document: PdfDocument<'static>,
}

impl EngineState {
    /// Opens `path`, or the bundled development book when `None`. Replaces any
    /// currently open document.
    pub fn open(&self, path: Option<String>) -> Result<DocInfo, String> {
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/dev-book.pdf"),
        };
        let document = pdfium()?
            .load_pdf_from_file(&path, None)
            .map_err(|e| format!("failed to open {}: {e}", path.display()))?;

        let pages = document.pages();
        let first = pages
            .first()
            .map_err(|_| "document has no pages".to_string())?;
        let info = DocInfo {
            path: path.to_string_lossy().into_owned(),
            page_count: pages.len(),
            page_width: first.width().value,
            page_height: first.height().value,
        };

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "engine state poisoned".to_string())?;
        *guard = Some(EngineDoc { document });
        Ok(info)
    }

    /// Renders page `index` at `scale` (1.0 = CSS pixels equal PDF points)
    /// and returns the page as PNG bytes.
    pub fn render_page_png(&self, index: u16, scale: f32) -> Result<Vec<u8>, String> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| "engine state poisoned".to_string())?;
        let doc = guard.as_ref().ok_or("no document open")?;

        let page = doc
            .document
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
        Ok(png.into_inner())
    }

    pub fn close(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }
}
