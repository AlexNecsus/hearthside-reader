//! Sharing the open PDF through the Windows Share sheet.
//!
//! Windows' WebView2 context menu only knows how to share the page URL
//! (`http://tauri.localhost/…`), which is useless for a local reader. This
//! module replaces that menu entry and exposes a Tauri command that hand the
//! document itself (a `StorageFile`) to the system share UI.
//!
//! Threading: `StorageFile::GetFileFromPathAsync(..).join()` blocks, and the
//! Tauri main thread is an STA that must never block on WinRT async. The file
//! is therefore resolved on a worker thread and turned into an agile
//! reference; only `GetForWindow` / `ShowShareUIForWindow` and the
//! `DataRequested` handler run on the main thread.

use serde::Serialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::engine::EngineState;
use tauri::Manager;


/// Environment variable: when set to `1`, the share path builds the same
/// Windows data package as a real share but, instead of showing the Share
/// sheet, returns what would have been shared. Used by the e2e suite so it
/// can verify sharing without a system dialog. Documented in the README
/// next to `HEARTHSIDE_DATA_DIR`.
pub const DRY_RUN_ENV: &str = "HEARTHSIDE_SHARE_DRY_RUN";

/// Whether the dry-run switch is on. Pure so it can be unit-tested.
pub fn dry_run(var: Option<OsString>) -> bool {
    var.and_then(|value| value.to_str().map(str::to_owned))
        .is_some_and(|value| value == "1")
}

/// What a share request put on the clipboard-like data package. Returned to
/// the frontend so the status line can confirm the file and the e2e suite can
/// inspect it in dry-run mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub file_name: String,
    /// The shared file's full path — only in dry-run mode, where the e2e
    /// suite uses it to prove the package holds exactly the expected PDF.
    /// A live share reports `None`: the page already has a display name, and
    /// MR-2's rule is that the webview never learns where a file lives. The
    /// key is omitted entirely rather than sent as `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub title: String,
    pub item_count: u32,
    pub dry_run: bool,
}

/// One entry of WebView2's built-in context menu as read for planning.
/// Submenu children are included so built-in "share" entries nested under,
/// say, "More tools" are found too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuNode {
    pub name: String,
    pub children: Vec<MenuNode>,
}

/// How to rewrite the WebView2 context menu for one `ContextMenuRequested`
/// event: indices of built-in items to remove, optionally the index at which
/// the custom "Share PDF…" item is inserted, and plans for submenus keyed by
/// the submenu's index at this level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuPlan {
    pub remove: Vec<usize>,
    pub insert_at: Option<usize>,
    pub submenus: Vec<(usize, MenuPlan)>,
}

impl MenuPlan {
    fn is_empty(&self) -> bool {
        self.remove.is_empty() && self.insert_at.is_none() && self.submenus.is_empty()
    }
}

/// Decide what to do with the built-in menu. Every entry named `share`
/// (WebView2's page-URL share) is dropped, including entries inside
/// submenus; when a document is open our own item takes the place of the
/// first top-level Share entry, or is appended when the running WebView2
/// build has no Share entry at all. Everything else is untouched.
pub fn plan_context_menu(items: &[MenuNode], doc_open: bool) -> MenuPlan {
    plan_menu_level(items, doc_open)
}

/// `insert_custom` is only true for the top level: the Share PDF… item
/// belongs on the menu itself, not inside a submenu that happened to have
/// its own share entry removed.
fn plan_menu_level(items: &[MenuNode], insert_custom: bool) -> MenuPlan {
    let mut remove = Vec::new();
    let mut submenus = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if item.name.eq_ignore_ascii_case("share") {
            // A removed item takes its children with it.
            remove.push(index);
            continue;
        }
        if !item.children.is_empty() {
            let child_plan = plan_menu_level(&item.children, false);
            if !child_plan.is_empty() {
                submenus.push((index, child_plan));
            }
        }
    }
    let insert_at = if insert_custom {
        Some(remove.first().copied().unwrap_or(items.len()))
    } else {
        None
    };
    MenuPlan {
        remove,
        insert_at,
        submenus,
    }
}

/// Check that a resolved path still points at a file and derive the name to
/// show. Shared by both share entry points.
fn share_target(path: PathBuf) -> Result<(PathBuf, String), String> {
    if !path.is_file() {
        // The file may have been moved/deleted since it was opened or listed
        // on the shelf; say so instead of handing Windows a dead path. The
        // webview gets the name only — stderr keeps the full detail — the
        // same rule `open_absolute` follows.
        eprintln!("file not found: {}", path.display());
        return Err(format!(
            "file not found: {}",
            crate::auth::file_label(&path)
        ));
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| {
            eprintln!("cannot share {}: it has no file name", path.display());
            format!(
                "cannot share {}: it has no file name",
                crate::auth::file_label(&path)
            )
        })?;
    Ok((path, file_name))
}

/// Error text that may reach the page: the operation, the file's display name
/// (when a file is involved) and the numeric HRESULT only.
///
/// A `windows::core::Error`'s message can include a WinRT restricted-error
/// description, which may spell out the full path. The complete error is
/// therefore written to stderr and never returned to a command caller, a
/// `share-error` event or a dry-run report.
#[cfg(windows)]
fn page_error(op: &str, file: Option<&Path>, error: &windows::core::Error) -> String {
    let code = error.code();
    match file {
        Some(path) => {
            eprintln!("cannot {op} {}: {error}", path.display());
            format!("cannot {op} {}: {code}", crate::auth::file_label(path))
        }
        None => {
            eprintln!("cannot {op}: {error}");
            format!("cannot {op}: {code}")
        }
    }
}

/// At most one share may prepare and show at a time. The `DataRequested`
/// session is keyed by window and replaced on every share, so overlapping
/// preparations could install an older payload after a newer one.
struct ShareGuard(AtomicBool);

impl ShareGuard {
    const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// Take the guard; false when another share already holds it.
    fn try_begin(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Release the guard; every successful `try_begin` must be paired with
    /// this, including on error paths.
    fn finish(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// One share at a time is enough for the one reader window and keeps the
/// session replacement race-free.
static SHARE_GUARD: ShareGuard = ShareGuard::new();

/// Message returned when a second share starts while one is in progress.
const SHARE_BUSY: &str = "a share is already in progress";

/// Run `operation` under `guard`, releasing it on success and on error.
fn run_guarded<T>(
    guard: &ShareGuard,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if !guard.try_begin() {
        return Err(SHARE_BUSY.to_string());
    }
    // Released on drop, so a panic inside `operation` cannot leave sharing
    // refused for the rest of the process.
    struct Release<'a>(&'a ShareGuard);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            self.0.finish();
        }
    }
    let _release = Release(guard);
    operation()
}

/// Show the Windows Share sheet for the main window with the open PDF as a
/// storage item. Blocks until the sheet has been asked to show (not until the
/// user finishes sharing).
///
/// Callers must not run this on the UI thread: resolving the `StorageFile`
/// waits on a WinRT async operation, and the Tauri main thread is an STA that
/// must never block on one. The command uses the blocking pool and the
/// context-menu handler spawns a thread.
pub fn share_document(app: &tauri::AppHandle) -> Result<ShareInfo, String> {
    run_guarded(&SHARE_GUARD, || {
        let path = app.state::<EngineState>().current_document_path()?;
        share_path_inner(app, path)
    })
}

/// Share a book listed on the shelf by its library id. The path is looked up
/// in the store, never taken from the webview, and then follows exactly the
/// same guarded pipeline as [`share_document`]. `recent_path` is the same
/// resolver `open_recent` uses, so sharing a shelf row is exactly as strict as
/// opening it: an unknown id is refused and a legacy relative row is never
/// resolved against this process's cwd.
pub fn share_recent(app: &tauri::AppHandle, id: &str) -> Result<ShareInfo, String> {
    run_guarded(&SHARE_GUARD, || {
        let path = resolve_share_path(&app.state::<EngineState>(), id)?;
        share_path_inner(app, path)
    })
}

/// Resolve a shelf id to the file to share, using exactly the rules that
/// opening the same row applies. Kept as a named function so the unit tests
/// exercise the same rule `share_recent` runs, not a copy of it.
fn resolve_share_path(state: &EngineState, id: &str) -> Result<PathBuf, String> {
    state.recent_path(id)
}

/// Share exactly one resolved file: verify it, build the package (or the
/// dry-run report) off the UI thread, then show the sheet on the main
/// thread.
#[cfg(windows)]
fn share_path_inner(app: &tauri::AppHandle, path: PathBuf) -> Result<ShareInfo, String> {
    let (path, file_name) = share_target(path)?;
    let info = ShareInfo {
        file_name: file_name.clone(),
        // A live share never tells the page where the file lives; the
        // dry-run report below fills this in from the package itself.
        path: None,
        title: file_name.clone(),
        item_count: 1,
        dry_run: dry_run(std::env::var_os(DRY_RUN_ENV)),
    };

    let prepared = if info.dry_run {
        prepare_dry_run(&path, &file_name)?
    } else {
        prepare_live(&path, info)?
    };

    match prepared {
        Prepared::DryRun(info) => Ok(info),
        Prepared::Live(payload) => {
            // Only the share-UI calls (and the DataRequested handler they
            // depend on) need the window's STA; everything above stayed on
            // this worker thread.
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let main_app = app.clone();
            app.run_on_main_thread(move || {
                let _ = done_tx.send(show_share_sheet(&main_app, payload));
            })
            .map_err(|error| format!("cannot reach the main thread to share: {error}"))?;
            done_rx
                .recv()
                .map_err(|_| "the share UI thread stopped unexpectedly".to_string())?
        }
    }
}

/// Non-Windows stub: the commands stay in the API surface so the frontend
/// can report a clear message instead of failing to find them.
#[cfg(not(windows))]
fn share_path_inner(_app: &tauri::AppHandle, _path: PathBuf) -> Result<ShareInfo, String> {
    Err("sharing is only supported on Windows".to_string())
}

/// Replace the built-in WebView2 Share entry with a command item that calls
/// [`share_document`]. Called once for the main window after it is built.
#[cfg(windows)]
pub fn install_context_menu(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    window.with_webview(move |webview| {
        if let Err(error) = install_context_menu_inner(&app, &webview) {
            eprintln!("share: context menu setup failed: {error}");
        }
    })
}

/// Non-Windows stub: there is no WebView2 context menu to rewrite.
#[cfg(not(windows))]
pub fn install_context_menu(_window: &tauri::WebviewWindow) -> tauri::Result<()> {
    Ok(())
}

/// Drop the window's share session when it is destroyed; the session map
/// otherwise keeps the `DataRequested` handler and its payload alive for the
/// life of the process.
#[cfg(windows)]
pub fn release_on_destroy(window: &tauri::WebviewWindow) {
    let hwnd = match window.hwnd() {
        Ok(hwnd) => hwnd.0 as usize,
        Err(error) => {
            eprintln!("share: cannot watch for window teardown: {error}");
            return;
        }
    };
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            imp::remove_session(hwnd);
        }
    });
}

/// Non-Windows stub: there is no share session to release.
#[cfg(not(windows))]
pub fn release_on_destroy(_window: &tauri::WebviewWindow) {}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::Path;

    use tauri::{AppHandle, Emitter, Manager};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_11, ICoreWebView2ContextMenuItem,
        ICoreWebView2ContextMenuItemCollection, ICoreWebView2ContextMenuRequestedEventArgs,
        ICoreWebView2Environment9, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU,
    };
    use webview2_com::{ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler};
    use windows::core::{factory, HSTRING, Interface, PWSTR};
    use windows::ApplicationModel::DataTransfer::{
        DataPackage, DataRequestedEventArgs, DataTransferManager,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{
        RoGetAgileReference, IAgileReference, AGILEREFERENCE_DEFAULT,
    };
    use windows::Win32::UI::Shell::IDataTransferManagerInterop;
    use windows_collections::IIterable;

    use super::{page_error, plan_context_menu, MenuNode, MenuPlan, ShareInfo};
    use crate::engine::EngineState;

    /// Description shown under the title in the Share sheet.
    const SHARE_DESCRIPTION: &str = "Shared from Hearthside Reader";

    /// Worker-thread result: either the finished dry-run report or an item
    /// ready to be handed to the main thread.
    pub(super) enum Prepared {
        DryRun(ShareInfo),
        Live(SharePayload),
    }

    /// Everything the `DataRequested` handler needs to fill the package.
    #[derive(Clone)]
    pub(super) struct SharePayload {
        info: ShareInfo,
        item: AgileItem,
    }

    /// An `IAgileReference` to the document's `IStorageItem`.
    ///
    /// The `windows` crate marks WinRT types `Send` only when the metadata
    /// declares them agile. `IAgileReference` is by construction the
    /// cross-apartment handle for an object, so moving *it* between threads
    /// is exactly its purpose; the wrapped object is only touched through
    /// `Resolve`, and only on the thread that calls it.
    #[derive(Clone)]
    struct AgileItem(IAgileReference);

    // SAFETY: see the type comment. `RoGetAgileReference` documents the
    // returned reference as usable from any apartment/thread.
    unsafe impl Send for AgileItem {}

    /// Resolve the file on the current (worker) thread and wrap it in an
    /// agile reference so the main thread can build the data package.
    pub(super) fn prepare_live(path: &Path, info: ShareInfo) -> Result<Prepared, String> {
        let file = storage_file(path)?;
        let item = as_storage_item(&file, path)?;
        // SAFETY: `item` is alive for the whole call and `IStorageItem::IID`
        // is its interface ID; the returned agile reference is designed to be
        // resolved from another apartment later.
        let agile = unsafe {
            RoGetAgileReference(AGILEREFERENCE_DEFAULT, &IStorageItem::IID, &item)
        }
        // The webview gets the file name only; the full error (message and
        // path) stays on stderr like every other error that can reach it.
        .map_err(|error| page_error("pin", Some(path), &error))?;
        Ok(Prepared::Live(SharePayload {
            info,
            item: AgileItem(agile),
        }))
    }

    /// Build the same `DataPackage` a live share would hand to Windows, then
    /// read it back through `GetView()` and report what it contains.
    pub(super) fn prepare_dry_run(path: &Path, file_name: &str) -> Result<Prepared, String> {
        let file = storage_file(path)?;
        let item = as_storage_item(&file, path)?;
        let package = DataPackage::new()
            .map_err(|error| page_error("build the share package", None, &error))?;
        populate_package(&package, &item, file_name)?;

        let view = package
            .GetView()
            .map_err(|error| page_error("read the share package", None, &error))?;
        let title = view
            .Properties()
            .and_then(|properties| properties.Title())
            .map(|title| title.to_string_lossy())
            .map_err(|error| page_error("read the share title", None, &error))?;
        let items = view
            .GetStorageItemsAsync()
            .and_then(|operation| operation.join())
            .map_err(|error| page_error("read the shared items", None, &error))?;
        let item_count = items
            .Size()
            .map_err(|error| page_error("count the shared items", None, &error))?;
        if item_count != 1 {
            return Err(format!(
                "the share package holds {item_count} items, expected exactly one"
            ));
        }
        // Report only what the package actually contains; substituting the
        // intended values would hide a package Windows could not use.
        let first = items
            .GetAt(0)
            .map_err(|error| page_error("read the shared item", None, &error))?;
        let shared_name = first
            .Name()
            .map_err(|error| page_error("read the shared file name", None, &error))?;
        let shared_path = first
            .Path()
            .map_err(|error| page_error("read the shared file path", None, &error))?;

        Ok(Prepared::DryRun(ShareInfo {
            file_name: shared_name.to_string_lossy(),
            // The report carries the path only in dry-run mode, where the
            // e2e suite checks the package holds the expected file.
            path: Some(shared_path.to_string_lossy()),
            title,
            item_count,
            dry_run: true,
        }))
    }

    /// `StorageFile::GetFileFromPathAsync(..).join()` — must run off the UI
    /// thread (it is a blocking wait on a WinRT async operation).
    fn storage_file(path: &Path) -> Result<StorageFile, String> {
        StorageFile::GetFileFromPathAsync(&path_hstring(path))
            .and_then(|operation| operation.join())
            .map_err(|error| page_error("share", Some(path), &error))
    }

    /// The exact UTF-16 path, code unit for code unit. `to_string_lossy`
    /// would turn an unpaired surrogate into U+FFFD and could make Windows
    /// resolve a different file than the one that was opened.
    pub(super) fn path_hstring(path: &Path) -> HSTRING {
        use std::os::windows::ffi::OsStrExt;
        HSTRING::from_wide(&path.as_os_str().encode_wide().collect::<Vec<u16>>())
    }

    fn as_storage_item(file: &StorageFile, path: &Path) -> Result<IStorageItem, String> {
        file.cast::<IStorageItem>()
            .map_err(|error| page_error("share", Some(path), &error))
    }

    /// Fill a data package exactly the way the live sheet expects: a title,
    /// a description, and the single document as a read-only storage item.
    /// `pub(super)` so the headless test can inspect the same package.
    pub(super) fn populate_package(
        package: &DataPackage,
        item: &IStorageItem,
        title: &str,
    ) -> Result<(), String> {
        let properties = package
            .Properties()
            .map_err(|error| page_error("set the share title", None, &error))?;
        properties
            .SetTitle(&HSTRING::from(title))
            .map_err(|error| page_error("set the share title", None, &error))?;
        properties
            .SetDescription(&HSTRING::from(SHARE_DESCRIPTION))
            .map_err(|error| page_error("set the share description", None, &error))?;
        let items: IIterable<IStorageItem> = vec![Some(item.clone())].into();
        package
            .SetStorageItems(&items, true)
            .map_err(|error| page_error("add the document to the share package", None, &error))
    }

    // --- Main-thread side ---

    thread_local! {
        /// One `DataRequested` registration per window. All Tauri windows and
        /// `run_on_main_thread` callbacks run on this thread, so a thread-local
        /// map is enough and keeps the (non-Send) COM manager on its apartment.
        static SESSIONS: RefCell<HashMap<usize, Session>> = RefCell::new(HashMap::new());
    }

    struct Session {
        /// Keeps the COM object behind the registration token alive.
        manager: DataTransferManager,
        token: i64,
    }

    /// Unregister the `DataRequested` handler for `hwnd` and drop the
    /// manager and payload it kept alive. Called when the window is
    /// destroyed.
    pub(super) fn remove_session(key: usize) {
        SESSIONS.with(|sessions| {
            let mut sessions = sessions.borrow_mut();
            if let Some(session) = sessions.remove(&key) {
                // The window is going away; a leaked callback is only worth
                // a log line now.
                if let Err(error) = session.manager.RemoveDataRequested(session.token) {
                    eprintln!("share: cannot unregister the share handler: {error}");
                }
            }
        });
    }

    pub(super) fn show_share_sheet(
        app: &AppHandle,
        payload: SharePayload,
    ) -> Result<ShareInfo, String> {
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "the main window is not available".to_string())?;
        let hwnd = window
            .hwnd()
            .map_err(|error| format!("cannot get the window handle: {error}"))?;

        let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()
            .map_err(|error| page_error("use Windows sharing", None, &error))?;
        // SAFETY: GetForWindow must run on the window's UI thread; this
        // function only runs inside run_on_main_thread, and the window is
        // alive for the call.
        let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd) }
            .map_err(|error| page_error("get the share manager", None, &error))?;

        session_for(hwnd, &manager, app, &payload)?;

        // SAFETY: ShowShareUIForWindow must be called on the window's UI
        // thread, which run_on_main_thread guarantees.
        unsafe { interop.ShowShareUIForWindow(hwnd) }
            .map_err(|error| page_error("open the Windows share sheet", None, &error))?;
        Ok(payload.info)
    }

    /// Register the `DataRequested` handler for `hwnd`, replacing the handler
    /// from an earlier share so repeated shares never stack callbacks. The
    /// handler owns this share's payload, so a later share cannot change what
    /// the current sheet sends.
    fn session_for(
        hwnd: HWND,
        manager: &DataTransferManager,
        app: &AppHandle,
        payload: &SharePayload,
    ) -> Result<(), String> {
        let key = hwnd.0 as usize;
        SESSIONS.with(|sessions| {
            let mut sessions = sessions.borrow_mut();
            if let Some(previous) = sessions.get(&key) {
                // Registering on top of a handler that cannot be removed
                // would stack two DataRequested callbacks; fail instead.
                previous
                    .manager
                    .RemoveDataRequested(previous.token)
                    .map_err(|error| {
                        page_error("replace the previous share handler", None, &error)
                    })?;
            }
            sessions.remove(&key);

            let handler_payload = payload.clone();
            let handler_app = app.clone();
            let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(
                move |_sender, args| {
                    if let Some(args) = args.as_ref() {
                        if let Err(error) = fill_data_package(args, &handler_payload) {
                            eprintln!("share: {error}");
                            report_share_failure(args, &handler_payload, &handler_app, &error);
                        }
                    }
                    Ok(())
                },
            );
            let token = manager
                .DataRequested(&handler)
                .map_err(|error| page_error("register the share handler", None, &error))?;
            sessions.insert(
                key,
                Session {
                    manager: manager.clone(),
                    token,
                },
            );
            Ok(())
        })
    }

    /// Tell both the Share sheet and the status line why the package could
    /// not be filled. `FailWithDisplayText` takes a short one-line message;
    /// the full error goes to the `share-error` event.
    fn report_share_failure(
        args: &DataRequestedEventArgs,
        payload: &SharePayload,
        app: &AppHandle,
        error: &str,
    ) {
        let short = HSTRING::from(format!("Could not share {}.", payload.info.file_name));
        match args.Request() {
            Ok(request) => {
                if let Err(request_error) = request.FailWithDisplayText(&short) {
                    eprintln!("share: cannot report the failure to the Share sheet: {request_error}");
                }
            }
            Err(request_error) => {
                eprintln!("share: the share request is unavailable: {request_error}");
            }
        }
        if let Err(emit_error) = app.emit("share-error", error) {
            eprintln!("share: cannot report the failure to the window: {emit_error}");
        }
    }

    /// `DataRequested` callback: fill the package Windows is about to share.
    fn fill_data_package(
        args: &DataRequestedEventArgs,
        payload: &SharePayload,
    ) -> Result<(), String> {
        let request = args
            .Request()
            .map_err(|error| page_error("get the share request", None, &error))?;
        let data = request
            .Data()
            .map_err(|error| page_error("get the share package", None, &error))?;
        // SAFETY: Resolve is the intended use of an agile reference; the
        // wrapped StorageFile object is kept alive by the reference itself.
        let item = unsafe { payload.item.0.Resolve::<IStorageItem>() }
            .map_err(|error| page_error("share the file", None, &error))?;
        populate_package(&data, &item, &payload.info.title)
    }

    // --- Context menu ---

    /// Runs on the main thread after the webview exists.
    pub(super) fn install_context_menu_inner(
        app: &AppHandle,
        webview: &tauri::webview::PlatformWebview,
    ) -> Result<(), String> {
        // The WebView2 environment/controller are only valid on this thread;
        // everything below stays on the main thread.
        // SAFETY: the controller is created with the webview and only used
        // here on the UI thread.
        let core = unsafe { webview.controller().CoreWebView2() }
            .map_err(|error| page_error("access the WebView2 core", None, &error))?;
        let core11 = core
            .cast::<ICoreWebView2_11>()
            .map_err(|error| page_error("get the WebView2 context-menu API", None, &error))?;
        let environment = webview
            .environment()
            .cast::<ICoreWebView2Environment9>()
            .map_err(|error| page_error("get the WebView2 menu-item support", None, &error))?;

        let app = app.clone();
        let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                if let Err(error) = rewrite_context_menu(&environment, args, &app) {
                    eprintln!("share: cannot rewrite the context menu: {error}");
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: add_ContextMenuRequested is called from the webview's UI thread.
        unsafe { core11.add_ContextMenuRequested(&handler, &mut token) }
            .map_err(|error| page_error("listen for the context menu", None, &error))?;
        Ok(())
    }

    fn rewrite_context_menu(
        environment: &ICoreWebView2Environment9,
        args: &ICoreWebView2ContextMenuRequestedEventArgs,
        app: &AppHandle,
    ) -> Result<(), String> {
        // SAFETY: all WebView2 objects here are only touched on the thread
        // that raised ContextMenuRequested (the UI thread).
        let menu = unsafe { args.MenuItems() }
            .map_err(|error| page_error("read the context menu", None, &error))?;
        let items = read_menu_items(&menu)?;

        let doc_open = app
            .state::<EngineState>()
            .current_document_path()
            .is_ok();
        let plan = plan_context_menu(&items, doc_open);
        apply_menu_plan(&menu, &plan, environment, app)
    }

    /// Read one menu level into a pure tree, including the children of
    /// submenu items, so the planner can look inside "More tools" too.
    fn read_menu_items(
        items: &ICoreWebView2ContextMenuItemCollection,
    ) -> Result<Vec<MenuNode>, String> {
        let mut count = 0u32;
        // SAFETY: the collection belongs to the current context-menu event
        // and is only read on the UI thread.
        unsafe { items.Count(&mut count) }
            .map_err(|error| page_error("read the context menu", None, &error))?;
        let mut nodes = Vec::with_capacity(count as usize);
        for index in 0..count {
            let read_op = format!("read context-menu item {index}");
            let item = unsafe { items.GetValueAtIndex(index) }
                .map_err(|error| page_error(&read_op, None, &error))?;
            let mut raw = PWSTR::null();
            unsafe { item.Name(&mut raw) }
                .map_err(|error| page_error(&read_op, None, &error))?;
            let name = webview2_com::take_pwstr(raw);

            let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND;
            unsafe { item.Kind(&mut kind) }
                .map_err(|error| page_error(&read_op, None, &error))?;
            let children = if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU {
                // SAFETY: only a submenu owns a children collection; it is
                // read on the UI thread like the menu itself.
                let child_items = unsafe { item.Children() }
                    .map_err(|error| page_error(&format!("read submenu {name}"), None, &error))?;
                read_menu_items(&child_items)?
            } else {
                Vec::new()
            };
            nodes.push(MenuNode { name, children });
        }
        Ok(nodes)
    }

    /// Apply a plan to one menu level. Submenus are edited first: removing
    /// a top-level item would shift the indices the submenu plans refer to.
    fn apply_menu_plan(
        items: &ICoreWebView2ContextMenuItemCollection,
        plan: &MenuPlan,
        environment: &ICoreWebView2Environment9,
        app: &AppHandle,
    ) -> Result<(), String> {
        for (index, submenu_plan) in &plan.submenus {
            // SAFETY: original indices are still valid here — nothing in
            // this level has been removed yet.
            let read_op = format!("read submenu at {index}");
            let item = unsafe { items.GetValueAtIndex(*index as u32) }
                .map_err(|error| page_error(&read_op, None, &error))?;
            let children = unsafe { item.Children() }
                .map_err(|error| page_error(&read_op, None, &error))?;
            apply_menu_plan(&children, submenu_plan, environment, app)?;
        }
        // Descending order keeps the earlier indices valid.
        for &index in plan.remove.iter().rev() {
            let remove_op = format!("remove context-menu item {index}");
            unsafe { items.RemoveValueAtIndex(index as u32) }
                .map_err(|error| page_error(&remove_op, None, &error))?;
        }
        if let Some(index) = plan.insert_at {
            let item = create_share_item(environment, app.clone())?;
            unsafe { items.InsertValueAtIndex(index as u32, &item) }
                .map_err(|error| page_error("insert the Share menu item", None, &error))?;
        }
        Ok(())
    }

    fn create_share_item(
        environment: &ICoreWebView2Environment9,
        app: AppHandle,
    ) -> Result<ICoreWebView2ContextMenuItem, String> {
        let label = HSTRING::from("Share PDF…");
        // No icon stream: WebView2 renders a plain command item.
        // SAFETY: called on the UI thread with a valid environment.
        let item = unsafe {
            environment.CreateContextMenuItem(
                &label,
                None::<&windows::Win32::System::Com::IStream>,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
            )
        }
        .map_err(|error| page_error("create the Share menu item", None, &error))?;

        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_sender, _args| {
            let app = app.clone();
            // The native share resolves the file off the UI thread, so it
            // gets its own thread rather than blocking this event handler.
            std::thread::spawn(move || match super::share_document(&app) {
                // A dry run hides the system sheet, so report it; the
                // setting must never silently swallow the user's share.
                Ok(info) if info.dry_run => {
                    let _ = app.emit("share-dry-run", info);
                }
                Ok(_) => {}
                Err(error) => {
                    let _ = app.emit("share-error", error);
                }
            });
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: the handler is registered on the item from the UI thread.
        unsafe { item.add_CustomItemSelected(&handler, &mut token) }
            .map_err(|error| page_error("wire the Share menu item", None, &error))?;
        Ok(item)
    }
}

#[cfg(windows)]
use imp::{
    install_context_menu_inner, prepare_dry_run, prepare_live, show_share_sheet, Prepared,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn leaf(name: &str) -> MenuNode {
        MenuNode {
            name: name.to_string(),
            children: Vec::new(),
        }
    }

    fn leaves(items: &[&str]) -> Vec<MenuNode> {
        items.iter().map(|item| leaf(item)).collect()
    }

    fn branch(name: &str, children: Vec<MenuNode>) -> MenuNode {
        MenuNode {
            name: name.to_string(),
            children,
        }
    }

    /// A plan for one menu level with no submenu edits.
    fn level(remove: Vec<usize>, insert_at: Option<usize>) -> MenuPlan {
        MenuPlan {
            remove,
            insert_at,
            submenus: Vec::new(),
        }
    }

    #[test]
    fn dry_run_requires_exactly_one() {
        assert!(!dry_run(None));
        assert!(!dry_run(Some(OsString::from(""))));
        assert!(!dry_run(Some(OsString::from("0"))));
        assert!(!dry_run(Some(OsString::from("true"))));
        assert!(dry_run(Some(OsString::from("1"))));
    }

    #[test]
    fn one_share_runs_at_a_time_and_errors_release_the_guard() {
        let guard = ShareGuard::new();
        let first = run_guarded(&guard, || {
            let overlapping = run_guarded(&guard, || Ok::<_, String>("inner"));
            assert_eq!(
                overlapping.unwrap_err(),
                SHARE_BUSY,
                "a second share must not start while one is in progress"
            );
            Err::<(), _>("preparation failed".to_string())
        });
        assert_eq!(first.unwrap_err(), "preparation failed");
        assert!(
            run_guarded(&guard, || Ok::<_, String>(())).is_ok(),
            "an error must release the guard for the next share"
        );
    }

    #[test]
    fn a_panicking_share_releases_the_guard() {
        let guard = ShareGuard::new();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_guarded(&guard, || -> Result<(), String> { panic!("share blew up") })
        }));
        assert!(outcome.is_err(), "the panic must propagate to the caller");
        assert!(
            run_guarded(&guard, || Ok::<_, String>(())).is_ok(),
            "a panic must not leave sharing refused until restart"
        );
    }

    #[test]
    fn menu_without_share_item_keeps_everything() {
        let items = leaves(&["copy", "print", "saveAs"]);
        assert_eq!(plan_context_menu(&items, false), level(vec![], None));
    }

    #[test]
    fn share_item_is_removed_while_reading_nothing() {
        let items = leaves(&["copy", "share", "print"]);
        assert_eq!(
            plan_context_menu(&items, false),
            level(vec![1], None)
        );
    }

    #[test]
    fn custom_item_replaces_share_when_a_document_is_open() {
        let items = leaves(&["copy", "share", "print"]);
        assert_eq!(
            plan_context_menu(&items, true),
            level(vec![1], Some(1))
        );
    }

    #[test]
    fn missing_share_item_is_appended_when_a_document_is_open() {
        let items = leaves(&["copy", "print"]);
        assert_eq!(
            plan_context_menu(&items, true),
            level(vec![], Some(2))
        );
    }

    #[test]
    fn every_share_named_item_is_removed() {
        let items = leaves(&["share", "copy", "Share"]);
        assert_eq!(
            plan_context_menu(&items, true),
            level(vec![0, 2], Some(0))
        );
    }

    #[test]
    fn share_items_inside_submenus_are_removed_recursively() {
        // This WebView2 build nests "Share" under "More tools"; the top
        // level alone would miss it.
        let items = vec![
            leaf("copy"),
            branch(
                "moreTools",
                vec![leaf("devTools"), leaf("Share"), leaf("print")],
            ),
            leaf("Share"),
        ];
        let plan = plan_context_menu(&items, false);
        assert_eq!(plan.remove, vec![2], "the top-level Share is removed");
        assert_eq!(plan.insert_at, None, "no document, no custom item");
        assert_eq!(
            plan.submenus,
            vec![(1, level(vec![1], None))],
            "the Share inside More tools must be removed too"
        );
    }

    #[test]
    fn submenus_are_scanned_at_any_depth() {
        let items = vec![branch(
            "moreTools",
            vec![
                leaf("devTools"),
                branch("debug", vec![leaf("share"), leaf("performance")]),
            ],
        )];
        assert_eq!(
            plan_context_menu(&items, true),
            MenuPlan {
                remove: vec![],
                insert_at: Some(1),
                submenus: vec![(
                    0,
                    MenuPlan {
                        remove: vec![],
                        insert_at: None,
                        submenus: vec![(1, level(vec![0], None))],
                    },
                )],
            }
        );
    }

    #[test]
    fn a_share_named_submenu_is_removed_as_a_whole() {
        let items = vec![branch("Share", vec![leaf("share")])];
        assert_eq!(
            plan_context_menu(&items, false),
            level(vec![0], None),
            "removing the submenu makes its children irrelevant"
        );
    }

    #[test]
    fn untouched_submenus_add_no_plan_entries() {
        let items = vec![branch("moreTools", vec![leaf("devTools")])];
        assert_eq!(plan_context_menu(&items, false), level(vec![], None));
    }

    // --- Library lookup (share_recent) ---

    fn engine_at(dir: &std::path::Path) -> EngineState {
        let store = crate::engine::Store::open_at(dir.join("library.db")).expect("temp store");
        EngineState::with_store(store)
    }

    fn engine_with_doc(dir: &std::path::Path, id: &str, path: &std::path::Path) -> EngineState {
        let store = crate::engine::Store::open_at(dir.join("library.db")).expect("temp store");
        store
            .upsert_document(id, &path.to_string_lossy(), 1)
            .expect("seed document");
        EngineState::with_store(store)
    }

    #[test]
    fn share_recent_resolves_a_known_id_to_the_stored_path() {
        let tmp = TempDir::new("hearthside-share-known");
        let dir = tmp.path();
        let pdf = dir.join("shelf book.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").expect("write pdf");
        // Seeded directly in the library: resolution must use the store row,
        // not a currently open document (of which there is none).
        let state = engine_with_doc(dir, "known-id", &pdf);

        let resolved = state.recent_path("known-id").expect("known id");
        assert_eq!(resolved, pdf, "the path must come from the library row");
        let (target, file_name) = share_target(resolved).expect("existing file");
        assert_eq!(target, pdf);
        assert_eq!(file_name, "shelf book.pdf");
    }

    #[test]
    fn share_recent_rejects_an_unknown_id() {
        let tmp = TempDir::new("hearthside-share-unknown");
        let state = engine_at(tmp.path());
        let err = state.recent_path("not-in-the-library").unwrap_err();
        assert_eq!(err, "unknown document");
    }

    #[test]
    fn share_recent_reports_a_missing_file_as_file_not_found() {
        let tmp = TempDir::new("hearthside-share-missing");
        let dir = tmp.path();
        let gone = dir.join("gone.pdf");
        let state = engine_with_doc(dir, "gone-id", &gone);

        let path = state
            .recent_path("gone-id")
            .expect("the library row still exists");
        let err = share_target(path).unwrap_err();
        assert!(
            err.starts_with("file not found: ") && err.contains("gone.pdf"),
            "a deleted shelf book must report the missing file: {err}"
        );
    }

    #[test]
    fn share_recent_refuses_a_relative_library_row_without_leaking_a_directory() {
        let tmp = TempDir::new("hearthside-share-relative");
        let dir = tmp.path();
        let store = crate::engine::Store::open_at(dir.join("library.db")).expect("store");
        store
            .upsert_document("legacy", "books/legacy.pdf", 1)
            .expect("upsert legacy row");
        let state = EngineState::with_store(store);

        // Exactly the lookup `share_recent` performs: a round-1 relative row
        // is refused, never resolved against this process's cwd (a same-named
        // file there must not be shared), and the error drops the directory.
        let err = resolve_share_path(&state, "legacy").unwrap_err();
        assert_eq!(err, "file not found: legacy.pdf");
        assert!(
            !err.contains("books"),
            "the refusal must not name the row's directory: {err}"
        );
    }

    #[test]
    fn share_target_missing_file_names_only_the_file() {
        let tmp = TempDir::new("hearthside-share-target-missing");
        let dir = tmp.path();
        let dir_name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let err = share_target(dir.join("missing-book.pdf")).unwrap_err();
        assert!(
            err.contains("missing-book.pdf"),
            "the error must name the missing file: {err}"
        );
        assert!(
            !err.contains(&dir_name),
            "the error must not name the temp directory: {err}"
        );
    }

    #[test]
    fn live_share_serializes_without_a_path_and_a_dry_run_with_one() {
        let live = ShareInfo {
            file_name: "book.pdf".to_string(),
            path: None,
            title: "book.pdf".to_string(),
            item_count: 1,
            dry_run: false,
        };
        let json = serde_json::to_value(&live).expect("serialize live share");
        assert!(
            json.get("path").is_none(),
            "a live share must not send the path: {json}"
        );
        assert_eq!(json["fileName"], "book.pdf");
        assert_eq!(json["dryRun"], false);

        let dry = ShareInfo {
            path: Some(r"C:\books\book.pdf".to_string()),
            dry_run: true,
            ..live
        };
        let json = serde_json::to_value(&dry).expect("serialize dry run");
        assert_eq!(json["path"], r"C:\books\book.pdf");
        assert_eq!(json["dryRun"], true);
    }

    /// The page must never receive a WinRT error message: those can carry a
    /// restricted-error description with the full path.
    #[cfg(windows)]
    #[test]
    fn page_error_carries_only_the_operation_file_name_and_hresult() {
        use windows::core::{Error, HRESULT};

        let error = Error::new(
            HRESULT(0x80070002u32 as i32),
            r"the file C:\Private\book.pdf could not be found",
        );
        let message = page_error(
            "share",
            Some(std::path::Path::new(r"C:\Private\book.pdf")),
            &error,
        );
        assert!(
            message.contains("0x80070002"),
            "the numeric HRESULT must be reported: {message}"
        );
        assert!(
            message.contains("book.pdf"),
            "the file name must be reported: {message}"
        );
        assert!(
            !message.contains("Private"),
            "the path must not reach the page: {message}"
        );
        assert!(
            !message.contains("could not be found"),
            "the Windows message must not reach the page: {message}"
        );

        let without_file = page_error("read the share package", None, &error);
        assert_eq!(
            without_file, "cannot read the share package: 0x80070002",
            "a fileless operation still reports only the HRESULT"
        );
    }

    /// The UTF-16 code units of an `HSTRING` (this `windows-strings` version
    /// exposes only the pointer and the unit count).
    #[cfg(windows)]
    fn wide_units(value: &windows::core::HSTRING) -> Vec<u16> {
        // SAFETY: `value` is alive for the call and `len` counts its UTF-16
        // code units, so the slice stays inside the string's buffer.
        unsafe { std::slice::from_raw_parts(value.as_ptr(), value.len()) }.to_vec()
    }

    /// `to_string_lossy` would turn an unpaired surrogate into U+FFFD and name
    /// a different file; the exact UTF-16 code units must reach WinRT.
    #[cfg(windows)]
    #[test]
    fn unpaired_surrogate_path_resolves_to_the_exact_file() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::Storage::StorageFile;

        fn wide_name(unit: u16) -> Vec<u16> {
            let mut wide: Vec<u16> = "surrogate-".encode_utf16().collect();
            wide.push(unit);
            wide.extend(".pdf".encode_utf16());
            wide
        }

        let tmp = TempDir::new("hearthside-share-surrogate");
        let name = wide_name(0xD800); // lone high surrogate
        let path = tmp.path().join(OsString::from_wide(&name));
        // The lossy conversion would land on this sibling.
        let replacement = tmp.path().join(OsString::from_wide(&wide_name(0xFFFD)));
        assert!(path.to_str().is_none(), "the fixture must not be UTF-8");
        assert_ne!(path, replacement);

        // The conversion itself must always preserve the code units, even if
        // this machine refuses to create or resolve such a file.
        let expected_path: Vec<u16> = path.as_os_str().encode_wide().collect();
        let converted = imp::path_hstring(&path);
        assert_eq!(
            wide_units(&converted),
            expected_path,
            "the HSTRING must keep the exact UTF-16 code units"
        );

        let written = std::fs::write(&path, b"%PDF-1.4\n%%EOF\n")
            .and_then(|_| std::fs::write(&replacement, b"%PDF-1.4\n%%EOF\n"));
        if let Err(error) = written {
            eprintln!("cannot create a lone-surrogate file on this machine: {error}");
            return;
        }

        let file = match StorageFile::GetFileFromPathAsync(&imp::path_hstring(&path))
            .and_then(|operation| operation.join())
        {
            Ok(file) => file,
            Err(error) => {
                eprintln!("WinRT cannot resolve a lone-surrogate path on this machine: {error}");
                return;
            }
        };

        let resolved_name = file.Name().expect("file name");
        assert_eq!(
            wide_units(&resolved_name),
            name,
            "the resolved file must keep the surrogate, not the U+FFFD sibling"
        );
        let resolved_path = file.Path().expect("file path");
        assert_eq!(
            wide_units(&resolved_path),
            expected_path,
            "the resolved path must round-trip to the same UTF-16 units"
        );
    }

    /// Headless proof that the package handed to Windows contains exactly the
    /// opened PDF: title set, one storage item, correct name and path.
    #[cfg(windows)]
    #[test]
    fn data_package_contains_the_document() {
        use windows::ApplicationModel::DataTransfer::DataPackage;
        use windows::core::Interface;
        use windows::Storage::{IStorageItem, StorageFile};

        let tmp = TempDir::new("hearthside-share-package");
        let path = tmp.path().join("share me.pdf");
        std::fs::write(&path, b"%PDF-1.4\n%%EOF\n").expect("write temp pdf");

        let file = StorageFile::GetFileFromPathAsync(&imp::path_hstring(&path))
            .and_then(|operation| operation.join())
            .expect("resolve StorageFile");
        let item: IStorageItem = file.cast().expect("StorageFile is a storage item");

        let package = DataPackage::new().expect("data package");
        imp::populate_package(&package, &item, "share me.pdf").expect("populate package");

        let view = package.GetView().expect("package view");
        let title = view.Properties().unwrap().Title().unwrap().to_string_lossy();
        assert_eq!(title, "share me.pdf", "package title must be the file name");

        let items = view
            .GetStorageItemsAsync()
            .and_then(|operation| operation.join())
            .expect("read storage items");
        assert_eq!(items.Size().unwrap(), 1, "exactly one file must be shared");
        let shared = items.GetAt(0).expect("first storage item");
        assert_eq!(shared.Name().unwrap().to_string_lossy(), "share me.pdf");
        assert_eq!(
            shared.Path().unwrap().to_string_lossy().to_lowercase(),
            path.to_string_lossy().to_lowercase(),
            "shared path must be the opened document"
        );

        drop(items);
        drop(view);
        drop(package);
        drop(item);
        drop(file);
    }
}
