mod auth;
mod commands;
pub mod engine;
mod instance;
#[cfg(test)]
pub(crate) mod test_support;

use std::path::Path;

use auth::TokenRegistry;
use engine::EngineState;
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    engine::crash::install_hook();
    instance::claim();
    // A shell launch / "Open with…" names the document as the first argument.
    // Mint its token before the webview exists, resolving a relative argument
    // against this startup cwd (so a later chdir cannot retarget it). The
    // frontend can ask for that one token at boot, but never name a file.
    let tokens = TokenRegistry::new();
    if let Some(arg) = std::env::args_os().nth(1) {
        let cwd = std::env::current_dir().unwrap_or_default();
        tokens.set_startup(Path::new(&arg), &cwd);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(EngineState::new().expect("failed to initialize engine"))
        .manage(tokens)
        .on_window_event(|window, event| {
            // OS drops are handled here instead of trusting the JS-facing
            // `tauri://drag-drop` payload (which any script in the webview
            // could read or fabricate). The dropped file's token is minted
            // first, then announced via `open-requested`, which is the only
            // drop path the frontend listens to. Tauri delivers its own
            // `tauri://drag-drop` event from a window handler that runs
            // before this one, but that delivery is queued for the webview
            // (eval), while this listener runs synchronously in the same
            // main-thread callback — so even a page listening to the raw
            // event cannot get an invoke processed before the mint.
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                let tokens = window.state::<TokenRegistry>();
                let chosen = paths
                    .iter()
                    .find(|path| auth::is_pdf(path))
                    .and_then(|path| tokens.mint(path).ok());
                // None = the drop contained no openable PDF (the frontend
                // shows its "Drop a PDF file" hint).
                let _ = window.emit("open-requested", chosen);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_token,
            commands::open_sample,
            commands::pick_document,
            commands::open_recent,
            commands::take_startup_document,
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
