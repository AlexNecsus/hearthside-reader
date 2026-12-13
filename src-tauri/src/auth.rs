//! Document tokens: the only handle the webview ever gets on a file.
//!
//! Round 1 let the webview send a path and checked it against paths the user
//! had chosen, using canonicalized, case-folded strings. That cannot be made
//! sound: Unicode lowercasing is not Windows file identity (`İ.pdf` and
//! `i̇.pdf` collide), canonicalizing an unknown path before the check is a
//! filesystem/network oracle for page script, and a relative command-line
//! path stayed relative and was later resolved against a different cwd.
//!
//! So paths no longer cross the IPC boundary at all. When the *user* chooses
//! a file (native picker, OS drop, command line), this module mints an
//! opaque 128-bit random token and keeps the absolute path in process
//! memory. The webview only ever holds `{ token, fileName }`; `open_token`
//! is a hash lookup, and an unknown token is refused before any filesystem
//! access, so a forged token can neither open nor probe anything. Password
//! retries reuse the same token — the frontend never resends a path.
//!
//! The path is fixed when the token is minted: a relative command-line
//! argument is made absolute against the startup cwd immediately, so a later
//! cwd change cannot retarget it. Shelf books use their library id instead
//! (see `EngineState::recent_path`).
//!
//! Residual risk (out of scope): a *different local process* can replace the
//! file — or a junction on its path — between the user's choice and
//! PDFium's read. Exploiting that already needs local code execution.
//!
//! Boundaries that remain, stated plainly:
//!
//! - Library ids are path-based, like any recent-files list. If the file at
//!   that path is replaced (a re-download or sync), reopening the shelf entry
//!   opens the new content — that is what "open this book again" means, not a
//!   path escape.
//! - Tauri itself forwards the paths of files dragged onto the window to the
//!   page (`tauri://drag-enter`, `tauri://drag-drop`). Page script can learn
//!   those paths — it is the user's own drag — but no command accepts a path,
//!   so it cannot open anything with them.
//! - `core:default` still lets the page resolve standard directories (home,
//!   app data) through the path plugin. That is directory naming, not a
//!   file-existence oracle, and it grants no file access.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

/// Returned for every unknown token. One generic message: the webview cannot
/// tell a forged token from one it forgot, and the text names no path.
pub const UNKNOWN_TOKEN: &str = "document not opened: unknown document";

/// What the webview receives for a file the user chose. The token is the
/// only handle it can give back; `fileName` is display-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChosenDocument {
    pub token: String,
    pub file_name: String,
}

/// Token → absolute path, for one process. Entries are never removed: a
/// password retry and reopening the last document reuse their token.
pub struct TokenRegistry {
    tokens: Mutex<HashMap<String, PathBuf>>,
    /// First document from the command line, taken by the frontend at boot.
    startup: Mutex<Option<ChosenDocument>>,
}

impl TokenRegistry {
    pub fn new() -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            startup: Mutex::new(None),
        }
    }

    /// The token for a path the user just chose — minted if this exact path
    /// is new to the process, otherwise the one already naming it. Purely
    /// in-memory: the file need not exist yet and nothing here can probe the
    /// filesystem. Picker and drop paths are absolute; a relative one is
    /// resolved against the current directory now, so a later `chdir` cannot
    /// retarget it.
    pub fn mint(&self, path: &Path) -> Result<ChosenDocument, String> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            let cwd = std::env::current_dir()
                .map_err(|e| format!("cannot resolve {}: {e}", file_label(path)))?;
            absolute_path(path, &cwd)?
        };
        self.insert(absolute)
    }

    /// Mint for the command-line document, resolving a relative argument
    /// against `cwd` (captured at startup, before the webview exists) so
    /// that is the file the token keeps naming. A bad argument — missing
    /// file, a directory — just means the app starts on the shelf.
    pub fn set_startup(&self, path: &Path, cwd: &Path) {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            match absolute_path(path, cwd) {
                Ok(path) => path,
                Err(_) => return,
            }
        };
        if !absolute.is_file() {
            return;
        }
        if let Ok(chosen) = self.insert(absolute) {
            *self.startup.lock().unwrap_or_else(|e| e.into_inner()) = Some(chosen);
        }
    }

    /// Mint or reuse: choosing the same absolute path again returns the token
    /// already naming it (a password retry, picker and drop in any order), so
    /// the map is bounded by the distinct files the user chose this process,
    /// not by how often each one is reopened.
    fn insert(&self, absolute: PathBuf) -> Result<ChosenDocument, String> {
        let file_name = absolute
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, _)) = tokens.iter().find(|(_, known)| **known == absolute) {
            return Ok(ChosenDocument {
                token: token.clone(),
                file_name,
            });
        }
        let token = new_token()?;
        tokens.insert(token.clone(), absolute);
        Ok(ChosenDocument { token, file_name })
    }

    /// Resolve a webview token. This is a map lookup only: an unknown token
    /// costs no filesystem access (no canonicalize, no existence check, no
    /// open), so it cannot be used as a path oracle or to trigger network
    /// I/O by timing.
    pub fn resolve(&self, token: &str) -> Result<PathBuf, String> {
        self.tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token)
            .cloned()
            .ok_or_else(|| UNKNOWN_TOKEN.to_string())
    }

    /// Hand the command-line document to the frontend once. The token stays
    /// valid afterwards — `open_token` is called with it next.
    pub fn take_startup(&self) -> Option<ChosenDocument> {
        self.startup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

/// Absolute form of `path` with `cwd` as the base. Lexical only: no
/// filesystem access and no lossy string round-trip, so what is fixed here is
/// exactly the path opened later. Drive-relative Windows paths (`C:foo`)
/// cannot be made absolute without filesystem access, so they are refused.
pub(crate) fn absolute_path(path: &Path, cwd: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let joined = cwd.join(path);
    if joined.is_absolute() {
        Ok(joined)
    } else {
        Err(format!(
            "cannot resolve {} to an absolute path",
            file_label(path)
        ))
    }
}

/// Display name for an error the webview sees. Errors must name the file,
/// never the directory it lives in: the shelf already shows the name, and
/// the user's folder layout is none of page script's business. Display-only
/// — never persist this string.
pub(crate) fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string())
}

/// 128 random bits as lowercase hex, from the OS CSPRNG: a token must be
/// unguessable, unlike a path or a counter.
fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot generate document token: {e}"))?;
    let mut token = String::with_capacity(32);
    use std::fmt::Write;
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

/// True for paths the drop handler should consider (the picker filters the
/// same way; the extension test is case-insensitive as on Windows).
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    /// Per-test temp dir; the name carries the pid so parallel test binaries
    /// (and repeats) never share it.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hearthside-auth-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn make_file(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"%PDF-1.4\n").expect("write temp file");
        path
    }

    #[test]
    fn minted_token_resolves_to_the_chosen_path() {
        let dir = temp_dir("mint");
        let file = make_file(&dir, "book.pdf");
        let tokens = TokenRegistry::new();
        let chosen = tokens.mint(&file).expect("mint");

        assert_eq!(chosen.token.len(), 32, "128 bits as hex");
        assert!(chosen.token.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(chosen.file_name, "book.pdf");
        assert_eq!(tokens.resolve(&chosen.token).expect("resolve"), file);
    }

    #[test]
    fn distinct_paths_get_distinct_tokens() {
        let dir = temp_dir("unique");
        let tokens = TokenRegistry::new();
        let first = tokens.mint(&dir.join("a.pdf")).expect("first mint");
        let second = tokens.mint(&dir.join("b.pdf")).expect("second mint");
        assert_ne!(first.token, second.token);
        assert_eq!(tokens.resolve(&first.token).unwrap(), dir.join("a.pdf"));
        assert_eq!(tokens.resolve(&second.token).unwrap(), dir.join("b.pdf"));
    }

    #[test]
    fn choosing_the_same_path_again_reuses_its_token() {
        let dir = temp_dir("reuse");
        let file = dir.join("a.pdf");
        let tokens = TokenRegistry::new();
        let first = tokens.mint(&file).expect("first mint");
        let second = tokens.mint(&file).expect("second mint");
        assert_eq!(first.token, second.token, "same path, same handle");
        assert_eq!(first.file_name, second.file_name);
        assert_eq!(
            tokens.tokens.lock().unwrap().len(),
            1,
            "the map grows with distinct files, not with reopens"
        );
    }

    #[test]
    fn unknown_tokens_get_one_generic_error() {
        let tokens = TokenRegistry::new();
        // A forged 128-bit token, an empty string, and a path-shaped string
        // all look the same to the webview.
        for token in [
            "00000000000000000000000000000000",
            "",
            r"C:\Users\someone\secret.pdf",
        ] {
            assert_eq!(tokens.resolve(token), Err(UNKNOWN_TOKEN.to_string()));
        }
        // A token minted by another registry is unknown here too.
        let foreign = TokenRegistry::new()
            .mint(&std::env::temp_dir().join("book.pdf"))
            .expect("foreign mint");
        assert_eq!(tokens.resolve(&foreign.token), Err(UNKNOWN_TOKEN.to_string()));
    }

    #[test]
    fn minting_and_unknown_rejection_never_touch_the_filesystem() {
        // An unroutable UNC path: any real lookup would fail (like the
        // round-1 canonicalize-based authorizer did) or block on the
        // network. Minting must succeed because it is a pure memory
        // operation — the token is a claim about a user choice, not a
        // filesystem check.
        let unresolvable = if cfg!(windows) {
            Path::new(r"\\hearthside-no-such-host\share\book.pdf")
        } else {
            Path::new("/hearthside-no-such-host/share/book.pdf")
        };
        let tokens = TokenRegistry::new();
        let started = Instant::now();
        let chosen = tokens.mint(unresolvable).expect("mint must not probe the path");
        assert_eq!(tokens.resolve(&chosen.token).unwrap(), unresolvable);
        assert_eq!(
            tokens.resolve("ffffffffffffffffffffffffffffffff"),
            Err(UNKNOWN_TOKEN.to_string())
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "token operations must not do filesystem/network I/O"
        );
    }

    #[test]
    fn relative_startup_path_is_fixed_against_the_given_cwd() {
        let dir = temp_dir("startup-relative");
        let books = dir.join("books");
        fs::create_dir_all(&books).expect("books dir");
        let file = make_file(&books, "book.pdf");

        let tokens = TokenRegistry::new();
        // A relative argv, resolved against the startup cwd — not against
        // whatever cwd a later code path happens to have.
        tokens.set_startup(&Path::new("books").join("book.pdf"), &dir);
        let chosen = tokens.take_startup().expect("startup document");
        assert_eq!(chosen.file_name, "book.pdf");
        assert_eq!(tokens.resolve(&chosen.token).expect("resolve"), file);
    }

    #[test]
    fn absolute_startup_path_is_used_verbatim() {
        let dir = temp_dir("startup-absolute");
        let file = make_file(&dir, "book.pdf");
        let tokens = TokenRegistry::new();
        tokens.set_startup(&file, Path::new("/elsewhere"));
        let chosen = tokens.take_startup().expect("startup document");
        assert_eq!(tokens.resolve(&chosen.token).unwrap(), file);
    }

    #[test]
    fn startup_document_is_handed_out_once() {
        let dir = temp_dir("startup-once");
        let file = make_file(&dir, "from-command-line.pdf");
        let tokens = TokenRegistry::new();
        tokens.set_startup(&file, &dir);
        let chosen = tokens.take_startup().expect("first take");
        assert_eq!(tokens.take_startup(), None, "startup document is handed out once");
        // Its token stays valid for the open that follows.
        assert_eq!(tokens.resolve(&chosen.token).unwrap(), file);
    }

    #[test]
    fn startup_with_a_bad_argument_is_ignored() {
        let dir = temp_dir("startup-bad");
        let tokens = TokenRegistry::new();
        tokens.set_startup(&dir, &dir); // a directory
        tokens.set_startup(&dir.join("missing.pdf"), &dir); // missing file
        assert!(tokens.take_startup().is_none());
    }

    #[test]
    fn pdf_extension_filter_is_case_insensitive() {
        assert!(is_pdf(Path::new("Book.PDF")));
        assert!(is_pdf(Path::new(r"C:\docs\book.pdf")));
        assert!(!is_pdf(Path::new("book.txt")));
        assert!(!is_pdf(Path::new("book")));
    }
}
