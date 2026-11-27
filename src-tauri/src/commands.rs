use tauri::ipc::Response;
use tauri::State;

use crate::engine::{DocInfo, EngineState};

#[tauri::command]
pub fn open_document(state: State<'_, EngineState>, path: Option<String>) -> Result<DocInfo, String> {
    state.open(path)
}

/// Returns the rendered page as PNG bytes (delivered to the frontend as a
/// Uint8Array, avoiding base64/JSON overhead).
#[tauri::command]
pub fn render_page(
    state: State<'_, EngineState>,
    index: u16,
    scale: f32,
) -> Result<Response, String> {
    state.render_page_png(index, scale).map(Response::new)
}

#[tauri::command]
pub fn close_document(state: State<'_, EngineState>) {
    state.close()
}
