use std::sync::Arc;

use gpui::{hsla, ClipboardItem, Entity, Focusable, TestAppContext, VisualTestContext};
use veil_doc::{load_markdown, save_markdown, BlockKind, Marks, VeilDoc};
use veil_editor::{Editor, EditorMode, EditorStyle, Selection};

fn open(cx: &mut TestAppContext, doc: Arc<VeilDoc>) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(veil_editor::init);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc, style, window, cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Markdown, cx));
    cx.run_until_parked();
    (editor, cx)
}

fn doc(text: &str) -> Arc<VeilDoc> {
    let doc = VeilDoc::new();
    load_markdown(&doc, text, "test.md");
    Arc::new(doc)
}

fn source(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor
        .read_with(cx, |e, _| e.source_text())
        .expect("in Markdown mode")
}

fn select(editor: &Entity<Editor>, cx: &mut VisualTestContext, anchor: usize, head: usize) {
    editor.update(cx, |e, cx| e.select(Selection { anchor, head }, cx));
}

/// `save_markdown` writes the title (from `test.md`) as a leading H1.
const T: &str = "# test\n\n";

const SAMPLE: &str = "# Title\n\nSome **bold** text.\n\n- item\n  - [x] done\n\n> quote\n\n```rust\nlet x = 1;\n```\n\n---\n\nEnd\n";

#[gpui::test]
fn switching_modes_keeps_content(cx: &mut TestAppContext) {
    let d = doc(SAMPLE);
    let before = d.snapshot();
    let (editor, cx) = open(cx, d.clone());
    assert_eq!(source(&editor, cx), save_markdown(&d));
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Rich, cx));
    assert_eq!(editor.read_with(cx, |e, _| e.source_text()), None);
    assert_eq!(d.snapshot(), before);
}

#[gpui::test]
fn typing_in_source_updates_doc(cx: &mut TestAppContext) {
    let d = doc("hello\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 8, 8);
    cx.simulate_input("## ");
    let want = format!("{T}## hello\n");
    assert_eq!(source(&editor, cx), want, "no rich input rules");
    assert_eq!(d.blocks(0..1)[0].attrs.kind, BlockKind::Heading(2));
    cx.simulate_keystrokes("end enter");
    cx.simulate_input("* item");
    let want = format!("{T}## hello\n* item\n");
    assert_eq!(source(&editor, cx), want, "keeps the user's spelling");
    assert_eq!(d.blocks(1..2)[0].attrs.kind, BlockKind::Bullet);
}

#[gpui::test]
fn source_shortcuts_edit_markdown(cx: &mut TestAppContext) {
    let d = doc("a word\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 10, 14);
    cx.simulate_keystrokes("ctrl-b");
    assert_eq!(source(&editor, cx), format!("{T}a **word**\n"));
    let selection = editor.read_with(cx, |e, _| e.selection());
    assert_eq!(
        selection,
        Selection {
            anchor: 12,
            head: 16
        }
    );
    assert!(d.marks_at(5).bold);
    cx.simulate_keystrokes("ctrl-shift-8");
    assert_eq!(source(&editor, cx), format!("{T}- a **word**\n"));
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(source(&editor, cx), format!("{T}a **word**\n"));
}

#[gpui::test]
fn remote_edit_maps_source_caret(cx: &mut TestAppContext) {
    let d = doc("abc\n");
    let remote = VeilDoc::new();
    remote.import(&d.export_snapshot()).unwrap();
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 10, 10);
    let before = remote.version();
    remote.insert(0, "XY", Marks::default()).unwrap();
    d.import(&remote.export_since(&before).unwrap()).unwrap();
    cx.run_until_parked();
    assert_eq!(source(&editor, cx), format!("{T}XYabc\n"));
    let selection = editor.read_with(cx, |e, _| e.selection());
    assert_eq!(
        selection,
        Selection {
            anchor: 12,
            head: 12
        }
    );
}

#[gpui::test]
fn paste_in_source_is_literal(cx: &mut TestAppContext) {
    let d = doc("x\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, 9, 9);
    let item = ClipboardItem::new_string("\n\n# Head\n- a".to_owned());
    cx.update(|_, cx| cx.write_to_clipboard(item));
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(source(&editor, cx), format!("{T}x\n\n# Head\n- a\n"));
    assert_eq!(d.blocks(1..2)[0].attrs.kind, BlockKind::Heading(1));
    select(&editor, cx, 8, 17);
    cx.simulate_keystrokes("ctrl-c");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
    assert_eq!(copied.text().as_deref(), Some("x\n\n# Head"));
}

#[gpui::test]
fn markdown_presence_tracks_multiline_ranges_and_hides_mismatched_views(cx: &mut TestAppContext) {
    let d = doc("# Title\n\nSome **bold** text.\n\nNext line.\n");
    let (editor, cx) = open(cx, d.clone());
    let text = source(&editor, cx);
    let start = text.find("bold").unwrap();
    let end = text.find("line").unwrap();
    select(&editor, cx, end, start);
    let remote = editor.read_with(cx, |e, _| veil_editor::RemoteCursor {
        peer_id: 7,
        name: "Ada".into(),
        color: hsla(0.1, 0.8, 0.45, 1.),
        markdown: Some(e.markdown_cursor().unwrap()),
        anchor: vec![],
        head: vec![],
    });
    editor.update(cx, |e, cx| e.set_remote_cursors(vec![remote], cx));
    assert_eq!(
        editor.read_with(cx, |e, _| e.resolved_remote_cursors()),
        [(7, start..end)]
    );
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Rich, cx));
    assert!(editor.read_with(cx, |e, _| e.resolved_remote_cursors().is_empty()));
    editor.update(cx, |e, cx| e.set_mode(EditorMode::Markdown, cx));
    d.insert(0, "prefix ", Marks::default()).unwrap();
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.resolved_remote_cursors().is_empty()));
}
