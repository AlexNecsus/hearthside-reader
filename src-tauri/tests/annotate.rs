mod common;

use common::temp_engine;

#[test]
fn bookmark_toggle_list_and_caption() {
    let state = temp_engine("bm");
    state.open(None, None).expect("open dev book");

    assert!(state.list_bookmarks().unwrap().is_empty());
    assert!(state.toggle_bookmark(0, None).unwrap(), "first toggle adds");
    let bms = state.list_bookmarks().unwrap();
    assert_eq!(bms.len(), 1);
    assert_eq!(bms[0].page, 0);
    assert_eq!(bms[0].color, "lavender");
    assert!(
        bms[0].caption.contains("Hearthside Reader"),
        "caption auto-extracted from page text: {:?}",
        bms[0].caption
    );

    assert!(!state.toggle_bookmark(0, None).unwrap(), "second toggle removes");
    assert!(state.list_bookmarks().unwrap().is_empty());
}

#[test]
fn bookmark_color_and_label_edit() {
    let state = temp_engine("bm-edit");
    state.open(None, None).expect("open dev book");
    state.toggle_bookmark(1, None).unwrap();

    state.set_bookmark_color(1, "sage".into()).unwrap();
    state.set_bookmark_label(1, Some("read again".into())).unwrap();
    let bms = state.list_bookmarks().unwrap();
    assert_eq!(bms[0].color, "sage");
    assert_eq!(bms[0].label.as_deref(), Some("read again"));

    state.set_bookmark_label(1, None).unwrap();
    assert_eq!(state.list_bookmarks().unwrap()[0].label, None);
}

#[test]
fn highlights_add_list_remove_and_persist() {
    let state = temp_engine("hl");
    state.open(None, None).expect("open dev book");

    let quads = vec![[72.0f32, 660.0, 200.0, 14.0], [72.0, 646.0, 180.0, 14.0]];
    let id = state
        .add_highlight(0, "rose".into(), quads.clone(), "some text".into())
        .expect("add highlight");

    let list = state.list_highlights().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, id);
    assert_eq!(list[0].quads, quads);
    assert_eq!(list[0].color, "rose");

    // Persists across close/reopen (same content hash → same doc row).
    state.close();
    state.open(None, None).expect("reopen");
    assert_eq!(state.list_highlights().unwrap().len(), 1);

    state.remove_highlight(id).unwrap();
    assert!(state.list_highlights().unwrap().is_empty());
}

#[test]
fn annotations_are_scoped_per_document() {
    let state = temp_engine("scoped");
    state.open(None, None).expect("open dev book");
    state.toggle_bookmark(0, None).unwrap();

    let corpus = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/test-corpus.pdf")
        .to_string_lossy()
        .into_owned();
    state.open(Some(corpus), None).expect("open corpus");
    assert!(state.list_bookmarks().unwrap().is_empty(), "other doc must not see dev book's bookmarks");
    assert!(state.list_highlights().unwrap().is_empty());
}

#[test]
fn bookmark_operations_without_document_do_not_panic() {
    let state = temp_engine("nodoc");
    assert!(state.toggle_bookmark(0, None).is_err());
    assert!(state.list_bookmarks().is_err());
}

#[test]
fn recent_documents_newest_first() {
    let state = temp_engine("recents");
    state.open(None, None).expect("open dev book");
    state.toggle_bookmark(1, None).expect("bookmark dev book");
    let corpus = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/test-corpus.pdf")
        .to_string_lossy()
        .into_owned();
    state.open(Some(corpus), None).expect("open corpus");

    let recents = state.list_recent_documents().expect("list recents");
    assert_eq!(recents.len(), 2);
    assert!(
        recents[0].file_name == "test-corpus.pdf",
        "most recently opened first: {:?}",
        recents[0].file_name
    );
    assert!(recents[1].file_name.starts_with("dev-book"));
    assert!(recents.iter().all(|d| d.exists));
    assert!(recents[0].page_count == 4 && recents[1].page_count == 3);
    assert_eq!(recents[0].bookmark_count, 0);
    assert_eq!(recents[1].bookmark_count, 1, "bookmark counted on the shelf");
}

#[test]
fn remove_and_restore_document_round_trips() {
    let state = temp_engine("remove-restore");
    state.open(None, None).expect("open dev book");
    state.toggle_bookmark(1, None).expect("bookmark");
    let quads = vec![[72.0f32, 660.0, 200.0, 14.0]];
    state
        .add_highlight(0, "teal".into(), quads.clone(), "kept text".into())
        .expect("highlight");

    let id = state.list_recent_documents().unwrap()[0].id.clone();
    state.remove_document(&id).expect("remove");
    assert!(state.list_bookmarks().unwrap().is_empty(), "bookmarks go with the book");
    assert!(state.list_highlights().unwrap().is_empty(), "highlights go with the book");
    assert!(
        state.list_recent_documents().unwrap().is_empty(),
        "shelf is empty after removal"
    );

    state.restore_document(&id).expect("restore");
    let recents = state.list_recent_documents().unwrap();
    assert_eq!(recents.len(), 1, "book back on the shelf");
    assert_eq!(recents[0].bookmark_count, 1, "bookmark count back");

    state.close();
    state.open(None, None).expect("reopen");
    assert_eq!(state.list_bookmarks().unwrap().len(), 1);
    let hls = state.list_highlights().unwrap();
    assert_eq!(hls.len(), 1);
    assert_eq!(hls[0].quads, quads);
    assert_eq!(hls[0].text, "kept text");
}

#[test]
fn restore_accepts_only_ids_this_process_removed() {
    let state = temp_engine("restore-guard");
    state.open(None, None).expect("open dev book");
    let id = state.list_recent_documents().unwrap()[0].id.clone();

    assert!(state.restore_document(&id).is_err(), "never removed");
    assert!(state.restore_document("unknown").is_err(), "unknown id");

    state.remove_document(&id).expect("remove");
    assert!(state.remove_document(&id).is_err(), "already removed");
    state.restore_document(&id).expect("a failed second removal keeps the undo");
    assert!(state.restore_document(&id).is_err(), "undo works once");
    assert_eq!(state.list_recent_documents().unwrap().len(), 1);
}
