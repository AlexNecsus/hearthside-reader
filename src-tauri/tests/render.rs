use std::path::PathBuf;

use hearthside_lib::engine::EngineState;

/// Headless gate for the M0 render pipeline: load PDFium, open the dev book,
/// render page 1, and confirm we get a real PNG back. The bytes are also
/// written to target/render-test-page1.png for eyeballing.
#[test]
fn renders_first_page_to_png() {
    let state = EngineState::default();
    let info = state.open(None).expect("open dev book");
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
    std::fs::write(&out, &png).expect("write probe PNG");
    eprintln!("wrote probe render to {}", out.display());
}

#[test]
fn page_out_of_range_is_an_error_not_a_crash() {
    let state = EngineState::default();
    state.open(None).expect("open dev book");
    assert!(state.render_page_png(99, 1.0).is_err());
}
