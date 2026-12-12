//! Search highlights, reveal and the scroll snapshot.

#![allow(clippy::single_range_in_vec_init)]

use std::sync::Arc;

use gpui::{hsla, px, TestAppContext};
use veil_doc::{load_markdown, VeilDoc};
use veil_editor::{Editor, EditorMode, EditorStyle, Selection};

fn style() -> EditorStyle {
    EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0))
}

fn doc(markdown: &str) -> Arc<VeilDoc> {
    let doc = VeilDoc::new();
    load_markdown(&doc, markdown, "t.md");
    Arc::new(doc)
}

fn range_of(doc: &VeilDoc, word: &str) -> std::ops::Range<usize> {
    let at = doc.text().find(word).expect("word in text");
    at..at + word.len()
}

#[gpui::test]
fn text_offsets_align_with_blocks_for_tasks_rules_and_breaks(_cx: &mut TestAppContext) {
    let doc = doc("- [ ] buy milk\n\n---\n\nline one  \nline two\n");
    for word in ["milk", "one", "two"] {
        let range = range_of(&doc, word);
        let (_, block) = doc.block_at(range.start);
        let text: String = block.spans.iter().map(|s| s.text.as_str()).collect();
        let rel = range.start - block.start;
        assert_eq!(&text[rel..rel + word.len()], word, "{word} misaligned");
    }
}

#[gpui::test]
fn highlights_are_stored_and_cleared(cx: &mut TestAppContext) {
    let doc = doc("hello world\n");
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(doc.clone(), style(), w, cx));
    editor.update(cx, |e, cx| {
        e.set_search_highlights(vec![0..5, 6..11], Some(1), cx)
    });
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.search_highlights(), (&[0..5, 6..11][..], Some(1)));
    });
    // An out-of-range current index is dropped.
    editor.update(cx, |e, cx| e.set_search_highlights(vec![0..5], Some(3), cx));
    editor.read_with(cx, |e, _| assert_eq!(e.search_highlights().1, None));
    editor.update(cx, |e, cx| e.set_search_highlights(Vec::new(), None, cx));
    editor.read_with(cx, |e, _| assert!(e.search_highlights().0.is_empty()));
}

#[gpui::test]
fn reveal_scrolls_a_far_line_into_view(cx: &mut TestAppContext) {
    let markdown: String = (0..400).map(|i| format!("line {i}\n\n")).collect();
    let doc = doc(&markdown);
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(doc.clone(), style(), w, cx));
    cx.run_until_parked();
    let target = range_of(&doc, "line 300");
    editor.update(cx, |e, cx| e.reveal(target, cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert!(e.scroll_top() > px(0.));
        assert_eq!(
            e.selection(),
            Selection::caret(0),
            "reveal never moves the caret"
        );
    });
}

#[gpui::test]
fn reveal_leaves_a_visible_line_alone(cx: &mut TestAppContext) {
    let doc = doc("first\n\nsecond\n");
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(doc.clone(), style(), w, cx));
    cx.run_until_parked();
    let target = range_of(&doc, "second");
    editor.update(cx, |e, cx| e.reveal(target, cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.scroll_top(), px(0.)));
}

#[gpui::test]
fn scroll_snapshot_round_trips(cx: &mut TestAppContext) {
    let markdown: String = (0..400).map(|i| format!("line {i}\n\n")).collect();
    let doc = doc(&markdown);
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(doc.clone(), style(), w, cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| e.set_scroll_top(px(500.), cx));
    cx.run_until_parked();
    let saved = editor.read_with(cx, |e, _| e.scroll_top());
    assert!((f32::from(saved) - 500.).abs() < 1.);
    editor.update(cx, |e, cx| e.set_scroll_top(px(0.), cx));
    editor.update(cx, |e, cx| e.set_scroll_top(saved, cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.scroll_top(), saved));
}

#[gpui::test]
fn markdown_mode_highlights_source_text(cx: &mut TestAppContext) {
    let doc = doc("# Plan\n\nbody\n");
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(doc.clone(), style(), w, cx));
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Markdown, cx));
    let source = editor.read_with(cx, |e, _| e.view_doc().text());
    assert!(source.starts_with("# Plan"), "the shown text is the source");
    editor.update(cx, |e, cx| e.set_search_highlights(vec![0..6], Some(0), cx));
    cx.run_until_parked();
    // Leaving Markdown mode drops highlights made for the source text.
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Rich, cx));
    editor.read_with(cx, |e, _| {
        assert!(Arc::ptr_eq(e.view_doc(), &doc));
        assert!(e.search_highlights().0.is_empty());
    });
}
