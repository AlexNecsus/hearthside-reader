use tauri::ipc::Response;
use tauri::State;

use crate::engine::{Bookmark, DocInfo, EngineState, Highlight, RecentDocInfo, TextPageInfo, ZoomMode};

// Commands are async so PDFium/SQLite work runs on the async runtime's
// worker threads — never on the webview's UI thread (MVP criterion 3).

#[tauri::command]
pub async fn open_document(
    state: State<'_, EngineState>,
    path: Option<String>,
    password: Option<String>,
) -> Result<DocInfo, String> {
    state.open(path, password)
}

/// Returns the rendered page as PNG bytes (delivered to the frontend as a
/// Uint8Array, avoiding base64/JSON overhead). Served from the render cache
/// when possible.
#[tauri::command]
pub async fn render_page(
    state: State<'_, EngineState>,
    index: u16,
    scale: f32,
) -> Result<Response, String> {
    state
        .render_page_png(index, scale)
        .map(|png| Response::new((*png).clone()))
}

/// Text layer for the selection overlay: positioned lines in page points.
#[tauri::command]
pub async fn get_text_page(
    state: State<'_, EngineState>,
    index: u16,
) -> Result<TextPageInfo, String> {
    state.get_text_page(index)
}

#[tauri::command]
pub async fn set_reading_state(
    state: State<'_, EngineState>,
    page: u16,
    zoom_mode: ZoomMode,
    zoom_scale: f32,
) -> Result<(), String> {
    state.set_reading_state(page, zoom_mode, zoom_scale)
}

#[tauri::command]
pub async fn close_document(state: State<'_, EngineState>) -> Result<(), String> {
    state.close();
    Ok(())
}

#[tauri::command]
pub async fn get_setting(
    state: State<'_, EngineState>,
    key: String,
) -> Result<Option<String>, String> {
    Ok(state.get_setting(&key))
}

#[tauri::command]
pub async fn set_setting(
    state: State<'_, EngineState>,
    key: String,
    value: String,
) -> Result<(), String> {
    state.set_setting(&key, &value)
}

// --- Annotations (bookmarks & highlights) ---

/// Toggles a bookmark on `page`. Returns true if added, false if removed.
#[tauri::command]
pub async fn toggle_bookmark(
    state: State<'_, EngineState>,
    page: u16,
    color: Option<String>,
) -> Result<bool, String> {
    state.toggle_bookmark(page, color)
}

#[tauri::command]
pub async fn list_bookmarks(state: State<'_, EngineState>) -> Result<Vec<Bookmark>, String> {
    state.list_bookmarks()
}

#[tauri::command]
pub async fn set_bookmark_color(
    state: State<'_, EngineState>,
    page: u16,
    color: String,
) -> Result<(), String> {
    state.set_bookmark_color(page, color)
}

#[tauri::command]
pub async fn set_bookmark_label(
    state: State<'_, EngineState>,
    page: u16,
    label: Option<String>,
) -> Result<(), String> {
    state.set_bookmark_label(page, label)
}

/// `quads` are `[x, y, width, height]` in unrotated page points.
#[tauri::command]
pub async fn add_highlight(
    state: State<'_, EngineState>,
    page: u16,
    color: String,
    quads: Vec<[f32; 4]>,
    text: String,
) -> Result<i64, String> {
    state.add_highlight(page, color, quads, text)
}

#[tauri::command]
pub async fn remove_highlight(
    state: State<'_, EngineState>,
    id: i64,
) -> Result<(), String> {
    state.remove_highlight(id)
}

#[tauri::command]
pub async fn list_highlights(state: State<'_, EngineState>) -> Result<Vec<Highlight>, String> {
    state.list_highlights()
}

/// Recent documents for the shelf view (most recently opened first).
#[tauri::command]
pub async fn list_recent_documents(
    state: State<'_, EngineState>,
) -> Result<Vec<RecentDocInfo>, String> {
    state.list_recent_documents()
}

/// This window's slot number (1..=5), claimed at startup via a named
/// mutex. None means all slots were taken — the frontend shows the
/// window-cap notice and closes itself.
#[tauri::command]
pub async fn window_slot() -> Result<Option<u16>, String> {
    Ok(crate::instance::slot())
}
