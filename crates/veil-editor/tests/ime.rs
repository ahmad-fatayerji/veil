use std::sync::Arc;

use gpui::{hsla, Entity, EntityInputHandler, Focusable, TestAppContext, VisualTestContext};
use veil_doc::{load_markdown, VeilDoc};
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

/// Runs `f` as the platform input handler would.
fn ime<R>(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut Editor, &mut gpui::Window, &mut gpui::Context<Editor>) -> R,
) -> R {
    cx.update(|window, cx| editor.update(cx, |editor, cx| f(editor, window, cx)))
}

#[gpui::test]
fn ime_composition_commits_once(cx: &mut TestAppContext) {
    let d = doc("ab\n");
    let (editor, cx) = open(cx, d.clone());
    editor.update(cx, |e, cx| e.select(Selection { anchor: 1, head: 1 }, cx));
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "に", None, w, cx)
    });
    assert_eq!(
        d.text(),
        "aにb\n",
        "composition is in the doc for collaborators"
    );
    assert_eq!(
        ime(&editor, cx, |e, w, cx| e.marked_text_range(w, cx)),
        Some(1..2)
    );
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "にほ", None, w, cx)
    });
    assert_eq!(d.text(), "aにほb\n");
    assert_eq!(
        ime(&editor, cx, |e, w, cx| e.marked_text_range(w, cx)),
        Some(1..3)
    );
    ime(&editor, cx, |e, w, cx| {
        e.replace_text_in_range(None, "日本", w, cx)
    });
    assert_eq!(d.text(), "a日本b\n");
    assert_eq!(
        ime(&editor, cx, |e, w, cx| e.marked_text_range(w, cx)),
        None
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.selection()),
        Selection { anchor: 7, head: 7 }
    );
}

#[gpui::test]
fn ime_cancel_removes_composition(cx: &mut TestAppContext) {
    let d = doc("ab\n");
    let (editor, cx) = open(cx, d.clone());
    editor.update(cx, |e, cx| e.select(Selection { anchor: 1, head: 1 }, cx));
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "に", None, w, cx)
    });
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "", None, w, cx)
    });
    assert_eq!(d.text(), "ab\n");
    assert_eq!(
        ime(&editor, cx, |e, w, cx| e.marked_text_range(w, cx)),
        None
    );
}

#[gpui::test]
fn ime_inherits_bold(cx: &mut TestAppContext) {
    let d = doc("ab\n");
    let (editor, cx) = open(cx, d.clone());
    editor.update(cx, |e, cx| e.select(Selection { anchor: 1, head: 1 }, cx));
    cx.simulate_keystrokes("ctrl-b");
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "に", None, w, cx)
    });
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(None, "にほ", None, w, cx)
    });
    ime(&editor, cx, |e, w, cx| {
        e.replace_text_in_range(None, "日本", w, cx)
    });
    assert_eq!(d.text(), "a日本b\n");
    assert!(
        d.marks_at(4).bold && d.marks_at(7).bold,
        "composed text is bold"
    );
    assert!(!d.marks_at(1).bold && !d.marks_at(8).bold);
}

#[gpui::test]
fn utf16_ranges_convert(cx: &mut TestAppContext) {
    // 👍 is two UTF-16 units and four UTF-8 bytes.
    let d = doc("👍x\n");
    let (editor, cx) = open(cx, d.clone());
    editor.update(cx, |e, cx| e.select(Selection { anchor: 4, head: 5 }, cx));
    let selected = ime(&editor, cx, |e, w, cx| e.selected_text_range(false, w, cx)).unwrap();
    assert_eq!(selected.range, 2..3);
    ime(&editor, cx, |e, w, cx| {
        e.replace_and_mark_text_in_range(Some(2..3), "か", Some(1..1), w, cx)
    });
    assert_eq!(d.text(), "👍か\n");
    assert_eq!(
        ime(&editor, cx, |e, w, cx| e.marked_text_range(w, cx)),
        Some(2..3)
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.selection()),
        Selection { anchor: 7, head: 7 },
        "new_selected_range is relative to the composition"
    );
    let mut adjusted = None;
    let text = ime(&editor, cx, |e, w, cx| {
        e.text_for_range(0..3, &mut adjusted, w, cx)
    });
    assert_eq!(text.as_deref(), Some("👍か"));
    assert_eq!(adjusted, Some(0..3));
}
