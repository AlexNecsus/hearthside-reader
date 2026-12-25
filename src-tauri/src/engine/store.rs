//! SQLite sidecar storage (docs/research.md §4). Documents are keyed by
//! content hash so renaming or moving a file keeps its reading state;
//! PDFs themselves are never modified.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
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

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub page: u16,
    pub color: String,
    pub label: Option<String>,
    pub caption: String,
}

/// A persisted highlight: quads are `[x, y, width, height]` in unrotated page
/// points (Okular's lesson — geometry survives zoom, window reflow, and even
/// engine swaps).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    pub id: i64,
    pub page: u16,
    pub color: String,
    pub quads: Vec<[f32; 4]>,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDoc {
    pub id: String,
    pub path: String,
    pub page_count: u16,
    pub last_page: u16,
    pub bookmark_count: i64,
    pub bookmark_color: Option<String>,
    pub updated_at: i64,
}

/// Undo payload for a shelf removal: the document row plus its annotations,
/// captured before deletion. Deliberately not serializable: it holds the
/// file's path, so it must not travel through the webview.
#[derive(Clone, Debug)]
pub struct RemovedDoc {
    pub id: String,
    pub path: String,
    pub page_count: u16,
    pub last_page: u16,
    pub zoom_mode: String,
    pub zoom_scale: f64,
    pub updated_at: i64,
    pub bookmarks: Vec<RemovedBookmark>,
    pub highlights: Vec<RemovedHighlight>,
    /// The "looks scanned" notice was dismissed for this document.
    pub scanned_dismissed: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RemovedBookmark {
    pub page: u16,
    pub color: String,
    pub label: Option<String>,
    pub caption: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct RemovedHighlight {
    pub page: u16,
    pub color: String,
    pub quads: String,
    pub text: String,
    pub created_at: i64,
}

pub struct Store {
    conn: Mutex<Connection>,
}

/// Why [`Store::open_existing`] failed.
#[derive(Debug)]
pub enum OpenError {
    /// The database file is gone; the caller's location decision is stale.
    Missing,
    Failed(String),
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
);
CREATE TABLE IF NOT EXISTS bookmarks (
  doc_id TEXT NOT NULL,
  page INTEGER NOT NULL,
  color TEXT NOT NULL DEFAULT 'lavender',
  label TEXT,
  caption TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  PRIMARY KEY (doc_id, page)
);
CREATE TABLE IF NOT EXISTS highlights (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  doc_id TEXT NOT NULL,
  page INTEGER NOT NULL,
  color TEXT NOT NULL,
  quads TEXT NOT NULL,
  text TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_highlights_doc ON highlights(doc_id);
CREATE INDEX IF NOT EXISTS idx_bookmarks_doc ON bookmarks(doc_id);";

impl Store {
    /// Opens (creating if needed) `library.db` in `dir`.
    ///
    /// Only the new location and a genuine fresh install may come here: a
    /// fallback session must never create a database where the library is
    /// not, or its edits would be stranded in an empty file.
    pub fn open_in(dir: &Path) -> Result<Store, String> {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Store::open_at(dir.join("library.db"))
    }

    pub fn open_at(path: PathBuf) -> Result<Store, String> {
        let conn =
            Connection::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        Store::init(conn, &path)
    }

    /// Opens an existing database read-write and never creates it.
    ///
    /// Fallback locations use this: a missing file means another process
    /// moved the library after the decision, and the caller must re-decide
    /// instead of leaving an empty database behind.
    pub fn open_existing(path: &Path) -> Result<Store, OpenError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI;
        let conn = Connection::open_with_flags(path, flags).map_err(|e| match e {
            rusqlite::Error::SqliteFailure(err, _)
                if err.code == rusqlite::ErrorCode::CannotOpen =>
            {
                OpenError::Missing
            }
            e => OpenError::Failed(format!("cannot open {}: {e}", path.display())),
        })?;
        Store::init(conn, path).map_err(OpenError::Failed)
    }

    fn init(conn: Connection, path: &Path) -> Result<Store, String> {
        // Multiple windows = multiple processes writing concurrently.
        // WAL lets readers not block writers; busy_timeout absorbs short
        // cross-process lock contention instead of erroring SQLITE_BUSY.
        conn.pragma_update(None, "busy_timeout", "5000")
            .map_err(|e| format!("busy_timeout pragma: {e}"))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("journal_mode pragma: {e}"))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| format!("schema init failed for {}: {e}", path.display()))?;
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

    /// Stored path for a document id, for opening from the shelf: the shelf
    /// names the user's own library entry, never a raw webview path.
    pub fn document_path(&self, id: &str) -> Result<Option<String>, String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .query_row(
                "SELECT path FROM documents WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("lookup document: {e}"))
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

    /// Returns true if the bookmark was added, false if it was removed.
    pub fn toggle_bookmark(
        &self,
        doc_id: &str,
        page: u16,
        color: &str,
        caption: &str,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "store poisoned")?;
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM bookmarks WHERE doc_id = ?1 AND page = ?2",
                params![doc_id, page],
                |_| Ok(true),
            )
            .unwrap_or(false);
        if exists {
            conn.execute(
                "DELETE FROM bookmarks WHERE doc_id = ?1 AND page = ?2",
                params![doc_id, page],
            )
            .map_err(|e| format!("remove bookmark: {e}"))?;
            Ok(false)
        } else {
            conn.execute(
                "INSERT INTO bookmarks (doc_id, page, color, caption, created_at)
                 VALUES (?1, ?2, ?3, ?4, unixepoch())",
                params![doc_id, page, color, caption],
            )
            .map_err(|e| format!("add bookmark: {e}"))?;
            Ok(true)
        }
    }

    pub fn list_bookmarks(&self, doc_id: &str) -> Result<Vec<Bookmark>, String> {
        let conn = self.conn.lock().map_err(|_| "store poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT page, color, label, caption FROM bookmarks
                 WHERE doc_id = ?1 ORDER BY page",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![doc_id], |row| {
                Ok(Bookmark {
                    page: row.get(0)?,
                    color: row.get(1)?,
                    label: row.get(2)?,
                    caption: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("list bookmarks: {e}"))
    }

    pub fn set_bookmark_color(&self, doc_id: &str, page: u16, color: &str) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "UPDATE bookmarks SET color = ?3 WHERE doc_id = ?1 AND page = ?2",
                params![doc_id, page, color],
            )
            .map_err(|e| format!("bookmark color: {e}"))?;
        Ok(())
    }

    pub fn set_bookmark_label(
        &self,
        doc_id: &str,
        page: u16,
        label: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "UPDATE bookmarks SET label = ?3 WHERE doc_id = ?1 AND page = ?2",
                params![doc_id, page, label],
            )
            .map_err(|e| format!("bookmark label: {e}"))?;
        Ok(())
    }

    pub fn add_highlight(
        &self,
        doc_id: &str,
        page: u16,
        color: &str,
        quads: &[[f32; 4]],
        text: &str,
    ) -> Result<i64, String> {
        let quads_json = serde_json::to_string(quads).map_err(|e| e.to_string())?;
        let conn = self.conn.lock().map_err(|_| "store poisoned")?;
        conn.execute(
            "INSERT INTO highlights (doc_id, page, color, quads, text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())",
            params![doc_id, page, color, quads_json, text],
        )
        .map_err(|e| format!("add highlight: {e}"))?;
        Ok(conn.last_insert_rowid())
    }

    pub fn remove_highlight(&self, doc_id: &str, id: i64) -> Result<(), String> {
        self.conn
            .lock()
            .map_err(|_| "store poisoned")?
            .execute(
                "DELETE FROM highlights WHERE doc_id = ?1 AND id = ?2",
                params![doc_id, id],
            )
            .map_err(|e| format!("remove highlight: {e}"))?;
        Ok(())
    }

    pub fn list_highlights(&self, doc_id: &str) -> Result<Vec<Highlight>, String> {
        let conn = self.conn.lock().map_err(|_| "store poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT id, page, color, quads, text FROM highlights
                 WHERE doc_id = ?1 ORDER BY page, id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![doc_id], |row| {
                let quads_json: String = row.get(3)?;
                Ok(Highlight {
                    id: row.get(0)?,
                    page: row.get(1)?,
                    color: row.get(2)?,
                    quads: serde_json::from_str(&quads_json).unwrap_or_default(),
                    text: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("list highlights: {e}"))
    }

    /// Removes a document and its annotations in ONE transaction (a busy
    /// database rolls back whole, never half) and returns everything needed
    /// to put it back — the undo payload.
    /// The file on disk is never touched.
    pub fn delete_document(&self, id: &str) -> Result<RemovedDoc, String> {
        let mut conn = self.conn.lock().map_err(|_| "store poisoned")?;
        // Immediate: a deferred transaction that reads first cannot wait for
        // another window's write, it fails with SQLITE_BUSY_SNAPSHOT.
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("begin remove: {e}"))?;
        let (path, page_count, last_page, zoom_mode, zoom_scale, updated_at) = tx
            .query_row(
                "SELECT path, page_count, last_page, zoom_mode, zoom_scale, updated_at
                 FROM documents WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| format!("read document: {e}"))?
            .ok_or("document not in library")?;
        let bookmarks = {
            let mut stmt = tx
                .prepare(
                    "SELECT page, color, label, caption, created_at
                     FROM bookmarks WHERE doc_id = ?1 ORDER BY page",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![id], |row| {
                    Ok(RemovedBookmark {
                        page: row.get(0)?,
                        color: row.get(1)?,
                        label: row.get(2)?,
                        caption: row.get(3)?,
                        created_at: row.get(4)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("read bookmarks: {e}"))?
        };
        let highlights = {
            let mut stmt = tx
                .prepare(
                    "SELECT page, color, quads, text, created_at
                     FROM highlights WHERE doc_id = ?1 ORDER BY id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![id], |row| {
                    Ok(RemovedHighlight {
                        page: row.get(0)?,
                        color: row.get(1)?,
                        quads: row.get(2)?,
                        text: row.get(3)?,
                        created_at: row.get(4)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("read highlights: {e}"))?
        };
        let scanned_key = format!("scanned-dismissed:{id}");
        let scanned_dismissed = tx
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![scanned_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("read setting: {e}"))?;
        tx.execute("DELETE FROM bookmarks WHERE doc_id = ?1", params![id])
            .map_err(|e| format!("delete bookmarks: {e}"))?;
        tx.execute("DELETE FROM highlights WHERE doc_id = ?1", params![id])
            .map_err(|e| format!("delete highlights: {e}"))?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![scanned_key],
        )
        .map_err(|e| format!("delete setting: {e}"))?;
        tx.execute("DELETE FROM documents WHERE id = ?1", params![id])
            .map_err(|e| format!("delete document: {e}"))?;
        tx.commit().map_err(|e| format!("commit remove: {e}"))?;
        Ok(RemovedDoc {
            id: id.to_string(),
            path,
            page_count,
            last_page,
            zoom_mode,
            zoom_scale,
            updated_at,
            bookmarks,
            highlights,
            scanned_dismissed,
        })
    }

    /// Puts a removed document and its annotations back exactly (undo of
    /// [`delete_document`]), in one transaction.
    pub fn restore_document(&self, removed: &RemovedDoc) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|_| "store poisoned")?;
        let tx = conn.transaction().map_err(|e| format!("begin restore: {e}"))?;
        tx.execute(
            "INSERT INTO documents (id, path, page_count, last_page, zoom_mode, zoom_scale, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                 last_page = excluded.last_page,
                 zoom_mode = excluded.zoom_mode,
                 zoom_scale = excluded.zoom_scale,
                 updated_at = excluded.updated_at",
            params![
                removed.id,
                removed.path,
                removed.page_count,
                removed.last_page,
                removed.zoom_mode,
                removed.zoom_scale,
                removed.updated_at
            ],
        )
        .map_err(|e| format!("restore document: {e}"))?;
        for bm in &removed.bookmarks {
            tx.execute(
                "INSERT INTO bookmarks (doc_id, page, color, label, caption, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(doc_id, page) DO UPDATE SET
                     color = excluded.color,
                     label = excluded.label,
                     caption = excluded.caption",
                params![removed.id, bm.page, bm.color, bm.label, bm.caption, bm.created_at],
            )
            .map_err(|e| format!("restore bookmark: {e}"))?;
        }
        for hl in &removed.highlights {
            tx.execute(
                "INSERT INTO highlights (doc_id, page, color, quads, text, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![removed.id, hl.page, hl.color, hl.quads, hl.text, hl.created_at],
            )
            .map_err(|e| format!("restore highlight: {e}"))?;
        }
        if let Some(value) = &removed.scanned_dismissed {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![format!("scanned-dismissed:{}", removed.id), value],
            )
            .map_err(|e| format!("restore setting: {e}"))?;
        }
        tx.commit().map_err(|e| format!("commit restore: {e}"))?;
        Ok(())
    }

    pub fn list_recent_documents(&self, limit: u32) -> Result<Vec<RecentDoc>, String> {
        let conn = self.conn.lock().map_err(|_| "store poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT d.id, d.path, d.page_count, d.last_page, d.updated_at,
                        (SELECT COUNT(*) FROM bookmarks b WHERE b.doc_id = d.id),
                        (SELECT b.color FROM bookmarks b WHERE b.doc_id = d.id
                         ORDER BY b.created_at DESC, b.rowid DESC LIMIT 1)
                 FROM documents d
                 ORDER BY d.updated_at DESC, d.rowid DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok(RecentDoc {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    page_count: row.get(2)?,
                    last_page: row.get(3)?,
                    updated_at: row.get(4)?,
                    bookmark_count: row.get(5)?,
                    bookmark_color: row.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("list recent documents: {e}"))
    }
}

/// blake3 over file size + first and last 1 MB (docs/research.md §4): fast
/// on huge files and stable across renames/moves.
pub fn content_hash(path: &Path) -> Result<String, String> {
    const WINDOW: usize = 1024 * 1024;
    let mut file = File::open(path).map_err(|e| {
        eprintln!("cannot open {}: {e}", path.display());
        format!("cannot open {}: {e}", crate::auth::file_label(path))
    })?;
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
