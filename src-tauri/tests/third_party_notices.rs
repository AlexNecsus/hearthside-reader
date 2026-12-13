//! The committed third-party notices must match what the generator produces
//! from the current dependency graph: bumping a dependency (or changing the
//! PDFium/StPageFlip/font inputs) without regenerating the file fails the
//! test suite.
//!
//! The check itself lives in tools/gen-third-party-notices.mjs (Node.js);
//! this test only runs it with `--check`. Node.js is a documented
//! prerequisite of this repository (the Tauri CLI and e2e suite need it), so
//! a missing `node` is a failure, not a skip.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn third_party_notices_are_up_to_date() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().expect("src-tauri has a parent");
    let script = repo_root.join("tools").join("gen-third-party-notices.mjs");
    assert!(
        script.is_file(),
        "third-party notices generator not found at {}",
        script.display()
    );

    let output = Command::new("node")
        .arg(&script)
        .arg("--check")
        .current_dir(repo_root)
        .output()
        .expect("failed to run `node`; the third-party notices check needs Node.js on PATH");

    assert!(
        output.status.success(),
        "third-party notices are out of date — regenerate with:\n    \
         node tools/gen-third-party-notices.mjs\n\n\
         stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
