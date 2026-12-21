mod auth;
mod commands;
pub mod engine;
mod instance;
#[cfg(test)]
pub(crate) mod test_support;
pub mod share;

use std::path::Path;

use auth::TokenRegistry;
use engine::EngineState;
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    engine::crash::install_hook();
    // A shell launch / "Open with…" names the document as the first argument.
    // Mint its token before the webview exists, resolving a relative argument
    // against this startup cwd (so a later chdir cannot retarget it). The
    // frontend can ask for that one token at boot, but never name a file.
    let tokens = TokenRegistry::new();
    if let Some(arg) = std::env::args_os().nth(1) {
        let cwd = std::env::current_dir().unwrap_or_default();
        tokens.set_startup(Path::new(&arg), &cwd);
    }
    // Settle the one-time move from the old roaming location and open the
    // store: fallbacks never create a database, and a migration still running
    // elsewhere stops startup (the user was told to retry).
    let Some((store, migration_lock)) =
        engine::migrate::open_session_store().expect("failed to initialize engine")
    else {
        return;
    };
    let engine_state = EngineState::with_store(store);
    // The migration lock is held from the location decision through the
    // store open, so another window cannot move the library in between.
    // Now that the session's engine state exists, it can go.
    drop(migration_lock);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(engine_state)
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
            commands::remove_document,
            commands::restore_document,
            commands::migration_notice,
            commands::window_slot,
            commands::share_document,
            commands::share_recent,
            commands::get_third_party_notices,
        ])
        .setup(|app| {
            // The engine resolves the bundled sample book (and only that)
            // through the resource dir, which is correct on every install;
            // dev builds fall back to the source asset when it is empty.
            engine::set_resource_dir(app.path().resource_dir().ok());
            // Each instance needs its own WebView2 user data folder: UDFs
            // are exclusive per process, but Tauri's default is shared —
            // the second instance crashed at webview creation (crash.log
            // 0x8007139F). Per-slot dirs stay unique because the slot lock
            // file is held for the process lifetime (instance.rs); capped
            // instances get a pid-unique temp dir. Test/portable runs keep
            // both inside the same throwaway data dir as library.db.
            let webview_root =
                match engine::data_dir_override(std::env::var_os(engine::DATA_DIR_ENV)) {
                    Some(root) => root.join("webview"),
                    None => app.path().app_local_data_dir()?,
                };
            let claim = instance::claim(&webview_root.join("slots"));
            // No hard cap anymore: past WARN_THRESHOLD the frontend only
            // shows a performance toast. An I/O error while claiming is not a
            // full house either: log it and run with a throwaway profile.
            // Slot folders are named `window-N`, not `instance-N`: an old
            // build (named mutexes) can run at the same time and still use
            // instance-N, and two processes must never share a UDF. Nothing
            // is stored in the WebView2 profile, so a fresh folder is
            // harmless; old instance-* folders are left alone because a
            // running old build may still use them.
            let suffix = match claim {
                instance::ClaimResult::Slot(guard) => format!("window-{}", guard.number()),
                instance::ClaimResult::Full => format!("cap-{}", std::process::id()),
                instance::ClaimResult::Unavailable(error) => {
                    eprintln!("warning: window slot unavailable: {error}");
                    format!("unavailable-{}", std::process::id())
                }
            };
            let data_dir = webview_root.join(&suffix);
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("Hearthside Reader")
            .inner_size(1100.0, 760.0)
            .min_inner_size(640.0, 480.0)
            .data_directory(data_dir)
            .build()?;
            // Replace WebView2's URL-sharing menu entry with one that shares
            // the open PDF through the Windows Share sheet.
            share::install_context_menu(&window)?;
            // Drop the window's DataRequested registration and its payload
            // when the window goes away instead of keeping them for the
            // process lifetime.
            share::release_on_destroy(&window);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running hearthside");
}
