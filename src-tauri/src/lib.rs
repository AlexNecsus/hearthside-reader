mod commands;
pub mod engine;
mod instance;

use engine::EngineState;
use tauri::Manager;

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
        .setup(|app| {
            // Each instance needs its own WebView2 user data folder: UDFs
            // are exclusive per process, but Tauri's default is shared —
            // the second instance crashed at webview creation (crash.log
            // 0x8007139F). Per-slot dirs stay unique by the same mutex
            // guarantee that assigns slots; capped instances get a temp dir.
            let suffix = match crate::instance::slot() {
                Some(n) => format!("instance-{n}"),
                None => format!("cap-{}", std::process::id()),
            };
            // Test/portable runs keep the WebView2 profile inside the same
            // throwaway data dir as library.db and crash.log.
            let data_dir = match engine::data_dir_override(std::env::var_os(engine::DATA_DIR_ENV)) {
                Some(root) => root.join("webview").join(&suffix),
                None => app.path().app_local_data_dir().map(|d| d.join(suffix))?,
            };
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
                .title("Hearthside Reader")
                .inner_size(1100.0, 760.0)
                .min_inner_size(640.0, 480.0)
                .data_directory(data_dir)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running hearthside");
}
