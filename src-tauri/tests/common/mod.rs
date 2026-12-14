//! Shared helpers for the integration tests that need an engine.

use std::ops::Deref;
use std::path::PathBuf;
use std::time::Duration;

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::EngineState;

/// An engine on its own throwaway database. Dropping it closes the store and
/// deletes the database with its SQLite sidecars, also when the test panics,
/// so test runs do not pile files up in the temp directory.
pub struct TempEngine {
    state: Option<EngineState>,
    db: PathBuf,
}

impl Deref for TempEngine {
    type Target = EngineState;

    fn deref(&self) -> &EngineState {
        self.state.as_ref().expect("engine is alive until drop")
    }
}

impl Drop for TempEngine {
    fn drop(&mut self) {
        // Close the store first: Windows refuses to delete an open database.
        drop(self.state.take());
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = self.db.clone().into_os_string();
            name.push(suffix);
            let file = PathBuf::from(name);
            // A background prefetch can hold the store for a moment after
            // the engine is dropped; give it a short while to let go.
            for _ in 0..20 {
                match std::fs::remove_file(&file) {
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ => break,
                }
            }
        }
    }
}

/// Each test gets its own database (tag + process id) so tests can run in
/// parallel.
pub fn temp_engine(tag: &str) -> TempEngine {
    let db = std::env::temp_dir().join(format!("hearthside-test-{tag}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let state = EngineState::with_store(Store::open_at(db.clone()).expect("temp store"));
    TempEngine {
        state: Some(state),
        db,
    }
}
