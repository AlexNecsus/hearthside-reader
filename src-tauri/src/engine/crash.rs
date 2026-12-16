//! Panic hook that appends a crash entry (payload, location, thread,
//! backtrace) to `%LOCALAPPDATA%/hearthside/crash.log` (or under
//! `HEARTHSIDE_DATA_DIR` when set). A GUI build has no console — without a
//! file log, panics vanish silently.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Install before anything can panic (`run()`'s first statement). Logging
/// failures are ignored: the hook must never panic itself.
pub fn install_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(|s| s.as_str()))
            .unwrap_or("non-string panic payload");
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".into());
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = format_entry(payload, &location, &thread, secs, &backtrace.to_string());
        if let Some(dir) = log_dir() {
            let _ = append(&dir, &entry);
        }
        eprint!("{entry}");
    }));
}

fn log_dir() -> Option<PathBuf> {
    super::data_dir()
}

fn format_entry(payload: &str, location: &str, thread: &str, secs: u64, backtrace: &str) -> String {
    format!(
        "--- crash at unix {secs} ---\nthread '{thread}' panicked at {location}\n{payload}\n{backtrace}\n\n"
    )
}

fn append(dir: &Path, entry: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("crash.log"))?;
    file.write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_creates_dir_and_appends_in_order() {
        let dir = std::env::temp_dir().join(format!("hearthside-crash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        append(&dir, "first\n").expect("first append");
        append(&dir, "second\n").expect("second append");
        let log = std::fs::read_to_string(dir.join("crash.log")).expect("read log");
        assert_eq!(log, "first\nsecond\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn entry_contains_payload_location_thread_and_time() {
        let entry = format_entry("boom", "src/lib.rs:1:1", "main", 42, "backtrace here");
        assert!(entry.contains("boom"));
        assert!(entry.contains("src/lib.rs:1:1"));
        assert!(entry.contains("thread 'main'"));
        assert!(entry.contains("unix 42"));
        assert!(entry.contains("backtrace here"));
    }
}
