use tauri::ipc::Response;
use tauri::State;

use crate::engine::{DocInfo, EngineState, TextPageInfo, ZoomMode};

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
