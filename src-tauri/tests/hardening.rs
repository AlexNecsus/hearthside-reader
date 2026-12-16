//! Regression tests for the security-hardening pass: render pixel budget
//! (Task 1), document lifetime vs. PDFIUM_LOCK (Task 2), and the rusqlite
//! bump (Task 3, exercised implicitly by every store call).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::{unlocked_document_drops, EngineState};

/// Per-test temp directory (isolated DB and PDFs so tests can run in
/// parallel).
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hearthside-hardening-{tag}-{}",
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

/// Writes a minimal valid PDF (correct xref table) with one page per
/// `(width, height)` MediaBox pair, adapted from tests/perf.rs.
fn generate_pdf(path: &Path, page_sizes: &[(f32, f32)]) {
    let page_count = page_sizes.len();
    let font_obj = 3 + page_count;
    let first_content = font_obj + 1;
    let mut objects = vec![String::new(); first_content + page_count];
    objects[1] = "<< /Type /Catalog /Pages 2 0 R >>".into();
    let kids = (0..page_count)
        .map(|i| format!("{} 0 R", 3 + i))
        .collect::<Vec<_>>()
        .join(" ");
    objects[2] = format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>");
    for (i, (width, height)) in page_sizes.iter().enumerate() {
        objects[3 + i] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] \
             /Resources << /Font << /F1 {font_obj} 0 R >> >> /Contents {} 0 R >>",
            first_content + i
        );
    }
    objects[font_obj] =
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into();
    for i in 0..page_count {
        let stream = format!(
            "BT /F1 24 Tf 72 700 Td (Hardening test page {} of {page_count}) Tj ET",
            i + 1
        );
        objects[first_content + i] =
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len());
    }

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

fn open_pdf(state: &EngineState, path: &Path) {
    state
        .open(Some(path.to_string_lossy().into_owned()), None)
        .expect("open generated pdf");
}

fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("decode PNG");
    (image.width(), image.height())
}

fn assert_within_budget(width: u32, height: u32) {
    assert!(width <= 16_384, "width {width} exceeds max side");
    assert!(height <= 16_384, "height {height} exceeds max side");
    assert!(
        u64::from(width) * u64::from(height) <= 50_000_000,
        "{width}x{height} exceeds the pixel budget"
    );
}

#[test]
fn huge_page_render_is_downscaled_into_budget() {
    let dir = temp_dir("huge-page");
    let pdf = dir.join("huge.pdf");
    // 14400 pt is the PDF spec's maximum page side; at scale 4 this would
    // be 57600x57600 (~13 GB RGBA) without the budget.
    generate_pdf(&pdf, &[(14_400.0, 14_400.0)]);
    let state = engine_in(&dir);
    open_pdf(&state, &pdf);

    let png = state.render_page_png(0, 4.0).expect("huge page still renders");
    let (width, height) = png_size(&png);
    assert_within_budget(width, height);
    // Square page must stay square after proportional downscaling.
    assert!(
        width.abs_diff(height) <= 1,
        "aspect ratio not preserved: {width}x{height}"
    );
    cleanup(state, &dir);
}

#[test]
fn prefetch_of_oversized_neighbour_stays_within_budget() {
    let dir = temp_dir("prefetch-huge");
    let pdf = dir.join("neighbour.pdf");
    // Page 2 is wider than the side budget at the prefetch scale.
    generate_pdf(&pdf, &[(612.0, 792.0), (17_000.0, 100.0)]);
    let state = engine_in(&dir);
    open_pdf(&state, &pdf);

    // Rendering page 0 prefetches page 1 on a background thread.
    state.render_page_png(0, 1.0).expect("render page 0");
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.cached_page_count() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        state.cached_page_count() >= 2,
        "prefetch of the oversized neighbour did not finish"
    );

    // Must not panic/abort and must honour the budget (likely a cache hit
    // from prefetch, which is exactly the path that used to OOM).
    let png = state.render_page_png(1, 1.0).expect("render oversized page");
    let (width, height) = png_size(&png);
    assert_within_budget(width, height);
    // 17000:100 aspect ratio, scaled by the side limit.
    assert!(
        (width as f64 - 16_384.0).abs() <= 1.0,
        "side budget not applied: width {width}"
    );
    cleanup(state, &dir);
}

#[test]
fn non_finite_scale_is_rejected_without_panic() {
    let dir = temp_dir("bad-scale");
    let pdf = dir.join("normal.pdf");
    generate_pdf(&pdf, &[(612.0, 792.0)]);
    let state = engine_in(&dir);
    open_pdf(&state, &pdf);

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(
            state.render_page_png(0, bad).is_err(),
            "scale {bad} must be rejected"
        );
    }

    // The engine is not poisoned by the rejected calls.
    let png = state.render_page_png(0, 1.0).expect("render after bad scales");
    assert!(!png.is_empty());
    cleanup(state, &dir);
}

#[test]
fn wide_page_is_limited_by_side_budget() {
    let dir = temp_dir("wide-page");
    let pdf = dir.join("wide.pdf");
    generate_pdf(&pdf, &[(14_400.0, 72.0)]);
    let state = engine_in(&dir);
    open_pdf(&state, &pdf);

    let png = state.render_page_png(0, 4.0).expect("wide page renders");
    let (width, height) = png_size(&png);
    assert_within_budget(width, height);
    // 200:1 stays 200:1 within rounding (floor keeps the height honest).
    let expected_height = f64::from(width) / 200.0;
    assert!(
        (f64::from(height) - expected_height).abs() <= 1.5,
        "aspect ratio drifted: {width}x{height}, expected height {expected_height:.2}"
    );
    cleanup(state, &dir);
}

#[test]
fn store_failure_during_open_keeps_old_document_and_drops_new_one_under_lock() {
    // Tests share one process, so compare against a snapshot instead of
    // assuming the global starts at 0.
    let drops_before = unlocked_document_drops();
    let dir = temp_dir("store-busy");
    let db = dir.join("library.db");
    let state = EngineState::with_store(Store::open_at(db.clone()).expect("temp store"));

    let doc_a = dir.join("a.pdf");
    generate_pdf(&doc_a, &[(612.0, 792.0)]); // 1 page
    let doc_b = dir.join("b.pdf");
    generate_pdf(&doc_b, &[(612.0, 792.0), (612.0, 792.0)]); // 2 pages

    open_pdf(&state, &doc_a);

    // Another app window (same WAL database) holds a write transaction.
    let blocker = rusqlite::Connection::open(&db).expect("second connection");
    blocker
        .execute_batch("BEGIN EXCLUSIVE")
        .expect("hold write lock");

    let err = state.open(Some(doc_b.to_string_lossy().into_owned()), None);
    assert!(
        err.is_err(),
        "open must fail while the store is locked: {err:?}"
    );
    // The rejected document must have been closed while holding
    // PDFIUM_LOCK; without the explicit locked drop the counter ticks.
    assert_eq!(
        unlocked_document_drops(),
        drops_before,
        "the rejected document was dropped without PDFIUM_LOCK"
    );

    blocker.execute_batch("COMMIT").expect("release lock");
    drop(blocker);

    // The failed open must not have replaced doc A (B has 2 pages, A has 1);
    // doc A still renders, and the new document was closed under the lock.
    assert!(
        state.render_page_png(1, 1.0).is_err(),
        "failed open must leave document A current"
    );
    let png = state.render_page_png(0, 1.0).expect("document A still renders");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    let info = state
        .open(Some(doc_b.to_string_lossy().into_owned()), None)
        .expect("open succeeds once the lock is released");
    assert_eq!(info.page_count, 2);
    cleanup(state, &dir);
}

#[test]
fn dropping_engine_during_prefetch_closes_document_under_lock() {
    // Tests share one process, so compare against a snapshot.
    let drops_before = unlocked_document_drops();
    let dir = temp_dir("prefetch-drop");
    let pdf = dir.join("many.pdf");
    generate_pdf(&pdf, &[(612.0, 792.0); 8]);

    let state = engine_in(&dir);
    open_pdf(&state, &pdf);
    // Rendering spawns prefetch threads that clone the doc Arc; dropping the
    // engine right away races them for the last handle to the document.
    state.render_page_png(0, 1.0).expect("render page 0");
    drop(state);

    // Give any prefetch thread time to exit before reading the global.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        unlocked_document_drops(),
        drops_before,
        "engine drop during prefetch closed the document without PDFIUM_LOCK"
    );

    std::fs::remove_dir_all(&dir).expect("remove temp dir");
}

#[test]
fn degenerate_page_is_rejected_without_panic() {
    let dir = temp_dir("tiny-page");
    let pdf = dir.join("tiny.pdf");
    // Page 1 is 0.5 pt wide (below MIN_PAGE_SIDE_PT); page 2 is normal.
    generate_pdf(&pdf, &[(0.5, 792.0), (612.0, 792.0)]);
    let state = engine_in(&dir);
    open_pdf(&state, &pdf);

    assert!(
        state.render_page_png(0, 1.0).is_err(),
        "sub-point page must be rejected, not rendered"
    );
    let png = state.render_page_png(1, 1.0).expect("normal page still renders");
    assert_eq!(png_size(&png), (612, 792));
    cleanup(state, &dir);
}
