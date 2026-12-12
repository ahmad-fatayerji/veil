use std::sync::Arc;

use gpui::{hsla, ClipboardItem, Entity, Focusable, TestAppContext, VisualTestContext};
use veil_doc::{load_markdown, Block, BlockKind, VeilDoc};
use veil_editor::{Editor, EditorStyle, Selection};

fn open(cx: &mut TestAppContext, doc: Arc<VeilDoc>) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(veil_editor::init);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc, style, window, cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.run_until_parked();
    (editor, cx)
}

fn doc(text: &str) -> Arc<VeilDoc> {
    let doc = VeilDoc::new();
    load_markdown(&doc, text, "test.md");
    Arc::new(doc)
}

fn select(editor: &Entity<Editor>, cx: &mut VisualTestContext, anchor: usize, head: usize) {
    editor.update(cx, |e, cx| e.select(Selection { anchor, head }, cx));
}

fn texts(doc: &VeilDoc) -> Vec<String> {
    doc.snapshot()
        .iter()
        .map(|b| b.spans.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

fn kinds(doc: &VeilDoc) -> Vec<BlockKind> {
    doc.snapshot().into_iter().map(|b| b.attrs.kind).collect()
}

/// Blocks without offsets, for comparing content.
fn content(doc: &VeilDoc) -> Vec<Block> {
    doc.snapshot()
        .into_iter()
        .map(|b| Block {
            start: 0,
            end: 0,
            ..b
        })
        .collect()
}

fn set_clipboard(cx: &mut VisualTestContext, text: &str) {
    let item = ClipboardItem::new_string(text.to_owned());
    cx.update(|_, cx| cx.write_to_clipboard(item));
}

#[gpui::test]
fn copy_paste_round_trips_formatting(cx: &mut TestAppContext) {
    let source = "# Title\n\n- **bold** and *it*\n  - [x] done ~~gone~~\n\n> quoted `code`\n\n```rust\nlet x = 1;\n```\n";
    let d = doc(source);
    let original = content(&d);
    let (editor, cx) = open(cx, d.clone());
    cx.simulate_keystrokes("ctrl-a ctrl-x");
    assert_eq!(texts(&d), [""], "cut removed everything");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
    let text = copied.text().unwrap();
    assert!(
        text.contains("**bold**") && text.contains("- [x] done"),
        "{text}"
    );
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(content(&d), original);
    let _ = editor;
}

#[gpui::test]
fn copy_of_part_of_a_block(cx: &mut TestAppContext) {
    let d = doc("hello **world**\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 3, 8);
    cx.simulate_keystrokes("ctrl-c");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
    assert_eq!(copied.text().unwrap().trim_end(), "lo **wo**");
    select(&editor, cx, 11, 11);
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(texts(&d), ["hello worldlo wo"]);
    assert!(d.marks_at(16).bold && !d.marks_at(13).bold);
}

#[gpui::test]
fn paste_multiline_into_list_item(cx: &mut TestAppContext) {
    let d = doc("- ab\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 1, 1);
    set_clipboard(cx, "x\ny\r\nz");
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(texts(&d), ["ax", "y", "zb"]);
    assert_eq!(
        kinds(&d),
        [
            BlockKind::Bullet,
            BlockKind::Paragraph,
            BlockKind::Paragraph
        ]
    );
    assert!(!d.text().contains('\r'));
    assert_eq!(
        editor.read_with(cx, |e, _| e.selection()),
        Selection { anchor: 6, head: 6 }
    );
}

#[gpui::test]
fn paste_markdown_creates_blocks(cx: &mut TestAppContext) {
    let d = doc("start\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 5, 5);
    set_clipboard(cx, "more\n\n## Heading\n- item\n- [ ] task");
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(texts(&d), ["startmore", "Heading", "item", "task"]);
    assert_eq!(
        kinds(&d),
        [
            BlockKind::Paragraph,
            BlockKind::Heading(2),
            BlockKind::Bullet,
            BlockKind::Task { checked: false }
        ]
    );
}

#[gpui::test]
fn pasted_leading_h1_stays_a_heading(cx: &mut TestAppContext) {
    let d = doc("");
    let (_editor, cx) = open(cx, d.clone());
    set_clipboard(cx, "# Big\nbody");
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(texts(&d), ["Big", "body"]);
    assert_eq!(kinds(&d), [BlockKind::Heading(1), BlockKind::Paragraph]);
}

#[gpui::test]
fn paste_in_code_block_is_literal(cx: &mut TestAppContext) {
    let d = doc("```\nfn x() {}\n```\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 9, 9);
    set_clipboard(cx, "\n- **not markdown**\n# no");
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(texts(&d), ["fn x() {}", "- **not markdown**", "# no"]);
    assert!(kinds(&d)
        .iter()
        .all(|k| matches!(k, BlockKind::CodeBlock { .. })));
}
