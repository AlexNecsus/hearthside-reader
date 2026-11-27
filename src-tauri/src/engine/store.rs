//! SQLite sidecar storage (docs/research.md §4). Documents are keyed by
//! content hash so renaming or moving a file keeps its reading state;
//! PDFs themselves are never modified.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoomMode {
    FitPage,
    FitWidth,
    Custom,
}

impl ZoomMode {
    fn as_str(self) -> &'static str {
        match self {
            ZoomMode::FitPage => "fit-page",
            ZoomMode::FitWidth => "fit-width",
            ZoomMode::Custom => "custom",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "fit-width" => ZoomMode::FitWidth,
            "custom" => ZoomMode::Custom,
            _ => ZoomMode::FitPage,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingState {
    pub last_page: u16,
    pub zoom_mode: ZoomMode,
    pub zoom_scale: f32,
}

pub struct Store {
    conn: Mutex<Connection>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS documents (
  id TEXT PRIMARY KEY,
  path TEXT NOT NULL,
  page_count INTEGER NOT NULL,
  last_page INTEGER NOT NULL DEFAULT 0,
  zoom_mode TEXT NOT NULL DEFAULT 'fit-page',
  zoom_scale REAL NOT NULL DEFAULT 1.0,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);";

impl Store {
    /// Opens (creating if needed) the app database at
    /// `%APPDATA%/hearthside/library.db`.
    pub fn open() -> Result<Store, String> {
        let dir = dirs::data_dir()
            .ok_or("cannot locate app data directory")?
            .join("hearthside");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Store::open_at(dir.join("library.db"))
    }

    pub fn open_at(path: PathBuf) -> Result<Store, String> {
        let conn =
            Connection::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| format!("schema init failed: {e}"))?;
        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_document(&self, id: &str, path: &str, page_count: u16) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "INSERT INTO documents (id, path, page_count, updated_at)
                 VALUES (?1, ?2, ?3, unixepoch())
                 ON CONFLICT(id) DO UPDATE SET
                   path = excluded.path,
                   page_count = excluded.page_count,
                   updated_at = excluded.updated_at",
                params![id, path, page_count],
            )
            .map_err(|e| format!("upsert document: {e}"))?;
        Ok(())
    }

    pub fn load_reading_state(&self, id: &str) -> Option<ReadingState> {
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT last_page, zoom_mode, zoom_scale FROM documents WHERE id = ?1",
            params![id],
            |row| {
                let mode: String = row.get(1)?;
                Ok(ReadingState {
                    last_page: row.get(0)?,
                    zoom_mode: ZoomMode::from_str(&mode),
                    zoom_scale: row.get(2)?,
                })
            },
        )
        .ok()
    }

    pub fn save_reading_state(&self, id: &str, state: &ReadingState) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "UPDATE documents SET last_page = ?2, zoom_mode = ?3, zoom_scale = ?4,
                 updated_at = unixepoch() WHERE id = ?1",
                params![id, state.last_page, state.zoom_mode.as_str(), state.zoom_scale],
            )
            .map_err(|e| format!("save reading state: {e}"))?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .ok()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|e| format!("save setting: {e}"))?;
        Ok(())
    }
}

/// blake3 over file size + first and last 1 MB (docs/research.md §4): fast
/// on huge files and stable across renames/moves.
pub fn content_hash(path: &Path) -> Result<String, String> {
    const WINDOW: usize = 1024 * 1024;
    let mut file =
        File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size.to_le_bytes());
    let mut buf = vec![0u8; WINDOW.min(size as usize)];
    file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    hasher.update(&buf);
    if size > WINDOW as u64 {
        file.seek(SeekFrom::End(-(WINDOW as i64)))
            .map_err(|e| e.to_string())?;
        file.read_exact(&mut buf).map_err(|e| e.to_string())?;
        hasher.update(&buf);
    }
    Ok(hasher.finalize().to_hex().to_string())
}
