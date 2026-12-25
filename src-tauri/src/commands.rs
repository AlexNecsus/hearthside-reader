use std::path::PathBuf;

use tauri::ipc::Response;
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::auth::{ChosenDocument, TokenRegistry};
use crate::engine::{Bookmark, DocInfo, EngineState, Highlight, RecentDocInfo, TextPageInfo, ZoomMode};

// Commands are async so PDFium/SQLite work runs on the async runtime's
// worker threads — never on the webview's UI thread (MVP criterion 3).

/// Opens the document behind a token minted when the user chose it (native
/// picker, OS drop, command line). Unknown tokens are refused here, before
/// the engine touches any path: no filesystem access, one generic message.
///
/// The registry keeps tokens for the process lifetime, so a password retry
/// re-invokes this command with the same token.
#[tauri::command]
pub async fn open_token(
    state: State<'_, EngineState>,
    tokens: State<'_, TokenRegistry>,
    token: String,
    password: Option<String>,
) -> Result<DocInfo, String> {
    let path = tokens.resolve(&token)?;
    state.open_path(path, password)
}

/// Opens the bundled sample book. It ships with the app, so it is the one
/// document that needs no user choice — and no path ever comes from IPC.
#[tauri::command]
pub async fn open_sample(state: State<'_, EngineState>) -> Result<DocInfo, String> {
    state.open(None, None)
}

/// Native file picker, moved into Rust so the chosen path becomes a token
/// before the webview learns anything. The frontend opens the returned token
/// through the normal `open_token` flow.
#[tauri::command]
pub async fn pick_document(
    window: tauri::WebviewWindow,
    tokens: State<'_, TokenRegistry>,
) -> Result<Option<ChosenDocument>, String> {
    // Parent it to the calling window like the JS dialog API did, so the
    // picker stays modal to the reader instead of floating free.
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .add_filter("PDF", &["pdf"])
        .blocking_pick_file();
    let Some(file) = picked else {
        return Ok(None); // user cancelled
    };
    let path = file
        .into_path()
        .map_err(|e| format!("invalid picked path: {e}"))?;
    // Mint now: the webview only ever sees the opaque token.
    Ok(Some(tokens.mint(&path)?))
}

/// Opens a shelf book by library id. The path comes from the user's own
/// library, never from the webview; the id is only a lookup key, and a
/// password retry repeats it.
#[tauri::command]
pub async fn open_recent(
    state: State<'_, EngineState>,
    id: String,
    password: Option<String>,
) -> Result<DocInfo, String> {
    // Legacy rows may hold a relative path; `recent_path` refuses those
    // rather than resolving them against this process's cwd (which could
    // open a file the user never chose).
    let path = state.recent_path(&id)?;
    state.open_path(path, password)
}

/// The document named on the command line (`hearthside.exe <file.pdf>`, also
/// how "Open with…" launches us), handed out once at frontend boot as
/// `{ token, fileName }`. The token was minted at startup against the
/// startup cwd, so it names exactly one file.
#[tauri::command]
pub async fn take_startup_document(
    tokens: State<'_, TokenRegistry>,
) -> Result<Option<ChosenDocument>, String> {
    Ok(tokens.take_startup())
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

/// One-line notice for the shelf when startup left data from an older build
/// alone (see `engine::migrate`). `None` in the normal case.
#[tauri::command]
pub async fn migration_notice() -> Option<String> {
    crate::engine::migrate::notice()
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

/// Removes a document and its bookmarks/highlights from the shelf (one
/// transaction). The file on disk is never touched. The undo payload holds
/// the file's path, so it stays in this process: the page gets nothing back
/// and undoes the removal by library id.
#[tauri::command]
pub async fn remove_document(
    state: State<'_, EngineState>,
    id: String,
) -> Result<(), String> {
    state.remove_document(&id)
}

/// Puts back a document this window removed (undo of [`remove_document`]).
/// Accepts only an id: a row supplied by the page could name any file, which
/// `open_recent` would then open.
#[tauri::command]
pub async fn restore_document(
    state: State<'_, EngineState>,
    id: String,
) -> Result<(), String> {
    state.restore_document(&id)
}

/// This window's slot number (unbounded in practice — scanned up to
/// SLOT_SCAN_BOUND), claimed at startup by holding a
/// per-user lock file. The frontend must tell two "no slot" cases apart:
/// `full` means every scanned slot is held (run unnumbered, there is no cap);
/// `slot: null, full: false` means claiming failed for another reason (I/O
/// error is in `error`) and the window should run normally.
#[derive(serde::Serialize)]
pub struct WindowSlot {
    slot: Option<u16>,
    full: bool,
    error: Option<String>,
}

#[tauri::command]
pub async fn window_slot() -> Result<WindowSlot, String> {
    Ok(match crate::instance::status() {
        Some(claim) => WindowSlot {
            slot: claim.slot(),
            full: claim.full(),
            error: claim.error().map(str::to_owned),
        },
        None => WindowSlot {
            slot: None,
            full: false,
            error: Some("window slot was never claimed".into()),
        },
    })
}

/// Shares the open PDF through the Windows Share sheet. With
/// `HEARTHSIDE_SHARE_DRY_RUN=1` the same data package is built but its
/// contents are returned instead of showing the sheet.
///
/// The share path blocks while WinRT resolves the file, so it runs on the
/// blocking pool rather than an async worker.
#[tauri::command]
pub async fn share_document(
    app: tauri::AppHandle,
) -> Result<crate::share::ShareInfo, String> {
    tauri::async_runtime::spawn_blocking(move || crate::share::share_document(&app))
        .await
        .map_err(|error| format!("share task failed: {error}"))?
}

/// Shares a book from the shelf by its library id, without opening it. The
/// path is resolved from the store, so the webview cannot point sharing at
/// an arbitrary file.
#[tauri::command]
pub async fn share_recent(
    app: tauri::AppHandle,
    id: String,
) -> Result<crate::share::ShareInfo, String> {
    tauri::async_runtime::spawn_blocking(move || crate::share::share_recent(&app, &id))
        .await
        .map_err(|error| format!("share task failed: {error}"))?
}

/// The third-party license notices shipped with the installer (bundled
/// resource). Installed and built apps have it in the resource directory
/// beside the executable; `tauri dev` does not copy resources, so fall back
/// to the source-tree file.
#[tauri::command]
pub async fn get_third_party_notices(app: tauri::AppHandle) -> Result<String, String> {
    const NOTICES: &str = "THIRD_PARTY_NOTICES.txt";

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = app.path().resource_dir() {
        candidates.push(dir.join(NOTICES));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
    {
        candidates.push(dir.join(NOTICES));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(NOTICES));

    for path in &candidates {
        match std::fs::read_to_string(path) {
            Ok(text) if !text.trim().is_empty() => return Ok(text),
            Ok(_) => return Err(format!("{} is empty", path.display())),
            Err(_) => continue,
        }
    }
    Err(format!(
        "{NOTICES} was not found beside the executable or in the source tree"
    ))
}
