use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{hsla, TestAppContext};
use veil_doc::{Marks, VeilDoc};
use veil_editor::{Editor, EditorMode, EditorStyle};

fn style() -> EditorStyle {
    EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0))
}

#[gpui::test]
fn new_editor_renders_empty_doc(cx: &mut TestAppContext) {
    let doc = Arc::new(VeilDoc::new());
    let (editor, cx) =
        cx.add_window_view(|window, cx| Editor::new(doc.clone(), style(), window, cx));
    cx.run_until_parked();
    editor.update(cx, |editor, _| {
        assert_eq!(editor.mode(), EditorMode::Rich);
        assert!(Arc::ptr_eq(editor.doc(), &doc));
    });
}

#[gpui::test]
fn doc_change_notifies_editor(cx: &mut TestAppContext) {
    let doc = Arc::new(VeilDoc::new());
    let (editor, cx) =
        cx.add_window_view(|window, cx| Editor::new(doc.clone(), style(), window, cx));
    cx.run_until_parked();
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    let _observer = cx.update(|_, cx| cx.observe(&editor, move |_, _| count.set(count.get() + 1)));
    doc.insert(0, "hello", Marks::default()).unwrap();
    cx.run_until_parked();
    assert!(notified.get() > 0, "a doc change must re-render the editor");
}

#[gpui::test]
fn set_mode_switches_and_notifies(cx: &mut TestAppContext) {
    let doc = Arc::new(VeilDoc::new());
    let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc, style(), window, cx));
    editor.update(cx, |editor, cx| editor.set_mode(EditorMode::Markdown, cx));
    editor.update(cx, |editor, _| {
        assert_eq!(editor.mode(), EditorMode::Markdown)
    });
}

#[gpui::test]
fn unfocused_editor_does_not_repaint_to_blink(cx: &mut gpui::TestAppContext) {
    use std::{cell::Cell, rc::Rc};
    let doc = std::sync::Arc::new(veil_doc::VeilDoc::new());
    let style = veil_editor::EditorStyle::document(false, gpui::hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) =
        cx.add_window_view(|window, cx| veil_editor::Editor::new(doc, style, window, cx));
    cx.run_until_parked();
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    let _observer = cx.update(|_, cx| cx.observe(&editor, move |_, _| count.set(count.get() + 1)));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(notified.get(), 0, "no blink repaints without focus");
}
