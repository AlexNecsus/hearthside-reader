//! Window-slot claiming via a named mutex per slot (Windows). Holding
//! "Local\hearthside-window-N" marks slot N as taken; the OS releases it
//! automatically when the process exits (crashes included) — no heartbeat
//! or stale-state cleanup. CreateMutexW is atomic, so simultaneous
//! launches can never claim the same slot. On non-Windows targets every
//! process just gets slot 1 (multi-window is untested there anyway).

use std::sync::atomic::{AtomicI16, Ordering};

/// Maximum simultaneous windows (user decision: 5).
pub const MAX_WINDOWS: i16 = 5;

/// 0 = nothing claimed yet / cap reached; otherwise the slot number.
static SLOT: AtomicI16 = AtomicI16::new(0);

/// Claim the lowest free window slot. Returns None when all
/// MAX_WINDOWS slots are already held by other instances. Called once
/// at startup; the claimed mutex handle is intentionally never closed —
/// process teardown releases it.
#[cfg(windows)]
pub fn claim() -> Option<u16> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    for n in 1..=MAX_WINDOWS {
        let name: Vec<u16> = format!("Local\\hearthside-window-{n}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: name is a valid null-terminated UTF-16 buffer; the
        // returned handle is either closed (slot taken) or deliberately
        // leaked until process exit (slot ours).
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            continue;
        }
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            SLOT.store(n, Ordering::SeqCst);
            return Some(n as u16);
        }
        unsafe { CloseHandle(handle) };
    }
    None
}

/// Non-Windows fallback: no OS primitive needed on our single target.
#[cfg(not(windows))]
pub fn claim() -> Option<u16> {
    SLOT.store(1, Ordering::SeqCst);
    Some(1)
}

/// The slot claimed at startup; None if the cap was reached.
pub fn slot() -> Option<u16> {
    match SLOT.load(Ordering::SeqCst) {
        0 => None,
        n => Some(n as u16),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_claims_fill_slots_then_cap() {
        // Each claim in this process must see the previous claims as
        // taken (we hold those mutexes), so slots climb to the cap.
        for n in 1..=MAX_WINDOWS {
            assert_eq!(claim(), Some(n as u16));
        }
        assert_eq!(claim(), None);
        assert_eq!(slot(), Some(MAX_WINDOWS as u16));
    }
}
