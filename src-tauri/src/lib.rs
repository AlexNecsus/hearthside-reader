mod commands;
pub mod engine;
mod instance;

use engine::EngineState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    engine::crash::install_hook();
    instance::claim();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(EngineState::new().expect("failed to initialize engine"))
        .invoke_handler(tauri::generate_handler![
            commands::open_document,
            commands::render_page,
            commands::close_document,
            commands::set_reading_state,
            commands::get_setting,
            commands::set_setting,
            commands::get_text_page,
            commands::toggle_bookmark,
            commands::list_bookmarks,
            commands::set_bookmark_color,
            commands::set_bookmark_label,
            commands::add_highlight,
            commands::remove_highlight,
            commands::list_highlights,
            commands::list_recent_documents,
            commands::window_slot,
        ])
        .run(tauri::generate_context!())
        .expect("error while running hearthside");
}
