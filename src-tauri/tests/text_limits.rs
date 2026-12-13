//! Bounds on text extraction: a malicious PDF must not make the engine build
//! an unbounded char list. Each collected char costs PDFium FFI calls made
//! while PDFIUM_LOCK is held (blocking all rendering), so a page claiming
//! millions of chars would spike memory and stall the app.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::{EngineState, TextPageInfo};

/// Mirrors the private MAX_TEXT_CHARS_PER_PAGE in engine/text.rs; integration
/// tests are a separate crate, so the constant is not importable.
const CAP: usize = 100_000;

/// Per-test temp directory (isolated DB and PDFs so tests can run in
/// parallel).
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hearthside-text-limits-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn engine_in(dir: &Path) -> EngineState {
    EngineState::with_store(Store::open_at(dir.join("library.db")).expect("temp store"))
}

/// Drops the engine before removing its directory: on Windows the open
/// SQLite connection (and PDFium's file handle) would otherwise keep the
/// temp files from being deleted.
fn cleanup(state: EngineState, dir: &Path) {
    drop(state);
    std::fs::remove_dir_all(dir).expect("remove temp dir");
}

/// Serialises `objects` (1-indexed) plus a correct xref table into a minimal
/// valid PDF, adapted from tests/perf.rs.
fn write_pdf(path: &Path, objects: &[String]) {
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![0usize; objects.len()];
    for n in 1..objects.len() {
        offsets[n] = pdf.len();
        pdf.push_str(&format!("{n} 0 obj\n{}\nendobj\n", objects[n]));
    }
    let xref_start = pdf.len();
    pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len()));
    for n in 1..objects.len() {
        pdf.push_str(&format!("{:010} 00000 n \n", offsets[n]));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
        objects.len()
    ));
    std::fs::write(path, pdf).expect("write generated pdf");
}

/// Writes a minimal one-page PDF whose single content stream is `stream`
/// (which must be safe for a PDF stream body).
fn generate_pdf(path: &Path, stream: &str, page_height: f32) {
    let objects = vec![
        String::new(), // object 0 is never addressed
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 {page_height}] \
             /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .into(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
    ];
    write_pdf(path, &objects);
}

/// A page with `chars` 'a' glyphs laid out as on-page lines (100 per line).
/// All glyphs stay inside the MediaBox: PDFium did not count a long run
/// extending past the page edge in this test, which would understate the
/// char total.
fn generate_flood_pdf(path: &Path, chars: usize) {
    const PER_LINE: usize = 100;
    let lines = chars / PER_LINE;
    // 4 pt text with 5 pt leading: 1500 lines fit inside the 8000 pt page.
    let mut stream = String::from("BT /F1 4 Tf 72 7950 Td 5 TL\n");
    for _ in 0..lines {
        stream.push('(');
        stream.push_str(&"a".repeat(PER_LINE));
        stream.push_str(") Tj T*\n");
    }
    stream.push_str("ET");
    generate_pdf(path, &stream, 8000.0);
}

/// Length of the text actually handed to the frontend.
fn collected_text_len(page: &TextPageInfo) -> usize {
    page.lines
        .iter()
        .map(|l| l.text.chars().count())
        .sum()
}

#[test]
fn oversized_page_is_truncated_at_the_cap() {
    let dir = temp_dir("cap");
    let pdf = dir.join("flood.pdf");
    // 1.5x the cap: the true count must still be reported while the
    // collected list stops at CAP.
    generate_flood_pdf(&pdf, CAP + CAP / 2);

    let state = engine_in(&dir);
    state
        .open(Some(pdf.to_string_lossy().into_owned()), None)
        .expect("open flood pdf");

    let t0 = Instant::now();
    let page = state.get_text_page(0).expect("text page");
    let elapsed = t0.elapsed();

    assert!(page.truncated, "a page over the cap must report truncation");
    let collected = collected_text_len(&page);
    assert!(
        collected <= CAP,
        "collected {collected} chars exceeds the {CAP}-char cap"
    );
    assert!(
        page.char_count as usize > CAP,
        "true char count was lost: {} (cap {CAP})",
        page.char_count
    );
    // With the cap this is ~100k FFI calls; even in a debug build that is
    // well under a second. Without it the test would collect 150k chars.
    assert!(
        elapsed < Duration::from_secs(5),
        "bounded extraction took {elapsed:?}"
    );

    cleanup(state, &dir);
}

#[test]
fn normal_page_is_not_truncated() {
    let dir = temp_dir("normal");
    let pdf = dir.join("normal.pdf");
    generate_pdf(
        &pdf,
        "BT /F1 12 Tf 72 700 Td (Hello, bounded world) Tj ET",
        792.0,
    );

    let state = engine_in(&dir);
    state
        .open(Some(pdf.to_string_lossy().into_owned()), None)
        .expect("open normal pdf");

    let page = state.get_text_page(0).expect("text page");
    assert!(!page.truncated, "a short page must not be truncated");
    let collected = collected_text_len(&page);
    assert!(collected > 0, "expected extracted text");
    let all: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(all.contains("Hello"), "unexpected text: {all:?}");

    cleanup(state, &dir);
}
