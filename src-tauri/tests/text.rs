use std::path::PathBuf;

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::EngineState;

fn temp_engine(tag: &str) -> EngineState {
    let path = std::env::temp_dir().join(format!("hearthside-test-{tag}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    EngineState::with_store(Store::open_at(path).expect("temp store"))
}

fn corpus_path() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/test-corpus.pdf")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn two_column_page_groups_columns_into_separate_lines() {
    let state = temp_engine("text-col");
    state.open(Some(corpus_path()), None).expect("open corpus");

    let page = state.get_text_page(0).expect("text page 0");
    assert!(page.char_count > 0);

    let left: Vec<_> = page.lines.iter().filter(|l| l.x < 100.0).collect();
    let right: Vec<_> = page.lines.iter().filter(|l| l.x > 300.0).collect();
    assert_eq!(left.len(), 8, "left column lines: {left:?}");
    assert_eq!(right.len(), 8, "right column lines: {right:?}");
    assert!(left.iter().all(|l| l.text.starts_with('L')));
    assert!(right.iter().all(|l| l.text.starts_with('R')));
    // The acid test for column splitting: no line may span the gutter.
    assert!(page
        .lines
        .iter()
        .all(|l| !(l.text.contains("bravo") && l.text.contains("delta"))));
}

#[test]
fn rotated_page_reports_rotation_and_unrotated_lines() {
    let state = temp_engine("text-rot");
    state.open(Some(corpus_path()), None).expect("open corpus");

    let page = state.get_text_page(1).expect("text page 1");
    assert!(!page.lines.is_empty(), "rotated page must have text lines");

    // Page dims are displayed (post-rotation); lines live in unrotated space.
    assert_eq!(page.rotation_deg, 90);
    assert!((page.page_width - 792.0).abs() < 1.0, "w={}", page.page_width);
    assert!((page.page_height - 612.0).abs() < 1.0, "h={}", page.page_height);

    let all: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    // Line grouping must not fragment rotated-page text.
    assert!(
        all.contains("Rotated page first line"),
        "fragmented or missing: {all:?}"
    );
    for l in &page.lines {
        assert!(
            l.x >= -1.0 && l.x + l.width <= 613.0,
            "line x {:.1}..{:.1} outside unrotated width 612",
            l.x,
            l.x + l.width
        );
        assert!(
            l.y >= -1.0 && l.y + l.height <= 793.0,
            "line y {:.1}..{:.1} outside unrotated height 792",
            l.y,
            l.y + l.height
        );
    }
}

#[test]
fn cjk_page_extracts_cjk_chars() {
    let state = temp_engine("text-cjk");
    state.open(Some(corpus_path()), None).expect("open corpus");

    let page = state.get_text_page(2).expect("text page 2");
    assert!(page.char_count > 0);
    let all: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(all.contains('\u{4f60}'), "expected 你 in extracted text: {all:?}");
}

#[test]
fn scanned_page_reports_zero_chars() {
    let state = temp_engine("text-scan");
    state.open(Some(corpus_path()), None).expect("open corpus");

    let page = state.get_text_page(3).expect("text page 3");
    assert_eq!(page.char_count, 0);
    assert!(page.lines.is_empty());
}

#[test]
fn encrypted_pdf_password_flow() {
    let state = temp_engine("text-lock");
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/locked-book.pdf")
        .to_string_lossy()
        .into_owned();

    let err = state.open(Some(path.clone()), None).unwrap_err();
    assert_eq!(err, "password-required");

    let err = state
        .open(Some(path.clone()), Some("wrong".into()))
        .unwrap_err();
    assert_eq!(err, "password-wrong");

    let info = state
        .open(Some(path), Some("hearthside".into()))
        .expect("correct password unlocks");
    assert_eq!(info.page_count, 1);

    // And the unlocked page renders + extracts like any other.
    let page = state.get_text_page(0).expect("text page of unlocked doc");
    let all: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(all.contains("Unlocked!"), "unexpected text: {all:?}");
}

#[test]
fn dev_book_extracts_expected_text() {
    let state = temp_engine("text-dev");
    state.open(None, None).expect("open dev book");

    let page = state.get_text_page(0).expect("text page 0");
    let all: String = page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(all.contains("Hearthside Reader"), "title missing: {all:?}");
    assert!(all.contains("Page 1 of 3"), "page number missing: {all:?}");
}
