//! One-time move of the library from the roaming profile (`%APPDATA%`) to
//! the local app-data directory (`%LOCALAPPDATA%`).
//!
//! On domain-joined machines a roaming profile syncs `%APPDATA%` to the
//! server. `library.db` holds document paths (machine-specific anyway),
//! bookmark captions taken from page text, and full highlighted text — also
//! from password-protected documents — so it must stay on this machine.
//! WebView2 already keeps its profile in local app data.
//!
//! The protocol is Windows-only and runs under two locks. A file lock in the
//! new directory serializes migrations (30 s at most). The exclusive gate is
//! a `CreateFileW` on the legacy `library.db` with DELETE access and share
//! mode 0: SQLite opens database files with `FILE_SHARE_READ |
//! FILE_SHARE_WRITE` but not `FILE_SHARE_DELETE` (`winOpen` and the -shm
//! open in sqlite3.c, libsqlite3-sys 0.39.1 / SQLite 3.54.1, lines
//! 53697-53701), so the gate fails with a sharing violation while any
//! process — an older build included — still has the database open. While it
//! is held no SQLite connection can be opened, so nobody can touch the
//! sidecars either. That is the coordination point: a busy gate means the
//! legacy library is in use and this session keeps using it; a held gate
//! means the family can be claimed by rename.
//!
//! The claim renames the sidecars first and the main file last through the
//! gate handle itself, so the database cannot be reopened without its
//! sidecars. There is no rollback: after a claim the claimed family is the
//! source, a failed copy leaves this session on that family and the next
//! start retries. A database is published with a no-replace rename, so a
//! crash at any point leaves a complete family under at least one name.
//! Sessions that keep using a legacy location open it read-write without
//! creating it; only the new location may create a database.
//!
//! The claimed family gets the same exclusive gate before it is copied:
//! while a session that fell back after a failed copy still has it open, no
//! other session may copy it away. The migration lock is held until the
//! starting session has opened its store, so its decision cannot be
//! invalidated by another migration before the open.

#[cfg(not(windows))]
use crate::engine::store::Store;

/// Kept from the location decision until the session's store is open, so no
/// other migration can move the library in between. This platform runs no
/// migration, so there is nothing to keep locked.
#[cfg(not(windows))]
pub struct SessionLock;

/// Open the store for this session. `Ok(None)` means startup must stop: the
/// user was told that another window is still moving the library.
#[cfg(not(windows))]
pub fn open_session_store() -> Result<Option<(Store, SessionLock)>, String> {
    use super::{data_dir_override, DATA_DIR_ENV};

    if let Some(dir) = data_dir_override(std::env::var_os(DATA_DIR_ENV)) {
        return Store::open_in(&dir).map(|store| Some((store, SessionLock)));
    }
    match dirs::data_local_dir() {
        Some(dir) => {
            Store::open_in(&dir.join("hearthside")).map(|store| Some((store, SessionLock)))
        }
        None => Ok(None),
    }
}

/// One-line notice for the frontend, if any. There is no migration elsewhere.
#[cfg(not(windows))]
pub fn notice() -> Option<String> {
    None
}

#[cfg(windows)]
pub use imp::{notice, open_session_store, SessionLock};

#[cfg(windows)]
mod imp {
    use std::fs::{self, File, OpenOptions};
    use std::io::{ErrorKind, Write};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, MutexGuard, TryLockError as MutexTryLockError};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use rusqlite::backup::{Backup, StepResult};
    use rusqlite::Connection;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS,
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileRenameInfo, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_NORMAL,
        FILE_RENAME_INFO, FILE_SHARE_NONE, OPEN_EXISTING,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};

    use crate::engine::store::{OpenError, Store};
    use crate::engine::{data_dir_override, DATA_DIR_ENV};

    const DB_FILE: &str = "library.db";
    const CRASH_LOG: &str = "crash.log";
    const CRASH_LOG_MIGRATING: &str = "crash.log.migrating";
    const LOCK_FILE: &str = "migration.lock";
    const MIGRATION_LOG: &str = "migration.log";
    /// Written after the new database is published; only diagnostics.
    const MARKER_FILE: &str = "migration.done";

    /// Rename order for the legacy family: journal, WAL index, WAL, main
    /// last. With the main file renamed last, `library.db.claimed` existing
    /// is exactly "the whole family is claimed". SQLite derives sidecar
    /// names from the main name, so `library.db.claimed-wal` etc. still form
    /// a database the backup API can open.
    const CLAIM_ORDER: [&str; 4] = ["-journal", "-shm", "-wal", ""];

    /// Startup may wait this long for another process's copy. The holder is a
    /// live process doing a small copy, and the OS releases the lock if it
    /// dies; waiting longer would only hide a stuck process.
    const LOCK_TIMEOUT: Duration = Duration::from_secs(30);
    const LOCK_POLL: Duration = Duration::from_millis(25);
    /// A fallback database may vanish between the decision and the open; each
    /// retry runs the whole decision again.
    const OPEN_ATTEMPTS: usize = 4;

    /// Serializes callers inside one process; the file lock below coordinates
    /// separate processes, but the tests (and any future threaded caller) run
    /// two migrations in one process.
    static IN_PROCESS: Mutex<()> = Mutex::new(());

    /// One-line notice for the frontend, set by [`open_session_store`].
    static NOTICE: Mutex<Option<String>> = Mutex::new(None);

    /// The migration lock (in-process mutex + `migration.lock`), held from
    /// the location decision until the caller has opened its store. Empty
    /// when the session never needed it: a `HEARTHSIDE_DATA_DIR` override,
    /// or a database another window published while this one waited for the
    /// lock (opening a published database needs no migration).
    pub struct SessionLock {
        /// Only tests read this; dropping it is what releases the locks.
        #[allow(dead_code)]
        held: Option<HeldLock>,
    }

    struct HeldLock {
        /// Declared before the mutex so the OS lock is released first, in
        /// the reverse order the locks were taken.
        _file: File,
        _in_process: MutexGuard<'static, ()>,
    }

    impl SessionLock {
        fn none() -> SessionLock {
            SessionLock { held: None }
        }

        fn held(file: File, in_process: MutexGuard<'static, ()>) -> SessionLock {
            SessionLock {
                held: Some(HeldLock {
                    _file: file,
                    _in_process: in_process,
                }),
            }
        }

        /// Whether this session made its decision under the lock (tests).
        #[cfg(test)]
        fn is_held(&self) -> bool {
            self.held.is_some()
        }
    }

    /// What [`migrate_legacy`] did (or found already done).
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Outcome {
        /// The legacy library was claimed, copied and published; this session
        /// uses the new location.
        Migrated,
        /// A `library.db` already exists in the new location.
        NewExists,
        /// The legacy location has no `library.db`; fresh install.
        NoLegacy,
        /// The legacy database is open in another process: keep using it this
        /// session and retry on the next start. Nothing was renamed.
        UseLegacy,
        /// The copy after a claim failed: this session opens the claimed
        /// family directly, the next start retries the copy.
        UseClaimed,
        /// Another migration held the lock for the whole deadline and no
        /// database is published. Startup must ask the user to retry.
        ///
        /// Only [`migrate_legacy_inner`] returns this; startup turns the
        /// same lock failure into [`Session::LockTimeout`].
        #[cfg_attr(not(test), allow(dead_code))]
        LockTimeout,
        /// A database from an older build reappeared at the legacy location
        /// after the cutover. It is never touched or merged.
        LegacyReappeared { path: PathBuf },
        /// An interrupted claim has a sidecar under both names, so which one
        /// belongs to the main database cannot be decided. Nothing was
        /// touched; the legacy location stays in use this session.
        AmbiguousClaim { path: PathBuf },
    }

    impl Outcome {
        /// One-line message for the user when legacy data was deliberately
        /// left alone. `None` for every other outcome.
        fn notice(&self) -> Option<String> {
            match self {
                Outcome::LegacyReappeared { path } => Some(format!(
                    "Data from an older Hearthside version was found in {}; it was not imported.",
                    path.display()
                )),
                Outcome::UseLegacy => Some(
                    "The library is open in another window, so it stays in the old location \
                     for this session and moves on the next start."
                        .to_string(),
                ),
                Outcome::AmbiguousClaim { path } => Some(format!(
                    "An interrupted move needs attention: both {} and its claimed copy exist. \
                     Hearthside keeps using the old library for this session.",
                    path.display()
                )),
                _ => None,
            }
        }

        /// Where this session opens its store. `None` only for a lock
        /// timeout, which the caller resolves with the user.
        fn location(&self, legacy_dir: &Path, new_dir: &Path) -> Option<Location> {
            Some(match self {
                Outcome::LockTimeout => return None,
                Outcome::Migrated
                | Outcome::NewExists
                | Outcome::NoLegacy
                | Outcome::LegacyReappeared { .. } => Location::New(new_dir.to_path_buf()),
                Outcome::UseLegacy | Outcome::AmbiguousClaim { .. } => {
                    Location::Legacy(legacy_dir.to_path_buf())
                }
                Outcome::UseClaimed => Location::Claimed(legacy_dir.to_path_buf()),
            })
        }
    }

    /// How this session opens its database.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Location {
        /// New location: a fresh install may create the database here.
        New(PathBuf),
        /// Legacy location: open the existing database, never create one.
        Legacy(PathBuf),
        /// Claimed family of an interrupted copy: open it directly.
        Claimed(PathBuf),
    }

    impl Location {
        fn open(&self) -> Result<Store, OpenError> {
            match self {
                Location::New(dir) => {
                    fs::create_dir_all(dir).map_err(|e| {
                        OpenError::Failed(format!("cannot create {}: {e}", dir.display()))
                    })?;
                    Store::open_at(dir.join(DB_FILE)).map_err(OpenError::Failed)
                }
                Location::Legacy(dir) => Store::open_existing(&dir.join(DB_FILE)),
                Location::Claimed(dir) => Store::open_existing(&claimed_path(dir, "")),
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Config {
        lock_timeout: Duration,
        inject_copy_failure: bool,
    }

    impl Default for Config {
        fn default() -> Self {
            Self {
                lock_timeout: LOCK_TIMEOUT,
                inject_copy_failure: false,
            }
        }
    }

    enum Session {
        /// The location is only read by the tests, which assert that a
        /// fallback session opens the family it was told to. The lock is
        /// held until the caller drops it after building the engine state.
        Store(Store, #[allow(dead_code)] Location, SessionLock),
        LockTimeout,
    }

    /// One-line notice produced at startup, if any. Read by the frontend.
    pub fn notice() -> Option<String> {
        NOTICE.lock().ok().and_then(|notice| notice.clone())
    }

    fn set_notice(message: Option<String>) {
        if let Ok(mut notice) = NOTICE.lock() {
            *notice = message;
        }
    }

    /// Decide where the library lives and open it for this session.
    ///
    /// `HEARTHSIDE_DATA_DIR` keeps precedence over both locations and disables
    /// migration: it names an explicit data dir (tests, portable installs)
    /// that has no legacy predecessor.
    pub fn open_session_store() -> Result<Option<(Store, SessionLock)>, String> {
        if let Some(dir) = data_dir_override(std::env::var_os(DATA_DIR_ENV)) {
            return Store::open_in(&dir).map(|store| Some((store, SessionLock::none())));
        }
        // Roaming (legacy) → local (current). Where both resolve to the same
        // directory there is nothing to migrate.
        let (Some(roaming), Some(local)) = (dirs::data_dir(), dirs::data_local_dir()) else {
            return Ok(None);
        };
        let legacy_dir = roaming.join("hearthside");
        let new_dir = local.join("hearthside");
        if legacy_dir == new_dir {
            return Store::open_in(&new_dir).map(|store| Some((store, SessionLock::none())));
        }

        match open_session_store_inner(&legacy_dir, &new_dir, Config::default())? {
            Session::Store(store, _, lock) => Ok(Some((store, lock))),
            // The decision already checked that nothing is published; the
            // frontend cannot be shown yet, so tell the user natively.
            Session::LockTimeout => {
                show_lock_timeout();
                Ok(None)
            }
        }
    }

    fn open_session_store_inner(
        legacy_dir: &Path,
        new_dir: &Path,
        config: Config,
    ) -> Result<Session, String> {
        // Decide and open under the same migration lock: opening after the
        // lock is released would let another window claim or publish the
        // fallback family before this session's store exists. The guard is
        // handed to the caller and dropped once the engine state is built.
        for _ in 0..OPEN_ATTEMPTS {
            match lock_and_migrate(legacy_dir, new_dir, config) {
                Ok((outcome, lock)) => {
                    if let Some(message) = outcome.notice() {
                        note(new_dir, &message);
                    }
                    let Some(location) = outcome.location(legacy_dir, new_dir) else {
                        return Ok(Session::LockTimeout);
                    };
                    run_before_open_hook(&location);
                    match location.open() {
                        Ok(store) => {
                            set_notice(outcome.notice());
                            return Ok(Session::Store(store, location, lock));
                        }
                        // A non-migrating process moved the family after the
                        // decision; drop the lock and decide again.
                        Err(OpenError::Missing) => drop(lock),
                        Err(OpenError::Failed(e)) => return Err(e),
                    }
                }
                // The holder may have published while we waited; then its
                // complete database is the one to use and no migration lock
                // is needed to open it. Otherwise startup must stop: using
                // the legacy location now would race a copy still running.
                Err(LockError::Busy) if new_dir.join(DB_FILE).exists() => {
                    let location = Location::New(new_dir.to_path_buf());
                    return match location.open() {
                        Ok(store) => Ok(Session::Store(store, location, SessionLock::none())),
                        Err(OpenError::Failed(e)) => Err(e),
                        // `Location::New` creates the database; a missing
                        // file means it was removed under us.
                        Err(OpenError::Missing) => Err(format!(
                            "cannot open {}: the file disappeared",
                            new_dir.join(DB_FILE).display()
                        )),
                    };
                }
                Err(LockError::Busy) => return Ok(Session::LockTimeout),
                Err(LockError::Failed(e)) => return Err(e),
            }
        }
        Err(format!(
            "the library kept moving while {} was being opened",
            legacy_dir.display()
        ))
    }

    /// Windows cannot start behind a copy that outlived the deadline. The
    /// frontend does not exist yet, so use a native box, then let `run()`
    /// return (a clean exit).
    fn show_lock_timeout() {
        let text: Vec<u16> = "Hearthside is still moving your library in another window. \
                              Please start it again in a moment."
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let caption: Vec<u16> = "Hearthside Reader\0".encode_utf16().collect();
        // SAFETY: both strings are NUL-terminated UTF-16 and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    }

    #[cfg(test)]
    fn migrate_legacy(legacy_dir: &Path, new_dir: &Path) -> Result<Outcome, String> {
        migrate_legacy_inner(legacy_dir, new_dir, Config::default())
    }

    /// Test-only wrapper: decide and release the lock immediately. Startup
    /// uses [`lock_and_migrate`] and keeps the lock through its store open.
    #[cfg(test)]
    fn migrate_legacy_inner(
        legacy_dir: &Path,
        new_dir: &Path,
        config: Config,
    ) -> Result<Outcome, String> {
        match lock_and_migrate(legacy_dir, new_dir, config) {
            // Only startup needs the lock past the decision; this helper is
            // for tests that assert the outcome, so release it here.
            Ok((outcome, _lock)) => Ok(outcome),
            // The holder may have published while we waited; then its database
            // is the one to use. Otherwise startup must stop: using the legacy
            // location now would race a copy that is still running.
            Err(LockError::Busy) => Ok(if new_dir.join(DB_FILE).exists() {
                Outcome::NewExists
            } else {
                Outcome::LockTimeout
            }),
            Err(LockError::Failed(e)) => Err(e),
        }
    }

    enum LockError {
        /// Another migration held the lock for the whole deadline.
        Busy,
        Failed(String),
    }

    /// Take the migration locks and run the decision. The returned guard
    /// keeps them held so the caller can open its store before another
    /// migration may run.
    fn lock_and_migrate(
        legacy_dir: &Path,
        new_dir: &Path,
        config: Config,
    ) -> Result<(Outcome, SessionLock), LockError> {
        fs::create_dir_all(new_dir)
            .map_err(|e| LockError::Failed(format!("cannot create {}: {e}", new_dir.display())))?;

        // Only one process may migrate: a second copy could overwrite the
        // first or delete files the first is still reading. The lock dies
        // with its process, so a crash cannot leave it stale; the wait is
        // bounded because startup must not hang behind a stuck holder.
        let lock_path = new_dir.join(LOCK_FILE);
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| LockError::Failed(format!("cannot open {}: {e}", lock_path.display())))?;
        let deadline = Instant::now() + config.lock_timeout;
        let in_process = lock_in_process(deadline)?;
        try_lock_file(&lock_file, deadline)?;

        let lock = SessionLock::held(lock_file, in_process);
        let outcome = migrate_locked(legacy_dir, new_dir, config.inject_copy_failure)
            .map_err(LockError::Failed)?;
        Ok((outcome, lock))
    }

    fn lock_in_process(deadline: Instant) -> Result<MutexGuard<'static, ()>, LockError> {
        loop {
            match IN_PROCESS.try_lock() {
                Ok(guard) => return Ok(guard),
                // A panicking test must not poison the migration for the rest
                // of the process.
                Err(MutexTryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
                Err(MutexTryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(LockError::Busy);
                    }
                    std::thread::sleep(LOCK_POLL);
                }
            }
        }
    }

    fn try_lock_file(file: &File, deadline: Instant) -> Result<(), LockError> {
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(()),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(LockError::Busy);
                    }
                    std::thread::sleep(LOCK_POLL);
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(LockError::Failed(format!(
                        "cannot take migration lock: {e}"
                    )));
                }
            }
        }
    }

    /// Everything below runs under both locks.
    fn migrate_locked(
        legacy_dir: &Path,
        new_dir: &Path,
        inject_copy_failure: bool,
    ) -> Result<Outcome, String> {
        // A copy that was interrupted before publishing leaves a temp file; it
        // is never the only copy, so it can always go.
        remove_stale_temps(new_dir);

        let result = migrate_db(legacy_dir, new_dir, inject_copy_failure);

        // crash.log is independent of the database state: move it even when
        // the database stays on the legacy side, or a retry next start would
        // keep the old file around forever.
        if let Err(e) = merge_crash_log(legacy_dir, new_dir) {
            note(
                new_dir,
                &format!("could not move the legacy {CRASH_LOG}: {e}"),
            );
        }

        result
    }

    /// The on-disk state machine. Called with the migration lock held.
    fn migrate_db(
        legacy_dir: &Path,
        new_dir: &Path,
        inject_copy_failure: bool,
    ) -> Result<Outcome, String> {
        let legacy_db = legacy_dir.join(DB_FILE);
        let new_db = new_dir.join(DB_FILE);
        let claimed_main = claimed_path(legacy_dir, "");

        // The new location wins as soon as it has a database. From then on
        // nothing named library.db* in the legacy directory may be renamed or
        // deleted: a library.db there was recreated by an older build and is
        // only reported. Only our claimed leftovers are ours to clean up.
        if new_db.exists() {
            cleanup_claimed(legacy_dir, new_dir);
            return Ok(after_publish(legacy_dir, false));
        }

        // A claimed main file is a complete family from an interrupted copy:
        // it is the source to finish, never a database to open back up.
        if claimed_main.exists() {
            return finish_claimed(legacy_dir, new_dir, inject_copy_failure);
        }

        if !legacy_db.exists() {
            // Claimed sidecars without a main file are not a database.
            cleanup_claimed(legacy_dir, new_dir);
            return Ok(Outcome::NoLegacy);
        }

        // Claim the whole family, or finish a claim that stopped before the
        // main file was renamed. The gate fails while any process (an older
        // build) has the database open: only then is the family safe to move.
        let gate = match Gate::open(&legacy_db) {
            Ok(gate) => gate,
            Err(GateError::Busy) => return Ok(Outcome::UseLegacy),
            Err(GateError::NotFound) => return Ok(Outcome::NoLegacy),
            Err(GateError::Failed(e)) => {
                return Err(format!("cannot open {}: {e}", legacy_db.display()))
            }
        };
        match claim_family(&gate, legacy_dir)? {
            ClaimFamily::Claimed => {}
            ClaimFamily::Ambiguous { original } => {
                return Ok(Outcome::AmbiguousClaim { path: original })
            }
        }
        drop(gate);
        finish_claimed(legacy_dir, new_dir, inject_copy_failure)
    }

    /// Outcome once a database is published in the new location.
    fn after_publish(legacy_dir: &Path, migrated: bool) -> Outcome {
        if legacy_dir.join(DB_FILE).exists() {
            Outcome::LegacyReappeared {
                path: legacy_dir.to_path_buf(),
            }
        } else if migrated {
            Outcome::Migrated
        } else {
            Outcome::NewExists
        }
    }

    fn claimed_path(legacy_dir: &Path, suffix: &str) -> PathBuf {
        legacy_dir.join(format!("{DB_FILE}.claimed{suffix}"))
    }

    enum ClaimFamily {
        Claimed,
        /// A sidecar exists under both names: the interrupted claim cannot be
        /// resolved without guessing which file belongs to the main database.
        Ambiguous {
            original: PathBuf,
        },
    }

    /// Under the gate: classify the sidecars, rename every original to its
    /// claimed name, then rename the main file last through the gate handle.
    ///
    /// Classification happens before any rename, so an ambiguous family is
    /// left exactly as it was found. A failure part-way leaves a partial
    /// claim that the next start finishes; it must never be rolled back.
    fn claim_family(gate: &Gate, legacy_dir: &Path) -> Result<ClaimFamily, String> {
        for suffix in &CLAIM_ORDER[..3] {
            let original = legacy_dir.join(format!("{DB_FILE}{suffix}"));
            if original.exists() && claimed_path(legacy_dir, suffix).exists() {
                return Ok(ClaimFamily::Ambiguous { original });
            }
        }
        for suffix in &CLAIM_ORDER[..3] {
            let original = legacy_dir.join(format!("{DB_FILE}{suffix}"));
            if original.exists() {
                rename_no_replace(&original, &claimed_path(legacy_dir, suffix))
                    .map_err(|e| format!("cannot claim {}: {e}", original.display()))?;
            }
        }
        gate.rename_main(&claimed_path(legacy_dir, ""))
            .map_err(|e| format!("cannot claim {}: {e}", legacy_dir.join(DB_FILE).display()))?;
        Ok(ClaimFamily::Claimed)
    }

    enum Published {
        Ours,
        /// Another database appeared at the destination first; never replace it.
        SomeoneElse,
    }

    /// Copy the claimed family to a temp file and publish it. Failures are
    /// not rolled back: the claimed family stays the source for the next
    /// start and this session opens it directly.
    fn finish_claimed(
        legacy_dir: &Path,
        new_dir: &Path,
        inject_copy_failure: bool,
    ) -> Result<Outcome, String> {
        let claimed_db = claimed_path(legacy_dir, "");
        // The legacy gate proves the original main is unowned; the claimed
        // family needs the same proof before it is copied. A session that
        // fell back after a failed copy is still writing there, and copying
        // the family out from under it would strand its later writes. A busy
        // claimed main means this session must also use the claimed family
        // and touch nothing.
        match Gate::open(&claimed_db) {
            // The copy opens the database itself; the exclusive gate would
            // block that open.
            Ok(gate) => drop(gate),
            Err(GateError::Busy) => return Ok(Outcome::UseClaimed),
            // The family vanished under us; `Location::Claimed` opens it
            // without CREATE, so a missing file makes the caller re-decide.
            Err(GateError::NotFound) => return Ok(Outcome::UseClaimed),
            Err(GateError::Failed(e)) => {
                return Err(format!("cannot open {}: {e}", claimed_db.display()))
            }
        }

        let new_db = new_dir.join(DB_FILE);
        let tmp = new_dir.join(format!("{DB_FILE}.migrating-{}", std::process::id()));
        let _ = fs::remove_file(&tmp); // leftover from this pid's earlier attempt

        let result = copy_claimed(&claimed_db, &tmp, inject_copy_failure)
            .and_then(|()| publish_temp(&tmp, &new_db));

        match result {
            Ok(Published::Ours) => {
                write_marker(new_dir, legacy_dir);
                cleanup_claimed(legacy_dir, new_dir);
                Ok(after_publish(legacy_dir, true))
            }
            Ok(Published::SomeoneElse) => {
                // The published database is complete; our claimed copy is the
                // redundant one.
                let _ = fs::remove_file(&tmp);
                cleanup_claimed(legacy_dir, new_dir);
                Ok(after_publish(legacy_dir, false))
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                note(
                    new_dir,
                    &format!(
                        "could not copy the claimed library ({e}); using it directly for this \
                         session and retrying on the next start"
                    ),
                );
                Ok(Outcome::UseClaimed)
            }
        }
    }

    fn publish_temp(tmp: &Path, new_db: &Path) -> Result<Published, String> {
        // Cheap check; the no-replace rename below closes the remaining race.
        if new_db.exists() {
            return Ok(Published::SomeoneElse);
        }
        run_before_publish_hook(new_db);
        match rename_no_replace(tmp, new_db) {
            Ok(()) => Ok(Published::Ours),
            Err(RenameError::Exists) => Ok(Published::SomeoneElse),
            Err(e) => Err(format!(
                "cannot move the migrated database to {}: {e}",
                new_db.display()
            )),
        }
    }

    /// Copy the claimed database through SQLite's online backup API.
    ///
    /// The claimed family is nobody's live database: the original names are
    /// gone and the caller held an exclusive gate on it until just now, so a
    /// single full step with SQLite's short busy timeout is enough. The
    /// backup reads a consistent snapshot including WAL-only rows.
    fn copy_claimed(claimed_db: &Path, tmp: &Path, inject_failure: bool) -> Result<(), String> {
        if inject_failure {
            return Err("injected migration failure".into());
        }
        let source = Connection::open(claimed_db)
            .map_err(|e| format!("cannot open claimed database {}: {e}", claimed_db.display()))?;
        source
            .busy_timeout(Duration::from_secs(5))
            .map_err(|e| format!("busy_timeout on claimed database: {e}"))?;
        let mut dest =
            Connection::open(tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;

        {
            let backup = Backup::new(&source, &mut dest)
                .map_err(|e| format!("cannot start database backup: {e}"))?;
            match backup
                .step(-1)
                .map_err(|e| format!("database backup failed: {e}"))?
            {
                StepResult::Done => {}
                other => return Err(format!("database backup did not complete: {other:?}")),
            }
        }

        // Close before publishing: SQLite's open handle would block the rename
        // on Windows, and close() surfaces write errors that drop() would lose.
        dest.close()
            .map_err(|(_, e)| format!("cannot close migrated database: {e}"))?;
        Ok(())
    }

    fn write_marker(new_dir: &Path, legacy_dir: &Path) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let text = format!("migrated from {} at unix {secs}\n", legacy_dir.display());
        if let Err(e) = fs::write(new_dir.join(MARKER_FILE), text) {
            note(new_dir, &format!("could not write {MARKER_FILE}: {e}"));
        }
    }

    /// Remove the claimed family after its copy is published. Failures are
    /// logged and retried on the next start (claimed + published => cleanup).
    fn cleanup_claimed(legacy_dir: &Path, new_dir: &Path) {
        for suffix in CLAIM_ORDER {
            let claimed = claimed_path(legacy_dir, suffix);
            match fs::remove_file(&claimed) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => note(
                    new_dir,
                    &format!(
                        "could not remove {}: {e} (will retry next start)",
                        claimed.display()
                    ),
                ),
            }
        }
    }

    /// Remove `library.db.migrating-*` files left by a crashed copy. Only
    /// called under the migration lock, so no live migration owns one of these.
    fn remove_stale_temps(new_dir: &Path) {
        let prefix = format!("{DB_FILE}.migrating-");
        let entries = match fs::read_dir(new_dir) {
            Ok(entries) => entries,
            Err(_) => return,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with(&prefix) {
                continue;
            }
            if let Err(e) = fs::remove_file(entry.path()) {
                if e.kind() != ErrorKind::NotFound {
                    note(
                        new_dir,
                        &format!("could not remove stale {}: {e}", entry.path().display()),
                    );
                }
            }
        }
    }

    /// Claim the legacy crash log by renaming it, append it to the new log,
    /// then delete the claim.
    ///
    /// The rename is what makes the move safe: an older build that panics
    /// while we work creates a *new* legacy `crash.log` instead of appending
    /// to bytes we already read, so its entry is moved on a later start. An
    /// interrupted move (`.migrating` still present) is finished first.
    fn merge_crash_log(legacy_dir: &Path, new_dir: &Path) -> Result<(), String> {
        let legacy = legacy_dir.join(CRASH_LOG);
        let migrating = legacy_dir.join(CRASH_LOG_MIGRATING);
        if migrating.exists() {
            append_migrating_log(&migrating, new_dir)?;
        }
        if !legacy.exists() {
            return Ok(());
        }
        match rename_no_replace(&legacy, &migrating) {
            Ok(()) => {}
            Err(RenameError::Exists) => {
                return Err(format!(
                    "cannot claim {}: {} still exists",
                    legacy.display(),
                    migrating.display()
                ))
            }
            Err(e) => return Err(format!("cannot claim {}: {e}", legacy.display())),
        }
        append_migrating_log(&migrating, new_dir)
    }

    /// Append a claimed crash log to the new one, then drop the claim.
    ///
    /// The append is skipped when the new log already ends with exactly these
    /// bytes: that is a crash between the append and the delete, not a second
    /// event (renaming the source first keeps old builds out of the file).
    fn append_migrating_log(source: &Path, new_dir: &Path) -> Result<(), String> {
        let bytes = match fs::read(source) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("cannot read {}: {e}", source.display())),
        };
        if !bytes.is_empty() {
            fs::create_dir_all(new_dir)
                .map_err(|e| format!("cannot create {}: {e}", new_dir.display()))?;
            let target = new_dir.join(CRASH_LOG);
            let already_there = fs::read(&target)
                .map(|log| log.ends_with(&bytes))
                .unwrap_or(false);
            if !already_there {
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&target)
                    .map_err(|e| format!("cannot open {}: {e}", target.display()))?;
                file.write_all(&bytes)
                    .map_err(|e| format!("cannot append to {}: {e}", target.display()))?;
            }
        }
        fs::remove_file(source).map_err(|e| format!("cannot remove {}: {e}", source.display()))
    }

    /// Record a migration outcome in `migration.log`. Release GUI builds have
    /// no console (`windows_subsystem = "windows"`), and `crash.log` is
    /// reserved for panic entries, so diagnostics need a file of their own.
    fn note(dir: &Path, message: &str) {
        eprintln!("hearthside: {message}");
        let _ = fs::create_dir_all(dir);
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(MIGRATION_LOG));
        if let Ok(mut file) = file {
            let _ = writeln!(file, "--- migration at unix {secs} ---\n{message}\n");
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn os_error(code: u32) -> String {
        std::io::Error::from_raw_os_error(code as i32).to_string()
    }

    /// The exclusive gate: an open handle on the legacy database with DELETE
    /// access and share mode 0. It fails while any process holds the file
    /// open, and while it is held no connection can be opened.
    struct Gate(HANDLE);

    enum GateError {
        /// Another process has the database open (or denies access).
        Busy,
        /// The database vanished between the existence check and the open.
        NotFound,
        Failed(String),
    }

    impl Gate {
        fn open(db: &Path) -> Result<Gate, GateError> {
            let wide = wide(db);
            // SAFETY: `wide` is a NUL-terminated UTF-16 buffer; the returned
            // handle is closed by Drop.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    DELETE,
                    FILE_SHARE_NONE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                return Ok(Gate(handle));
            }
            let code = unsafe { GetLastError() };
            Err(match code {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => GateError::NotFound,
                ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED => GateError::Busy,
                _ => GateError::Failed(os_error(code)),
            })
        }

        fn rename_main(&self, to: &Path) -> Result<(), RenameError> {
            rename_through_handle(self.0, to)
        }
    }

    impl Drop for Gate {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateFileW and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Rename the open database through its gate handle with a no-replace
    /// rename. Going through the handle removes the window in which an older
    /// build could reopen the main file after the sidecars moved.
    fn rename_through_handle(handle: HANDLE, to: &Path) -> Result<(), RenameError> {
        use std::mem::{offset_of, size_of};
        use std::os::windows::ffi::OsStrExt;

        let mut name: Vec<u16> = to.as_os_str().encode_wide().collect();
        let name_bytes = name.len() * 2;
        // The API's path handling expects a NUL-terminated string even though
        // FileNameLength excludes the NUL; without it the parser reads past
        // the buffer (intermittent ERROR_INVALID_NAME).
        name.push(0);
        let header = offset_of!(FILE_RENAME_INFO, FileName);
        // FILE_RENAME_INFO ends in a one-element array; 8-byte words keep the
        // variable-length buffer aligned for the struct.
        let mut buf = vec![0u64; (header + name.len() * 2).div_ceil(size_of::<u64>())];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: the buffer is zeroed, aligned, and large enough for the
        // header plus the NUL-terminated name; the API only reads it during
        // the call.
        let ok = unsafe {
            (*info).Anonymous.ReplaceIfExists = false;
            (*info).RootDirectory = std::ptr::null_mut();
            (*info).FileNameLength = name_bytes as u32;
            std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
            SetFileInformationByHandle(
                handle,
                FileRenameInfo,
                info.cast::<std::ffi::c_void>(),
                (header + name.len() * 2) as u32,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(rename_error(unsafe { GetLastError() }))
        }
    }

    #[derive(Debug)]
    enum RenameError {
        /// The destination already exists; nothing was replaced.
        Exists,
        /// A sharing violation or access denied: a process has the file open.
        Busy,
        Other(String),
    }

    impl std::fmt::Display for RenameError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                RenameError::Exists => write!(f, "the destination already exists"),
                RenameError::Busy => write!(f, "the file is in use by another process"),
                RenameError::Other(e) => write!(f, "{e}"),
            }
        }
    }

    fn rename_error(code: u32) -> RenameError {
        match code {
            ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS => RenameError::Exists,
            ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED => RenameError::Busy,
            _ => RenameError::Other(os_error(code)),
        }
    }

    /// Rename that refuses to replace an existing destination.
    ///
    /// `std::fs::rename` replaces on Windows, which would let a racing database
    /// be clobbered. `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` is a
    /// single atomic operation that fails instead, and its error codes tell us
    /// the difference between "destination exists" and "source is open".
    fn rename_no_replace(from: &Path, to: &Path) -> Result<(), RenameError> {
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        let from_wide = wide(from);
        let to_wide = wide(to);
        // SAFETY: both pointers reference NUL-terminated UTF-16 buffers that
        // outlive the call; flags 0 means "fail if the destination exists".
        let ok = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), 0) };
        if ok != 0 {
            Ok(())
        } else {
            Err(rename_error(unsafe { GetLastError() }))
        }
    }

    // Test hooks: let a test race the publish or the fallback open. Thread
    // local so parallel tests cannot fire each other's hooks.
    #[cfg(test)]
    thread_local! {
        static BEFORE_PUBLISH: std::cell::RefCell<Option<Box<dyn FnOnce(&Path)>>> =
            std::cell::RefCell::new(None);
        static BEFORE_OPEN: std::cell::RefCell<Option<Box<dyn FnOnce(&Location)>>> =
            std::cell::RefCell::new(None);
    }

    #[cfg(test)]
    fn with_before_publish_hook(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_PUBLISH.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    #[cfg(test)]
    fn run_before_publish_hook(new_db: &Path) {
        BEFORE_PUBLISH.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook(new_db);
            }
        });
    }

    #[cfg(not(test))]
    fn run_before_publish_hook(_new_db: &Path) {}

    #[cfg(test)]
    fn with_before_open_hook(hook: impl FnOnce(&Location) + 'static) {
        BEFORE_OPEN.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    #[cfg(test)]
    fn run_before_open_hook(location: &Location) {
        BEFORE_OPEN.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook(location);
            }
        });
    }

    #[cfg(not(test))]
    fn run_before_open_hook(_location: &Location) {}

    #[cfg(test)]
    mod tests {
        use std::io::{BufRead, BufReader, Write};
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, ExitStatus, Stdio};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
        use std::sync::{Arc, Barrier};
        use std::thread;

        use crate::engine::store::{ReadingState, ZoomMode};

        use super::*;

        const CHILD_MODE_ENV: &str = "HEARTHSIDE_MIGRATE_CHILD";
        const CHILD_LEGACY_ENV: &str = "HEARTHSIDE_MIGRATE_LEGACY";
        const CHILD_NEW_ENV: &str = "HEARTHSIDE_MIGRATE_NEW";
        const CHILD_GO_ENV: &str = "HEARTHSIDE_MIGRATE_GO";
        /// Every pipe read and process wait is bounded by this.
        const CHILD_TIMEOUT: Duration = Duration::from_secs(15);

        /// Test-owned temporary directory: a name unique per process and
        /// test (tests run in parallel), removed when the test ends. A
        /// still-open file (a child a failing test did not stop, an
        /// unclosed store) makes removal fail; the error is ignored so the
        /// test's own failure is never masked.
        struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            fn new(tag: &str) -> TempDir {
                static NEXT: AtomicUsize = AtomicUsize::new(0);
                let path = std::env::temp_dir().join(format!(
                    "hearthside-migrate-{tag}-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = fs::remove_dir_all(&path);
                fs::create_dir_all(&path).expect("temp dir");
                TempDir { path }
            }
        }

        impl std::ops::Deref for TempDir {
            type Target = Path;

            fn deref(&self) -> &Path {
                &self.path
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        fn seed(store: &Store, doc_id: &str) {
            store
                .upsert_document(doc_id, r"C:\books\one.pdf", 42)
                .expect("upsert document");
            store
                .save_reading_state(
                    doc_id,
                    &ReadingState {
                        last_page: 7,
                        zoom_mode: ZoomMode::FitWidth,
                        zoom_scale: 1.75,
                    },
                )
                .expect("save reading state");
            store
                .toggle_bookmark(doc_id, 7, "teal", "Chapter seven")
                .expect("bookmark");
            store
                .set_bookmark_label(doc_id, 7, Some("Seven"))
                .expect("bookmark label");
            store
                .add_highlight(
                    doc_id,
                    7,
                    "rose",
                    &[[1.0, 2.0, 3.0, 4.0]],
                    "highlighted words",
                )
                .expect("highlight");
            store.set_setting("theme", "dark").expect("setting");
        }

        fn assert_seed_data(store: &Store, doc_id: &str) {
            let state = store.load_reading_state(doc_id).expect("reading state");
            assert_eq!(state.last_page, 7);
            assert_eq!(state.zoom_mode, ZoomMode::FitWidth);
            assert_eq!(state.zoom_scale, 1.75);

            let bookmarks = store.list_bookmarks(doc_id).expect("bookmarks");
            assert_eq!(bookmarks.len(), 1);
            assert_eq!(bookmarks[0].page, 7);
            assert_eq!(bookmarks[0].caption, "Chapter seven");
            assert_eq!(bookmarks[0].label.as_deref(), Some("Seven"));

            let highlights = store.list_highlights(doc_id).expect("highlights");
            assert_eq!(highlights.len(), 1);
            assert_eq!(highlights[0].text, "highlighted words");
            assert_eq!(highlights[0].quads, vec![[1.0, 2.0, 3.0, 4.0]]);

            assert_eq!(store.get_setting("theme").as_deref(), Some("dark"));
        }

        fn assert_seeded(store: &Store, doc_id: &str) {
            assert_seed_data(store, doc_id);
            let recents = store.list_recent_documents(10).expect("recents");
            assert_eq!(recents.len(), 1);
            assert_eq!(recents[0].page_count, 42);
        }

        /// Create a legacy family whose rows are committed only to the WAL: a
        /// writer keeps a WAL-mode connection open while the three files are
        /// copied, so the main file never sees a checkpoint.
        fn seed_wal_only(legacy: &Path, root: &Path) {
            let live = root.join("live");
            fs::create_dir_all(&live).expect("live dir");
            fs::create_dir_all(legacy).expect("legacy dir");
            drop(Store::open_at(live.join(DB_FILE)).expect("create schema"));

            let writer = Connection::open(live.join(DB_FILE)).expect("open writer");
            writer
                .pragma_update(None, "journal_mode", "WAL")
                .expect("wal mode");
            writer
                .pragma_update(None, "wal_autocheckpoint", "0")
                .expect("disable autocheckpoint");
            writer
                .execute(
                    "INSERT INTO documents (id, path, page_count, updated_at)
                     VALUES ('wal-doc', 'C:\\books\\wal.pdf', 9, unixepoch())",
                    [],
                )
                .expect("insert document");
            writer
                .execute(
                    "INSERT INTO highlights (doc_id, page, color, quads, text, created_at)
                     VALUES ('wal-doc', 3, 'teal', '[[0,1,2,3]]', 'row only in the wal', unixepoch())",
                    [],
                )
                .expect("insert highlight");

            for suffix in ["", "-wal", "-shm"] {
                fs::copy(
                    live.join(format!("{DB_FILE}{suffix}")),
                    legacy.join(format!("{DB_FILE}{suffix}")),
                )
                .unwrap_or_else(|e| panic!("copy {DB_FILE}{suffix}: {e}"));
            }
            drop(writer);
        }

        fn assert_wal_rows(store: &Store) {
            let highlights = store.list_highlights("wal-doc").expect("highlights");
            assert_eq!(highlights.len(), 1);
            assert_eq!(highlights[0].text, "row only in the wal");
            let recents = store.list_recent_documents(10).expect("recents");
            assert_eq!(recents.len(), 1);
            assert_eq!(recents[0].path, r"C:\books\wal.pdf");
        }

        /// Simulate a claim that stopped at a given point: move the requested
        /// sidecars (and only those) to their claimed names.
        fn claim_some(legacy: &Path, suffixes: &[&str]) {
            for suffix in suffixes {
                let original = legacy.join(format!("{DB_FILE}{suffix}"));
                if original.exists() {
                    fs::rename(&original, claimed_path(legacy, suffix)).expect("claim by hand");
                }
            }
        }

        /// Simulate a crash after the whole claim: every present file at its
        /// claimed name, no new database.
        fn claim_by_hand(legacy: &Path) {
            claim_some(legacy, &CLAIM_ORDER);
        }

        fn assert_no_claimed(legacy: &Path) {
            for suffix in CLAIM_ORDER {
                assert!(
                    !claimed_path(legacy, suffix).exists(),
                    "claimed {suffix} file must be gone"
                );
            }
        }

        fn assert_no_migrating_temp(new: &Path) {
            let prefix = format!("{DB_FILE}.migrating-");
            if let Ok(entries) = fs::read_dir(new) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    assert!(
                        !name.to_string_lossy().starts_with(&prefix),
                        "leftover temp file: {name:?}"
                    );
                }
            }
        }

        #[test]
        fn migrates_data_and_removes_legacy_files() {
            let root = TempDir::new("data");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            fs::write(legacy.join(CRASH_LOG), "old panic\n").expect("legacy crash log");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));

            for suffix in CLAIM_ORDER {
                assert!(
                    !legacy.join(format!("{DB_FILE}{suffix}")).exists(),
                    "legacy {DB_FILE}{suffix} should be gone"
                );
            }
            assert_no_claimed(&legacy);
            assert!(
                !legacy.join(CRASH_LOG).exists(),
                "legacy crash.log should be gone"
            );
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "old panic\n"
            );
            let marker = fs::read_to_string(new.join(MARKER_FILE)).expect("migration marker");
            assert!(
                marker.contains(&legacy.display().to_string()),
                "marker should name the source: {marker:?}"
            );

            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seeded(&store, "doc-1");
            drop(store);
        }

        #[test]
        fn uncheckpointed_wal_rows_survive_migration() {
            let root = TempDir::new("wal");
            let legacy = root.join("legacy");
            let new = root.join("new");
            seed_wal_only(&legacy, &root);
            assert!(
                fs::metadata(legacy.join(format!("{DB_FILE}-wal")))
                    .expect("legacy wal")
                    .len()
                    > 0
            );

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));

            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_wal_rows(&store);
            drop(store);
        }

        #[test]
        fn second_run_is_a_no_op() {
            let root = TempDir::new("idempotent");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            let before = fs::read(new.join(DB_FILE)).expect("read migrated db");
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NewExists));
            assert_eq!(
                fs::read(new.join(DB_FILE)).expect("read again"),
                before,
                "a second run must not touch the migrated database"
            );
            assert_no_claimed(&legacy);
        }

        #[test]
        fn legacy_reappearing_after_cutover_is_flagged_not_imported() {
            let root = TempDir::new("reappeared");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            let before = fs::read(new.join(DB_FILE)).expect("read migrated db");

            // An older build starts again and recreates the legacy database.
            fs::write(legacy.join(DB_FILE), b"an older build's database")
                .expect("recreate legacy db");

            let result = migrate_legacy(&legacy, &new);
            assert_eq!(
                result,
                Ok(Outcome::LegacyReappeared {
                    path: legacy.clone()
                })
            );
            let notice = result
                .as_ref()
                .ok()
                .and_then(Outcome::notice)
                .expect("notice");
            assert!(notice.contains(&legacy.display().to_string()), "{notice:?}");
            assert!(notice.contains("not imported"), "{notice:?}");

            assert_eq!(
                fs::read(new.join(DB_FILE)).expect("read new db"),
                before,
                "the published database must not be touched"
            );
            assert_eq!(
                fs::read(legacy.join(DB_FILE)).expect("read reappeared db"),
                b"an older build's database",
                "the reappeared database must be left alone"
            );
        }

        #[test]
        fn missing_legacy_database_is_a_fresh_start() {
            let root = TempDir::new("fresh");
            let legacy = root.join("legacy"); // never created
            let new = root.join("new");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert!(!new.join(DB_FILE).exists());
            let store = Location::New(new.clone())
                .open()
                .expect("fresh install may create");
            assert!(store.list_recent_documents(10).expect("recents").is_empty());
            drop(store);
        }

        #[test]
        fn in_process_concurrent_migrations_run_exactly_once() {
            let root = TempDir::new("race");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let barrier = Arc::new(Barrier::new(2));
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    let legacy = legacy.clone();
                    let new = new.clone();
                    let barrier = Arc::clone(&barrier);
                    thread::spawn(move || {
                        barrier.wait();
                        migrate_legacy(&legacy, &new)
                    })
                })
                .collect();
            let outcomes: Vec<_> = handles
                .into_iter()
                .map(|handle| handle.join().expect("migration thread"))
                .collect();

            let migrated = outcomes
                .iter()
                .filter(|o| **o == Ok(Outcome::Migrated))
                .count();
            let existing = outcomes
                .iter()
                .filter(|o| **o == Ok(Outcome::NewExists))
                .count();
            assert_eq!(
                (migrated, existing),
                (1, 1),
                "exactly one thread must migrate: {outcomes:?}"
            );

            assert_no_migrating_temp(&new);
            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seeded(&store, "doc-1");
            drop(store);
        }

        #[test]
        fn a_failed_copy_keeps_the_session_on_the_claimed_family() {
            let root = TempDir::new("copy-fail");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let config = Config {
                lock_timeout: LOCK_TIMEOUT,
                inject_copy_failure: true,
            };
            let Session::Store(store, location, lock) =
                open_session_store_inner(&legacy, &new, config).expect("session open")
            else {
                panic!("the session must open the claimed family");
            };
            assert!(lock.is_held(), "the session must decide under the lock");
            drop(lock);
            assert_eq!(location, Location::Claimed(legacy.clone()));
            store
                .upsert_document("late-doc", r"C:\books\late.pdf", 8)
                .expect("write through the claimed family");
            drop(store);

            assert!(
                claimed_path(&legacy, "").exists(),
                "a failed copy must not roll the claim back"
            );
            assert!(!legacy.join(DB_FILE).exists());
            assert!(!new.join(DB_FILE).exists());

            // The next start retries the copy and keeps the session's row.
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            assert_no_claimed(&legacy);
            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert!(
                recents.iter().any(|d| d.id == "late-doc"),
                "the row written on the claimed family must survive: {recents:?}"
            );
            drop(store);
        }

        #[test]
        fn a_claimed_family_in_use_is_not_copied_or_deleted() {
            let root = TempDir::new("claimed-busy");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            claim_by_hand(&legacy);
            let claimed_before = fs::read(claimed_path(&legacy, "")).expect("claimed main");

            // Another window already fell back to the claimed family after
            // a failed copy and is still writing to it.
            let mut child = ChildProcess::spawn("hold-claimed", &legacy, &new, &go);
            child.expect_line("CHILD_READY");

            assert_eq!(
                migrate_legacy(&legacy, &new),
                Ok(Outcome::UseClaimed),
                "another session's claimed family must never be copied"
            );
            assert!(
                !new.join(DB_FILE).exists(),
                "nothing may be published while the claimed family is in use"
            );
            assert!(
                claimed_path(&legacy, "").exists(),
                "the claimed family must not be deleted"
            );
            assert_eq!(
                fs::read(claimed_path(&legacy, "")).expect("claimed main"),
                claimed_before,
                "the claimed family must not be modified"
            );
            assert_no_migrating_temp(&new);

            // This session must open the same claimed family (without
            // creating one) rather than an empty database elsewhere.
            let store = Location::Claimed(legacy.clone())
                .open()
                .expect("claimed store");
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert!(
                recents.iter().any(|d| d.id == "claimed-doc"),
                "the other session's row must be visible: {recents:?}"
            );
            drop(store);

            child.release();

            // Once the other session is gone, the next start finishes the
            // move and keeps the rows it wrote to the claimed family.
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            assert_no_claimed(&legacy);
            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert!(
                recents.iter().any(|d| d.id == "claimed-doc"),
                "the row written on the claimed family must survive: {recents:?}"
            );
            drop(store);
        }

        #[test]
        fn every_partial_claim_boundary_completes_the_claim() {
            let sidecars = ["-journal", "-wal", "-shm"];
            for mask in 1..8u8 {
                let root = TempDir::new(&format!("partial-{mask}"));
                let legacy = root.join("legacy");
                let new = root.join("new");
                seed_wal_only(&legacy, &root);
                // A rollback-mode leftover; it must be renamed like any
                // other sidecar even though WAL databases ignore it.
                fs::write(legacy.join(format!("{DB_FILE}-journal")), b"").expect("empty journal");

                let subset: Vec<&str> = sidecars
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, suffix)| *suffix)
                    .collect();
                claim_some(&legacy, &subset);
                assert!(
                    legacy.join(DB_FILE).exists(),
                    "the main file is renamed last: {mask}"
                );

                assert_eq!(
                    migrate_legacy(&legacy, &new),
                    Ok(Outcome::Migrated),
                    "subset {subset:?}"
                );
                assert_no_claimed(&legacy);
                let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
                assert_wal_rows(&store);
                drop(store);
            }
        }

        #[test]
        fn an_ambiguous_partial_claim_is_left_alone() {
            let root = TempDir::new("ambiguous");
            let legacy = root.join("legacy");
            let new = root.join("new");
            seed_wal_only(&legacy, &root);
            // Both copies of the WAL exist: recovery cannot know which one
            // belongs to the main file.
            let original = legacy.join(format!("{DB_FILE}-wal"));
            let claimed = claimed_path(&legacy, "-wal");
            fs::copy(&original, &claimed).expect("copy wal to a claimed name");
            let journal = legacy.join(format!("{DB_FILE}-journal"));
            fs::write(&journal, b"").expect("empty journal");

            let main_before = fs::read(legacy.join(DB_FILE)).expect("main");
            let wal_before = fs::read(&original).expect("wal");
            let claimed_before = fs::read(&claimed).expect("claimed wal");

            let result = migrate_legacy(&legacy, &new);
            assert_eq!(
                result,
                Ok(Outcome::AmbiguousClaim {
                    path: original.clone()
                })
            );
            let notice = result
                .as_ref()
                .ok()
                .and_then(Outcome::notice)
                .expect("notice");
            assert!(notice.contains("interrupted move"), "{notice:?}");

            assert_eq!(fs::read(legacy.join(DB_FILE)).expect("main"), main_before);
            assert_eq!(fs::read(&original).expect("wal"), wal_before);
            assert_eq!(fs::read(&claimed).expect("claimed wal"), claimed_before);
            assert!(
                journal.exists(),
                "nothing may be renamed before the ambiguity is detected"
            );
            assert!(!new.join(DB_FILE).exists());

            // The untouched legacy family stays usable for this session.
            let store = Location::Legacy(legacy.clone())
                .open()
                .expect("legacy store");
            assert_wal_rows(&store);
            drop(store);
        }

        #[test]
        fn resumes_an_interrupted_claim_without_a_new_database() {
            let root = TempDir::new("resume-claim");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            claim_by_hand(&legacy);
            assert!(claimed_path(&legacy, "").exists());

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            assert_no_claimed(&legacy);
            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seeded(&store, "doc-1");
            drop(store);
        }

        #[test]
        fn resumes_cleanup_when_the_database_was_already_published() {
            let root = TempDir::new("resume-cleanup");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            claim_by_hand(&legacy);
            fs::create_dir_all(&new).expect("new dir");
            fs::write(new.join(DB_FILE), b"already published").expect("published db");
            let before = fs::read(new.join(DB_FILE)).expect("read published db");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NewExists));
            assert_eq!(
                fs::read(new.join(DB_FILE)).expect("read again"),
                before,
                "the published database must not be touched"
            );
            assert_no_claimed(&legacy);
        }

        #[test]
        fn published_database_never_touches_a_reappeared_legacy_library() {
            let root = TempDir::new("after-publish");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::create_dir_all(&new).expect("new dir");
            fs::write(new.join(DB_FILE), b"published").expect("published db");
            // An older build recreated the library while a claimed sidecar
            // from an interrupted migration is still around.
            fs::write(legacy.join(DB_FILE), b"an older build's database").expect("legacy db");
            fs::write(
                legacy.join(format!("{DB_FILE}-wal")),
                b"an older build's wal",
            )
            .expect("legacy wal");
            fs::write(claimed_path(&legacy, ""), b"our interrupted copy").expect("claimed main");
            fs::write(claimed_path(&legacy, "-wal"), b"our claimed wal").expect("claimed wal");

            let result = migrate_legacy(&legacy, &new);
            assert_eq!(
                result,
                Ok(Outcome::LegacyReappeared {
                    path: legacy.clone()
                })
            );
            let notice = result
                .as_ref()
                .ok()
                .and_then(Outcome::notice)
                .expect("notice");
            assert!(notice.contains("not imported"), "{notice:?}");

            assert_eq!(
                fs::read(new.join(DB_FILE)).expect("new db"),
                b"published",
                "the published database must not be touched"
            );
            assert_eq!(
                fs::read(legacy.join(DB_FILE)).expect("legacy db"),
                b"an older build's database",
                "a reappeared legacy database must never be renamed or deleted"
            );
            assert_eq!(
                fs::read(legacy.join(format!("{DB_FILE}-wal"))).expect("legacy wal"),
                b"an older build's wal",
                "legacy sidecars must be left alone after a publish"
            );
            assert_no_claimed(&legacy);
        }

        #[test]
        fn removes_abandoned_migration_temps() {
            let root = TempDir::new("temp");
            let legacy = root.join("legacy"); // no legacy database
            let new = root.join("new");
            fs::create_dir_all(&new).expect("new dir");
            let stale = new.join(format!("{DB_FILE}.migrating-999999"));
            fs::write(&stale, b"half-written copy").expect("stale temp");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert!(!stale.exists(), "the abandoned temp must be removed");
            assert_no_migrating_temp(&new);
        }

        #[test]
        fn publish_never_overwrites_a_database_that_appeared_first() {
            let root = TempDir::new("publish-race");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            with_before_publish_hook(|new_db| {
                fs::write(new_db, b"another writer").expect("simulate a racing publish");
            });
            let result = migrate_legacy(&legacy, &new);
            assert_eq!(
                result,
                Ok(Outcome::NewExists),
                "the racing database is not ours: {result:?}"
            );
            assert_eq!(
                fs::read(new.join(DB_FILE)).expect("read raced database"),
                b"another writer",
                "the racing database must not be overwritten"
            );
            // No rollback: the claim is now the redundant copy and is removed.
            assert_no_claimed(&legacy);
            assert!(!legacy.join(DB_FILE).exists());
            assert_no_migrating_temp(&new);
        }

        #[test]
        fn moves_a_legacy_crash_log_even_without_a_legacy_database() {
            let root = TempDir::new("crash-only");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::write(legacy.join(CRASH_LOG), "old panic\n").expect("legacy crash log");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "old panic\n"
            );
            assert!(!legacy.join(CRASH_LOG).exists());
        }

        #[test]
        fn appends_the_legacy_crash_log_instead_of_overwriting() {
            let root = TempDir::new("crash-append");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::create_dir_all(&new).expect("new dir");
            fs::write(legacy.join(CRASH_LOG), "old panic\n").expect("legacy crash log");
            fs::write(new.join(CRASH_LOG), "new panic\n").expect("new crash log");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "new panic\nold panic\n",
                "both logs must be kept"
            );
            assert!(!legacy.join(CRASH_LOG).exists());
        }

        #[test]
        fn a_crash_between_appending_and_deleting_does_not_duplicate_the_log() {
            let root = TempDir::new("crash-resume");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::create_dir_all(&new).expect("new dir");
            // The previous start appended the claimed bytes but crashed
            // before deleting the claim.
            fs::write(new.join(CRASH_LOG), "new panic\nold panic\n").expect("new crash log");
            fs::write(legacy.join(CRASH_LOG_MIGRATING), "old panic\n").expect("claimed log");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "new panic\nold panic\n",
                "the interrupted append must not be repeated"
            );
            assert!(!legacy.join(CRASH_LOG_MIGRATING).exists());
        }

        #[test]
        fn a_crash_log_created_after_the_claim_is_moved_next_time() {
            let root = TempDir::new("crash-later");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::write(legacy.join(CRASH_LOG), "first\n").expect("legacy crash log");
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "first\n"
            );

            // An older build panics while we keep running: it creates a new
            // legacy log instead of appending to the claimed one.
            fs::write(legacy.join(CRASH_LOG), "second\n").expect("new legacy crash log");
            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "first\nsecond\n"
            );
            assert!(!legacy.join(CRASH_LOG).exists());
        }

        #[test]
        fn an_existing_migrating_log_is_finished_before_the_next_claim() {
            let root = TempDir::new("crash-order");
            let legacy = root.join("legacy");
            let new = root.join("new");
            fs::create_dir_all(&legacy).expect("legacy dir");
            fs::create_dir_all(&new).expect("new dir");
            fs::write(new.join(CRASH_LOG), "base\n").expect("new crash log");
            fs::write(legacy.join(CRASH_LOG_MIGRATING), "older\n").expect("claimed log");
            fs::write(legacy.join(CRASH_LOG), "newer\n").expect("legacy crash log");

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::NoLegacy));
            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "base\nolder\nnewer\n",
                "the older claim is finished before the next log is claimed"
            );
            assert!(!legacy.join(CRASH_LOG).exists());
            assert!(!legacy.join(CRASH_LOG_MIGRATING).exists());
        }

        #[test]
        fn no_replace_rename_refuses_an_existing_destination() {
            let root = TempDir::new("no-replace");
            let from = root.join("from");
            let to = root.join("to");
            fs::write(&from, b"new").expect("source");
            fs::write(&to, b"old").expect("destination");

            assert!(matches!(
                rename_no_replace(&from, &to),
                Err(RenameError::Exists)
            ));
            assert_eq!(fs::read(&to).expect("destination"), b"old");
            assert_eq!(fs::read(&from).expect("source"), b"new");
        }

        #[test]
        fn legacy_in_use_falls_back_and_migrates_after_the_old_process_exits() {
            let root = TempDir::new("busy");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }
            // crash.log moves independently of the database fallback.
            fs::write(legacy.join(CRASH_LOG), "panic while the old build ran\n")
                .expect("legacy crash log");

            let mut child = ChildProcess::spawn("hold", &legacy, &new, &go);
            child.expect_line("CHILD_READY");

            let result = migrate_legacy(&legacy, &new);
            assert_eq!(result, Ok(Outcome::UseLegacy));
            let notice = result
                .as_ref()
                .ok()
                .and_then(Outcome::notice)
                .expect("notice");
            assert!(notice.contains("old location"), "{notice:?}");
            assert!(
                !new.join(DB_FILE).exists(),
                "no database may be created while the legacy one is in use"
            );
            assert_no_claimed(&legacy);
            assert!(
                legacy.join(DB_FILE).exists(),
                "the in-use legacy database must stay where it is"
            );

            // The fallback opens the legacy database without creating one.
            let store = Location::Legacy(legacy.clone())
                .open()
                .expect("legacy store");
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert!(
                recents.iter().any(|d| d.id == "child-doc"),
                "the child's row must be visible: {recents:?}"
            );
            drop(store);

            assert_eq!(
                fs::read_to_string(new.join(CRASH_LOG)).expect("new crash log"),
                "panic while the old build ran\n",
                "crash.log must move even when the database falls back"
            );
            assert!(!legacy.join(CRASH_LOG).exists());

            child.release();

            assert_eq!(migrate_legacy(&legacy, &new), Ok(Outcome::Migrated));
            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert_eq!(recents.len(), 2);
            assert!(
                recents.iter().any(|d| d.id == "child-doc"),
                "the row written while the old process held the database must survive"
            );
            drop(store);
        }

        #[test]
        fn a_vanished_fallback_is_redecided_and_never_recreated() {
            let root = TempDir::new("vanished");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let mut child = ChildProcess::spawn("hold", &legacy, &new, &go);
            child.expect_line("CHILD_READY");

            let fallback = legacy.clone();
            let hook_legacy = legacy.clone();
            with_before_open_hook(move |location| {
                assert_eq!(location, &Location::Legacy(fallback.clone()));
                // The old process exits and another window finishes the claim
                // before this session can open the fallback file.
                child.release();
                claim_by_hand(&hook_legacy);
            });

            let Session::Store(store, location, lock) =
                open_session_store_inner(&legacy, &new, Config::default()).expect("session open")
            else {
                panic!("the redecided session must open a store");
            };
            assert!(
                lock.is_held(),
                "the redecided session must decide under the lock"
            );
            drop(lock);
            assert_eq!(location, Location::New(new.clone()));
            assert!(
                !legacy.join(DB_FILE).exists(),
                "the fallback must never be recreated"
            );
            assert_seed_data(&store, "doc-1");
            let recents = store.list_recent_documents(10).expect("recents");
            assert!(
                recents.iter().any(|d| d.id == "child-doc"),
                "the old process's row must be migrated: {recents:?}"
            );
            drop(store);
        }

        #[test]
        fn the_migration_lock_is_held_until_the_store_is_open() {
            let root = TempDir::new("lock-through-open");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            // The hook runs after the decision and before the store open:
            // exactly where another window could previously slip in.
            let hook_legacy = legacy.clone();
            let hook_new = new.clone();
            let hook_go = go.clone();
            with_before_open_hook(move |location| {
                assert_eq!(location, &Location::New(hook_new.clone()));
                let mut probe =
                    ChildProcess::spawn("probe-lock", &hook_legacy, &hook_new, &hook_go);
                probe.expect_line("CHILD_LOCK busy");
                probe.release();
            });

            let Session::Store(store, location, lock) =
                open_session_store_inner(&legacy, &new, Config::default()).expect("session open")
            else {
                panic!("the session must open a store");
            };
            assert_eq!(location, Location::New(new.clone()));
            assert!(lock.is_held(), "the decision must be made under the lock");
            assert_seed_data(&store, "doc-1");

            // Still held while the session that decided it is alive...
            let mut probe = ChildProcess::spawn("probe-lock", &legacy, &new, &go);
            probe.expect_line("CHILD_LOCK busy");
            probe.release();

            // ...and released when the caller drops it after building its
            // engine state from the opened store.
            drop(store);
            drop(lock);
            let mut probe = ChildProcess::spawn("probe-lock", &legacy, &new, &go);
            probe.expect_line("CHILD_LOCK free");
            probe.release();
        }

        #[test]
        fn a_held_migration_lock_times_out_instead_of_falling_back() {
            let root = TempDir::new("lock-timeout");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let mut child = ChildProcess::spawn("lock", &legacy, &new, &go);
            child.expect_line("CHILD_READY");

            let config = Config {
                lock_timeout: Duration::from_millis(300),
                inject_copy_failure: false,
            };
            assert_eq!(
                migrate_legacy_inner(&legacy, &new, config),
                Ok(Outcome::LockTimeout),
                "a held lock must not fall back to the legacy database"
            );
            assert!(!new.join(DB_FILE).exists());
            assert!(legacy.join(DB_FILE).exists());
            assert_no_claimed(&legacy);

            // If the holder published while we waited, its database wins.
            fs::create_dir_all(&new).expect("new dir");
            fs::write(new.join(DB_FILE), b"published meanwhile").expect("published db");
            assert_eq!(
                migrate_legacy_inner(&legacy, &new, config),
                Ok(Outcome::NewExists)
            );
            child.release();
        }

        #[test]
        fn a_waiting_process_proceeds_when_the_lock_is_released() {
            let root = TempDir::new("lock-wait");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let mut child = ChildProcess::spawn("lock", &legacy, &new, &go);
            child.expect_line("CHILD_READY");

            let (sender, receiver) = mpsc::channel();
            let worker_legacy = legacy.clone();
            let worker_new = new.clone();
            let worker = thread::spawn(move || {
                let config = Config {
                    lock_timeout: Duration::from_secs(10),
                    inject_copy_failure: false,
                };
                let _ = sender.send(migrate_legacy_inner(&worker_legacy, &worker_new, config));
            });

            // The try_lock loop is waiting rather than timing out.
            assert!(
                matches!(
                    receiver.recv_timeout(Duration::from_millis(300)),
                    Err(RecvTimeoutError::Timeout)
                ),
                "the migration must wait for the lock"
            );
            child.release();
            let result = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("the migration must proceed once the lock is free");
            assert_eq!(result, Ok(Outcome::Migrated));
            worker.join().expect("migration thread");
        }

        #[test]
        fn concurrent_processes_migrate_exactly_once() {
            let root = TempDir::new("multi-process");
            let legacy = root.join("legacy");
            let new = root.join("new");
            let go = root.join("go");
            fs::create_dir_all(&legacy).expect("legacy dir");
            {
                let store = Store::open_at(legacy.join(DB_FILE)).expect("seed store");
                seed(&store, "doc-1");
            }

            let mut first = ChildProcess::spawn("migrate", &legacy, &new, &go);
            first.expect_line("CHILD_STARTED");
            let mut second = ChildProcess::spawn("migrate", &legacy, &new, &go);
            second.expect_line("CHILD_STARTED");

            fs::write(&go, b"").expect("release both children");
            let first_out = first.release();
            let second_out = second.release();
            let first = child_outcome(&first_out);
            let second = child_outcome(&second_out);

            assert_eq!(
                [&first, &second]
                    .iter()
                    .filter(|outcome| outcome.as_str() == "Migrated")
                    .count(),
                1,
                "exactly one process must migrate: {first} / {second}"
            );
            for outcome in [&first, &second] {
                assert!(
                    matches!(outcome.as_str(), "Migrated" | "NewExists"),
                    "both processes must use the new database: {outcome}"
                );
            }

            let store = Store::open_at(new.join(DB_FILE)).expect("open migrated store");
            assert_seeded(&store, "doc-1");
            drop(store);
        }

        /// Entry point for the child processes spawned above. Normally a no-op:
        /// the environment variable is only set by the parent test.
        #[test]
        fn child_helper_entry() {
            let mode = match std::env::var(CHILD_MODE_ENV) {
                Ok(mode) => mode,
                Err(_) => return,
            };
            let legacy =
                PathBuf::from(std::env::var_os(CHILD_LEGACY_ENV).expect("child legacy dir"));
            let new = PathBuf::from(std::env::var_os(CHILD_NEW_ENV).expect("child new dir"));
            let go = PathBuf::from(std::env::var_os(CHILD_GO_ENV).expect("child go file"));

            match mode.as_str() {
                "hold" => {
                    // Hold the legacy family open exactly like an older build.
                    let conn =
                        Connection::open(legacy.join(DB_FILE)).expect("child open legacy db");
                    conn.busy_timeout(Duration::from_secs(5))
                        .expect("busy timeout");
                    conn.pragma_update(None, "journal_mode", "WAL")
                        .expect("wal mode");
                    conn.execute(
                        "INSERT INTO documents (id, path, page_count, updated_at)
                         VALUES ('child-doc', 'C:\\books\\child.pdf', 11, unixepoch())",
                        [],
                    )
                    .expect("insert child document");
                    println!("CHILD_READY");
                    std::io::stdout().flush().expect("flush stdout");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                    drop(conn);
                }
                "hold-claimed" => {
                    // Hold the claimed family open like a session that fell
                    // back to it after a failed copy.
                    let store = Store::open_existing(&claimed_path(&legacy, ""))
                        .expect("child open claimed family");
                    store
                        .upsert_document("claimed-doc", r"C:\books\claimed.pdf", 12)
                        .expect("insert claimed document");
                    println!("CHILD_READY");
                    std::io::stdout().flush().expect("flush stdout");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                    drop(store);
                }
                "lock" => {
                    fs::create_dir_all(&new).expect("child new dir");
                    let file = OpenOptions::new()
                        .create(true)
                        .truncate(false)
                        .read(true)
                        .write(true)
                        .open(new.join(LOCK_FILE))
                        .expect("child lock file");
                    file.lock().expect("child take migration lock");
                    println!("CHILD_READY");
                    std::io::stdout().flush().expect("flush stdout");
                    let mut line = String::new();
                    let _ = std::io::stdin().read_line(&mut line);
                    drop(file);
                }
                "probe-lock" => {
                    // Report whether another process holds the migration
                    // lock. No stdin handshake: the answer is the exit.
                    let file = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(new.join(LOCK_FILE))
                        .expect("child probe lock file");
                    match file.try_lock() {
                        Ok(()) => println!("CHILD_LOCK free"),
                        Err(std::fs::TryLockError::WouldBlock) => println!("CHILD_LOCK busy"),
                        Err(std::fs::TryLockError::Error(e)) => println!("CHILD_LOCK error {e}"),
                    }
                    std::io::stdout().flush().expect("flush stdout");
                }
                "migrate" => {
                    println!("CHILD_STARTED");
                    std::io::stdout().flush().expect("flush stdout");
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !go.exists() {
                        assert!(Instant::now() < deadline, "the go file never appeared");
                        thread::sleep(Duration::from_millis(10));
                    }
                    match migrate_legacy_inner(&legacy, &new, Config::default()) {
                        Ok(outcome) => println!("CHILD_OUTCOME {}", outcome_name(&outcome)),
                        Err(e) => println!("CHILD_ERROR {e}"),
                    }
                    std::io::stdout().flush().expect("flush stdout");
                }
                other => panic!("unknown child mode: {other}"),
            }
        }

        fn outcome_name(outcome: &Outcome) -> &'static str {
            match outcome {
                Outcome::Migrated => "Migrated",
                Outcome::NewExists => "NewExists",
                Outcome::NoLegacy => "NoLegacy",
                Outcome::UseLegacy => "UseLegacy",
                Outcome::UseClaimed => "UseClaimed",
                Outcome::LockTimeout => "LockTimeout",
                Outcome::LegacyReappeared { .. } => "LegacyReappeared",
                Outcome::AmbiguousClaim { .. } => "AmbiguousClaim",
            }
        }

        fn child_outcome(output: &str) -> String {
            for line in output.lines() {
                if let Some(rest) = line.strip_prefix("CHILD_OUTCOME ") {
                    return rest.trim().to_string();
                }
                if let Some(rest) = line.strip_prefix("CHILD_ERROR ") {
                    panic!("child migration failed: {rest}");
                }
            }
            panic!("no child outcome in output:\n{output}");
        }

        /// A child process whose pipe reads and exit wait are always bounded;
        /// a test failure kills it instead of hanging the suite.
        struct ChildProcess {
            child: Child,
            lines: Receiver<String>,
        }

        impl ChildProcess {
            /// Run only [`child_helper_entry`] in a fresh copy of this test
            /// binary, so the child is a genuinely separate process with its
            /// own file handles and its own in-process mutex.
            fn spawn(mode: &str, legacy: &Path, new: &Path, go: &Path) -> ChildProcess {
                let mut child = Command::new(std::env::current_exe().expect("test executable"))
                    .arg("--exact")
                    .arg("engine::migrate::imp::tests::child_helper_entry")
                    .arg("--nocapture")
                    .env(CHILD_MODE_ENV, mode)
                    .env(CHILD_LEGACY_ENV, legacy)
                    .env(CHILD_NEW_ENV, new)
                    .env(CHILD_GO_ENV, go)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .expect("spawn child process");
                let stdout = child.stdout.take().expect("child stdout");
                let (sender, lines) = mpsc::channel();
                thread::spawn(move || {
                    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                        if sender.send(line).is_err() {
                            break;
                        }
                    }
                });
                ChildProcess { child, lines }
            }

            fn expect_line(&mut self, marker: &str) {
                let deadline = Instant::now() + CHILD_TIMEOUT;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match self.lines.recv_timeout(left) {
                        Ok(line) if line.contains(marker) => return,
                        Ok(_) => {}
                        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                            self.kill();
                            panic!("child did not print {marker} in time");
                        }
                    }
                }
            }

            /// Let the child finish and return everything it printed after the
            /// last line consumed by [`ChildProcess::expect_line`].
            fn release(mut self) -> String {
                if let Some(mut stdin) = self.child.stdin.take() {
                    let _ = writeln!(stdin, "go");
                }
                let deadline = Instant::now() + CHILD_TIMEOUT;
                let mut rest = String::new();
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match self.lines.recv_timeout(left) {
                        Ok(line) => {
                            rest.push_str(&line);
                            rest.push('\n');
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {
                            self.kill();
                            panic!("child did not finish in time:\n{rest}");
                        }
                    }
                }
                let status = self.wait_deadline();
                assert!(status.success(), "child failed ({status}):\n{rest}");
                rest
            }

            fn wait_deadline(&mut self) -> ExitStatus {
                let deadline = Instant::now() + CHILD_TIMEOUT;
                loop {
                    match self.child.try_wait().expect("try_wait") {
                        Some(status) => return status,
                        None if Instant::now() < deadline => {
                            thread::sleep(Duration::from_millis(10))
                        }
                        None => {
                            self.kill();
                            panic!("child did not exit in time");
                        }
                    }
                }
            }

            fn kill(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        impl Drop for ChildProcess {
            fn drop(&mut self) {
                // A panicking test must not leave a child holding the database
                // or the migration lock.
                if matches!(self.child.try_wait(), Ok(None)) {
                    self.kill();
                }
            }
        }
    }
}
