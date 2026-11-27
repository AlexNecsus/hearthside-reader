mod commands;
pub mod engine;

use engine::EngineState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(EngineState::default())
        .invoke_handler(tauri::generate_handler![
            commands::open_document,
            commands::render_page,
            commands::close_document,
        ])
        .run(tauri::generate_context!())
        .expect("error while running hearthside");
}
