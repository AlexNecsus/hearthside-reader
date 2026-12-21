//! Window-slot allocation via per-user lock files.
//!
//! Slot N is owned by holding an exclusive handle to `<slots dir>/slot-N.lock`
//! for the process lifetime (`CreateFileW` with share mode 0). The OS enforces
//! exclusivity across processes and closes the handle when the process dies —
//! crashes included — so a stale `.lock` file left on disk does not block a
//! later launch: `OPEN_ALWAYS` reopens it, and an unheld file is claimable.
//! Slots are tried lowest first, so freed low numbers are reused.
//!
//! The slots dir sits beside the per-instance WebView2 profile folders under
//! the per-user app-local data root, so a normal and an elevated process of the
//! same user share one allocator. The root's ACL keeps other users out, but it
//! does not separate integrity levels: no-read-up is not set by default, so a
//! same-user low-integrity process can open an existing (unheld) lock file for
//! reading and thereby block later exclusive opens. In other words, any process
//! of the same user, at any integrity level, can block slots by holding a
//! handle to a lock file. That is only a denial of service — no data is
//! involved, and such a process could kill ours outright anyway.
//!
//! Non-Windows targets keep the pre-existing behaviour (every process gets
//! slot 1): the share-mode lock is a Win32 primitive, and multi-window is not
//! supported or tested there. `std::fs::File::try_lock` (Rust 1.89) would make
//! an flock-style allocator trivial, but the feature itself stays Windows-only.

use std::path::Path;
use std::sync::OnceLock;
#[cfg(windows)]
use std::time::Duration;

/// Above this many open windows the frontend shows a "may affect
/// performance" warning — a nudge, not a limit (user decision: no cap).
/// Only referenced from tests today; the frontend owns the threshold.
#[allow(dead_code)]
pub const WARN_THRESHOLD: u16 = 5;

/// Slots are scanned 1..=SLOT_SCAN_BOUND. There is deliberately no
/// user-facing cap (a warning replaces it); the bound only keeps a
/// pathological loop finite — reaching it means something else is wrong.
pub const SLOT_SCAN_BOUND: u16 = 128;

/// A held slot. Dropping it releases the lock. The app instead stores it in
/// [`CLAIMED`], whose static is never cleared — the OS releases the handle at
/// process exit.
pub struct SlotGuard {
    number: u16,
    /// Raw `HANDLE` from CreateFileW, kept for Drop. Stored as an integer so
    /// the guard is Send + Sync and can live in a static.
    #[cfg(windows)]
    handle: isize,
}

impl SlotGuard {
    pub fn number(&self) -> u16 {
        self.number
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
            // SAFETY: `handle` came from a successful CreateFileW and is closed
            // exactly once here; the field is private and never copied.
            unsafe {
                CloseHandle(self.handle as HANDLE);
            }
        }
    }
}

/// Startup outcome. These three cases must stay distinct. There is no
/// user-facing window cap anymore (a warning replaces it), so `Full` now
/// only means the pathological [`SLOT_SCAN_BOUND`] was exhausted — an
/// environment problem, not "five windows open".
pub enum ClaimResult {
    Slot(SlotGuard),
    Full,
    Unavailable(String),
}

impl ClaimResult {
    pub fn slot(&self) -> Option<u16> {
        match self {
            ClaimResult::Slot(guard) => Some(guard.number()),
            _ => None,
        }
    }

    pub fn full(&self) -> bool {
        matches!(self, ClaimResult::Full)
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            ClaimResult::Unavailable(error) => Some(error),
            _ => None,
        }
    }
}

static CLAIMED: OnceLock<ClaimResult> = OnceLock::new();

/// Claim the lowest free slot in `slots_dir` and keep it for the process
/// lifetime. Called once at startup; later calls return the first outcome.
pub fn claim(slots_dir: &Path) -> &'static ClaimResult {
    CLAIMED.get_or_init(|| claim_in(slots_dir))
}

/// The startup claim; `None` only before [`claim`] has run.
pub fn status() -> Option<&'static ClaimResult> {
    CLAIMED.get()
}

/// Extra full scans before believing every slot is held. A sharing violation
/// means *some* handle is open on the file, not necessarily another window:
/// antivirus and the search indexer can touch files briefly.
#[cfg(windows)]
const FULL_SCAN_RETRIES: u32 = 3;
/// Short pause between full scans (3 × 150 ms before `Full`).
#[cfg(windows)]
const FULL_SCAN_PAUSE: Duration = Duration::from_millis(150);

/// Claim the lowest free slot by exclusively opening `slot-N.lock`. Kept
/// separate from [`claim`] so tests can inject a scratch directory.
#[cfg(windows)]
pub fn claim_in(slots_dir: &Path) -> ClaimResult {
    // Missing parents are normal on a fresh profile; a failure here (e.g. the
    // path is a file) is an environment problem, never a full house.
    if let Err(error) = std::fs::create_dir_all(slots_dir) {
        return ClaimResult::Unavailable(format!(
            "cannot create slots dir {}: {error}",
            slots_dir.display()
        ));
    }
    // A scan that finds every slot taken is retried: a transient handle can
    // release it within a moment, and only a stable full house is the cap.
    for attempt in 0..=FULL_SCAN_RETRIES {
        if attempt > 0 {
            std::thread::sleep(FULL_SCAN_PAUSE);
        }
        match scan_slots(slots_dir) {
            Ok(Some(guard)) => return ClaimResult::Slot(guard),
            Ok(None) => continue, // all held; maybe only transiently
            Err(error) => return ClaimResult::Unavailable(error),
        }
    }
    ClaimResult::Full
}

/// One lowest-first pass over the lock files. `Ok(None)` means every slot up
/// to [`SLOT_SCAN_BOUND`] is held by some handle (possibly transiently — see
/// [`claim_in`]); with no user-facing cap this only means "something is
/// wrong", never "five windows are open".
#[cfg(windows)]
fn scan_slots(slots_dir: &Path) -> Result<Option<SlotGuard>, String> {
    for number in 1..=SLOT_SCAN_BOUND {
        match open_exclusive(&slots_dir.join(format!("slot-{number}.lock")))? {
            Some(handle) => return Ok(Some(SlotGuard { number, handle })),
            None => continue,
        }
    }
    Ok(None)
}

/// Open `path` with share mode 0 — the open itself is the lock. `Ok(None)`
/// means another handle holds it; every other failure is an error, not
/// "taken", so a permissions/path problem cannot masquerade as the cap.
#[cfg(windows)]
fn open_exclusive(path: &Path) -> Result<Option<isize>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_ALWAYS,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 path; the security and
    // template pointers are null and the flags are documented CreateFileW
    // values. On success the handle is owned by SlotGuard; on failure there
    // is no handle to close.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: GetLastError has no preconditions and must be read
        // immediately after the failed call, before any other Win32 call.
        let code = unsafe { GetLastError() };
        if code == ERROR_SHARING_VIOLATION {
            return Ok(None);
        }
        let detail = std::io::Error::from_raw_os_error(code as i32);
        return Err(format!("cannot open {}: {detail}", path.display()));
    }
    Ok(Some(handle as isize))
}

/// Non-Windows fallback: the app has no multi-window support there, so every
/// process keeps the pre-existing slot 1.
#[cfg(not(windows))]
pub fn claim_in(_slots_dir: &Path) -> ClaimResult {
    ClaimResult::Slot(SlotGuard { number: 1 })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    /// Per-test scratch directory; the pid keeps parallel test binaries apart
    /// and the name keeps parallel tests in this binary apart.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hearthside-slots-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn describe(result: &ClaimResult) -> String {
        match result {
            ClaimResult::Slot(guard) => format!("Slot({})", guard.number()),
            ClaimResult::Full => "Full".into(),
            ClaimResult::Unavailable(error) => format!("Unavailable({error})"),
        }
    }

    #[test]
    fn sequential_claims_fill_slots_without_a_cap() {
        // No user-facing cap: slots past the warn threshold still claim fine.
        let dir = scratch_dir("sequential");
        let mut held = Vec::new();
        for expected in 1..=(WARN_THRESHOLD + 3) {
            let claim = claim_in(&dir);
            assert_eq!(
                claim.slot(),
                Some(expected),
                "expected slot {expected}, got {}",
                describe(&claim)
            );
            match claim {
                ClaimResult::Slot(guard) => held.push(guard),
                _ => unreachable!(),
            }
        }
        for claim in held {
            drop(claim);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn held_slot_is_skipped_and_released_on_drop() {
        let dir = scratch_dir("held");
        let first = claim_in(&dir);
        assert_eq!(first.slot(), Some(1), "first claim: {}", describe(&first));
        // A second claim in this process sees slot 1 as taken (sharing mode
        // is per handle, not per process) and moves on.
        let second = claim_in(&dir);
        assert_eq!(
            second.slot(),
            Some(2),
            "held slot must be skipped, got {}",
            describe(&second)
        );
        // Dropping the holder releases the OS handle even though the file
        // remains on disk, so the lowest slot is free again.
        drop(first);
        let third = claim_in(&dir);
        assert_eq!(
            third.slot(),
            Some(1),
            "dropped slot must be claimable, got {}",
            describe(&third)
        );
        drop(second);
        drop(third);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_lock_files_do_not_block() {
        let dir = scratch_dir("stale");
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        // Simulate a crashed process: files exist but no handle holds them.
        for number in 1..=WARN_THRESHOLD {
            std::fs::write(dir.join(format!("slot-{number}.lock")), b"stale")
                .expect("write stale lock file");
        }
        let claim = claim_in(&dir);
        assert_eq!(
            claim.slot(),
            Some(1),
            "stale files must not look taken, got {}",
            describe(&claim)
        );
        drop(claim);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_holder_is_retried_not_treated_as_full() {
        let dir = scratch_dir("retry");
        let mut held = Vec::new();
        for _ in 1..=SLOT_SCAN_BOUND {
            match claim_in(&dir) {
                ClaimResult::Slot(guard) => held.push(guard),
                other => panic!("expected a slot, got {}", describe(&other)),
            }
        }
        // Release one slot from another thread shortly after the first scan:
        // a scanner's short-lived handle looks exactly like this to us.
        let transient = held.pop().expect("all slots held");
        let released = transient.number();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(transient);
        });
        let claim = claim_in(&dir);
        thread.join().expect("release thread");
        assert_eq!(
            claim.slot(),
            Some(released),
            "claim must retry past a transient handle instead of Full, got {}",
            describe(&claim)
        );
        drop(claim);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_process_holding_a_slot_is_seen_taken() {
        let dir = scratch_dir("cross-process");
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        let exe = std::env::current_exe().expect("test binary path");
        let mut child = std::process::Command::new(exe)
            .args([
                "instance::tests::child_claims_slot_and_holds",
                "--exact",
                "--nocapture",
            ])
            .env("HEARTHSIDE_TEST_SLOT_DIR", &dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn child test process");
        let stdout = child.stdout.take().expect("child stdout");
        let (sender, receiver) = std::sync::mpsc::channel();
        // Read the marker on a helper thread so a silent child cannot hang
        // the suite forever.
        std::thread::spawn(move || {
            let mut found = None;
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(value) = line.strip_prefix("HEARTHSIDE_SLOT=") {
                    found = value.trim().parse::<u16>().ok();
                    break;
                }
            }
            let _ = sender.send(found);
        });
        let held_slot = match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(Some(slot)) => slot,
            Ok(None) => {
                let _ = child.kill();
                panic!("child process never reported a held slot");
            }
            Err(_) => {
                let _ = child.kill();
                panic!("timed out waiting for the child to hold a slot");
            }
        };
        // While the child lives, its slot must look taken to us, so we land
        // on the next free one instead of sharing its WebView2 folder.
        let ours = claim_in(&dir);
        assert_ne!(
            ours.slot(),
            Some(held_slot),
            "parent claimed slot {held_slot}, which the child holds"
        );
        assert_eq!(
            ours.slot(),
            Some(if held_slot == 1 { 2 } else { 1 }),
            "unexpected parent slot: {}",
            describe(&ours)
        );
        drop(ours);
        child.kill().expect("kill child");
        child.wait().expect("wait for child to exit");
        // Process death releases the handle; only the file remains, so the
        // slot becomes claimable again without any cleanup.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let claim = claim_in(&dir);
            let released = claim.slot() == Some(held_slot);
            drop(claim);
            if released {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "slot {held_slot} was not released after the child exited"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Child half of `other_process_holding_a_slot_is_seen_taken`. It is a
    /// no-op in an ordinary suite run; the parent launches this exact test
    /// with `HEARTHSIDE_TEST_SLOT_DIR` set and keeps it alive until killed.
    #[test]
    fn child_claims_slot_and_holds() {
        let Some(dir) = std::env::var_os("HEARTHSIDE_TEST_SLOT_DIR") else {
            return;
        };
        let claim = claim_in(Path::new(&dir));
        let ClaimResult::Slot(guard) = claim else {
            panic!("child could not claim a slot: {}", describe(&claim));
        };
        // The leading newline keeps the marker on its own line even though
        // libtest prints "test instance::tests::child... " without a newline.
        println!("\nHEARTHSIDE_SLOT={}", guard.number());
        let _ = std::io::stdout().flush();
        // Block until the parent kills us or closes stdin, keeping the handle
        // open while it probes the allocator.
        let mut byte = [0u8; 1];
        let _ = std::io::stdin().read(&mut byte);
        drop(guard);
    }

    #[test]
    fn creation_error_is_unavailable_not_full() {
        let dir = scratch_dir("unavailable");
        // A regular file where the slots directory should be: opening a lock
        // file inside it can never succeed, and this is not the cap.
        std::fs::write(&dir, b"not a directory").expect("write file at slots path");
        let claim = claim_in(&dir);
        match claim {
            ClaimResult::Unavailable(error) => {
                assert!(
                    error.contains("slots dir"),
                    "error should name the slots dir: {error}"
                );
            }
            other => panic!("expected Unavailable, got {}", describe(&other)),
        }
        let _ = std::fs::remove_file(&dir);
    }
}
