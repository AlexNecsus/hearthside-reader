use std::path::PathBuf;
use std::time::{Duration, Instant};

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::{EngineState, ZoomMode};

/// Each test gets its own temp database so they can run in parallel.
fn temp_engine(tag: &str) -> EngineState {
    let path = std::env::temp_dir().join(format!("hearthside-test-{tag}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    EngineState::with_store(Store::open_at(path).expect("temp store"))
}

/// Headless gate for the render pipeline: load PDFium, open the dev book,
/// render page 1, confirm we get a real PNG. Bytes are also written to
/// target/render-test-page1.png for eyeballing.
#[test]
fn renders_first_page_to_png() {
    let state = temp_engine("render");
    let info = state.open(None, None).expect("open dev book");
    assert_eq!(info.page_count, 3);
    assert!(info.page_width > 600.0 && info.page_height > 700.0);

    let png = state.render_page_png(0, 1.5).expect("render page 0");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    assert!(
        png.len() > 5_000,
        "suspiciously small render: {} bytes",
        png.len()
    );

    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/render-test-page1.png");
    std::fs::write(&out, png.as_slice()).expect("write probe PNG");
    eprintln!("wrote probe render to {}", out.display());
}

#[test]
fn page_out_of_range_is_an_error_not_a_crash() {
    let state = temp_engine("range");
    state.open(None, None).expect("open dev book");
    assert!(state.render_page_png(99, 1.0).is_err());
}

#[test]
fn reading_state_survives_close_and_reopen() {
    let state = temp_engine("state");
    let info = state.open(None, None).expect("open dev book");
    assert!(info.state.is_none(), "fresh document has no saved state");

    state
        .set_reading_state(2, ZoomMode::Custom, 1.5)
        .expect("save reading state");
    state.close();

    let info = state.open(None, None).expect("reopen dev book");
    let restored = info.state.expect("reading state restored");
    assert_eq!(restored.last_page, 2);
    assert_eq!(restored.zoom_mode, ZoomMode::Custom);
    assert!((restored.zoom_scale - 1.5).abs() < 1e-6);
}

#[test]
fn render_miss_prefetches_neighbouring_pages() {
    let state = temp_engine("cache");
    state.open(None, None).expect("open dev book");
    assert_eq!(state.cached_page_count(), 0);

    state.render_page_png(0, 1.0).expect("render page 0");
    assert_eq!(state.cached_page_count(), 1, "requested page cached");

    // Prefetch (±1, ±2) runs on background threads; give it a moment.
    let deadline = Instant::now() + Duration::from_secs(3);
    while state.cached_page_count() < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        state.cached_page_count(),
        3,
        "pages 0..=2 cached after prefetch"
    );
}
