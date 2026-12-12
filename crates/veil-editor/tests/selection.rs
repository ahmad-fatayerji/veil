use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui::{
    hsla, point, px, Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, TestAppContext, VisualTestContext,
};
use veil_doc::{load_markdown, Marks, VeilDoc};
use veil_editor::{Editor, EditorEvent, EditorStyle, Selection};

fn style() -> EditorStyle {
    EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0))
}

/// A focused editor on `doc`, painted once.
fn open(cx: &mut TestAppContext, doc: Arc<VeilDoc>) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(veil_editor::init);
    let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc, style(), window, cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.run_until_parked();
    (editor, cx)
}

fn doc(text: &str) -> Arc<VeilDoc> {
    let doc = VeilDoc::new();
    load_markdown(&doc, text, "test.md");
    Arc::new(doc)
}

fn caret(at: usize) -> Selection {
    Selection {
        anchor: at,
        head: at,
    }
}

fn select(editor: &Entity<Editor>, cx: &mut VisualTestContext, selection: Selection) {
    editor.update(cx, |editor, cx| editor.select(selection, cx));
}

fn selection(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Selection {
    editor.read_with(cx, |editor, _| editor.selection())
}

/// Window position of the caret before `offset`, from the last paint.
fn point_of(editor: &Entity<Editor>, cx: &mut VisualTestContext, offset: usize) -> Point<Pixels> {
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| editor.window_point_for_offset(offset))
}

#[gpui::test]
fn arrows_move_by_grapheme(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("e\u{301}👍🏽x\n"));
    select(&editor, cx, caret(0));
    let mut seen = Vec::new();
    for _ in 0..4 {
        cx.simulate_keystrokes("right");
        seen.push(selection(&editor, cx).head);
    }
    assert_eq!(seen, [3, 11, 12, 12]);
    cx.simulate_keystrokes("left left");
    assert_eq!(selection(&editor, cx), caret(3));
}

#[gpui::test]
fn arrows_cross_block_boundaries(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("ab\n\ncd\n"));
    select(&editor, cx, caret(2));
    cx.simulate_keystrokes("right");
    assert_eq!(selection(&editor, cx), caret(3));
    cx.simulate_keystrokes("left");
    assert_eq!(selection(&editor, cx), caret(2));
}

#[gpui::test]
fn ctrl_arrow_moves_by_word(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("hello big world\n"));
    select(&editor, cx, caret(0));
    let mut seen = Vec::new();
    for _ in 0..3 {
        cx.simulate_keystrokes("ctrl-right");
        seen.push(selection(&editor, cx).head);
    }
    assert_eq!(seen, [6, 10, 15]);
    cx.simulate_keystrokes("ctrl-left");
    assert_eq!(selection(&editor, cx), caret(10));
    cx.simulate_keystrokes("ctrl-left ctrl-left");
    assert_eq!(selection(&editor, cx), caret(0));
}

#[gpui::test]
fn shift_extends(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("hello\n"));
    select(&editor, cx, caret(1));
    cx.simulate_keystrokes("shift-right shift-right");
    assert_eq!(selection(&editor, cx), Selection { anchor: 1, head: 3 });
    cx.simulate_keystrokes("shift-ctrl-left");
    assert_eq!(selection(&editor, cx), Selection { anchor: 1, head: 0 });
    // A plain arrow collapses to that side of the selection.
    cx.simulate_keystrokes("right");
    assert_eq!(selection(&editor, cx), caret(1));
    cx.simulate_keystrokes("shift-end");
    assert_eq!(selection(&editor, cx), Selection { anchor: 1, head: 5 });
    cx.simulate_keystrokes("ctrl-a");
    assert_eq!(selection(&editor, cx), Selection { anchor: 0, head: 5 });
}

#[gpui::test]
fn home_end_and_document_edges(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("first line\n\nsecond\n"));
    select(&editor, cx, caret(3));
    cx.simulate_keystrokes("end");
    assert_eq!(selection(&editor, cx), caret(10));
    cx.simulate_keystrokes("home");
    assert_eq!(selection(&editor, cx), caret(0));
    cx.simulate_keystrokes("ctrl-end");
    assert_eq!(selection(&editor, cx), caret(17));
    cx.simulate_keystrokes("ctrl-home");
    assert_eq!(selection(&editor, cx), caret(0));
}

#[gpui::test]
fn up_down_keeps_goal_column(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("abcdef\n\nab\n\nabcdef\n"));
    // Lines start at 0, 7 and 10.
    select(&editor, cx, caret(5));
    cx.simulate_keystrokes("down");
    assert_eq!(
        selection(&editor, cx),
        caret(9),
        "clamped to the short line"
    );
    cx.simulate_keystrokes("down");
    assert_eq!(selection(&editor, cx), caret(15), "back at the goal column");
    cx.simulate_keystrokes("up up");
    assert_eq!(selection(&editor, cx), caret(5));
    cx.simulate_keystrokes("up");
    assert_eq!(selection(&editor, cx), caret(0), "up from the first line");
    cx.simulate_keystrokes("shift-down");
    assert_eq!(selection(&editor, cx), Selection { anchor: 0, head: 7 });
}

#[gpui::test]
fn remote_insert_before_caret_keeps_position(cx: &mut TestAppContext) {
    let local = doc("abc def\n");
    let remote = VeilDoc::new();
    remote.import(&local.export_snapshot()).unwrap();
    let (editor, cx) = open(cx, local.clone());
    select(&editor, cx, Selection { anchor: 4, head: 6 });

    let before = remote.version();
    remote.insert(0, "xyz", Marks::default()).unwrap();
    local
        .import(&remote.export_since(&before).unwrap())
        .unwrap();
    cx.run_until_parked();

    assert_eq!(selection(&editor, cx), Selection { anchor: 7, head: 9 });
    assert_eq!(&local.text()[7..9], "de");
}

#[gpui::test]
fn double_click_selects_word(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("hello world\n"));
    let at = point_of(&editor, cx, 8) + point(px(3.), px(4.));
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    assert_eq!(
        selection(&editor, cx),
        Selection {
            anchor: 6,
            head: 11
        }
    );
}

#[gpui::test]
fn triple_click_selects_block(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("one two\n\nthree\n"));
    let at = point_of(&editor, cx, 2) + point(px(3.), px(4.));
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 3,
        first_mouse: false,
    });
    assert_eq!(selection(&editor, cx), Selection { anchor: 0, head: 7 });
}

#[gpui::test]
fn click_drag_and_shift_click(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("hello world\n"));
    let start = point_of(&editor, cx, 1) + point(px(1.), px(4.));
    let end = point_of(&editor, cx, 7) + point(px(1.), px(4.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    assert_eq!(selection(&editor, cx), caret(1));
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(selection(&editor, cx), Selection { anchor: 1, head: 7 });

    let far = point_of(&editor, cx, 10) + point(px(1.), px(4.));
    cx.simulate_click(far, Modifiers::shift());
    assert_eq!(
        selection(&editor, cx),
        Selection {
            anchor: 1,
            head: 10
        }
    );
}

#[gpui::test]
fn selection_events_and_presence_cursor(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("hello\n"));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            sink.borrow_mut().push(match event {
                EditorEvent::SelectionChanged => "changed",
                EditorEvent::Activity(veil_net::Activity::Selecting) => "selecting",
                _ => "other",
            });
        })
    });
    select(&editor, cx, caret(2));
    select(&editor, cx, Selection { anchor: 1, head: 4 });
    assert_eq!(*events.borrow(), ["changed", "changed", "selecting"]);

    let (anchor, head) = editor
        .read_with(cx, |editor, _| editor.local_cursor())
        .unwrap();
    let doc = editor.read_with(cx, |editor, _| editor.doc().clone());
    assert_eq!(doc.resolve_cursor(&anchor), Some(1));
    assert_eq!(doc.resolve_cursor(&head), Some(4));
}

#[test]
fn selection_range_and_caret() {
    let backward = Selection { anchor: 5, head: 2 };
    assert_eq!(backward.range(), 2..5);
    assert!(!backward.is_caret());
    assert!(caret(3).is_caret());
}
