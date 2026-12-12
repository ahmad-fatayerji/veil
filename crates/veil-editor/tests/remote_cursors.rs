use std::sync::Arc;

use gpui::{hsla, Focusable, TestAppContext};
use veil_doc::{load_markdown, Marks, VeilDoc};
use veil_editor::{Editor, EditorStyle, RemoteCursor};

fn setup(cx: &mut TestAppContext) -> (Arc<VeilDoc>, VeilDoc) {
    cx.update(veil_editor::init);
    let local = VeilDoc::new();
    load_markdown(&local, "hello world\n", "t.md");
    let remote = VeilDoc::new();
    remote.import(&local.export_snapshot()).unwrap();
    (Arc::new(local), remote)
}

fn cursor(remote: &VeilDoc, peer_id: u64, anchor: usize, head: usize) -> RemoteCursor {
    RemoteCursor {
        markdown: None,
        peer_id,
        name: "Ada".into(),
        color: hsla(0.1, 0.8, 0.5, 1.0),
        anchor: remote.cursor_at(anchor, true),
        head: remote.cursor_at(head, true),
    }
}

#[gpui::test]
fn remote_cursor_resolves_after_edits(cx: &mut TestAppContext) {
    let (local, remote) = setup(cx);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(local.clone(), style, w, cx));
    cx.update(|w, cx| w.focus(&editor.focus_handle(cx), cx));
    // The remote peer selects "world" (6..11).
    let c = cursor(&remote, 7, 6, 11);
    editor.update(cx, |e, cx| e.set_remote_cursors(vec![c], cx));
    local.insert(0, "XX", Marks::default()).unwrap();
    cx.run_until_parked();
    let ranges = editor.read_with(cx, |e, _| e.resolved_remote_cursors());
    assert_eq!(ranges, [(7, 8..13)]);
    assert!(editor.read_with(cx, |e, _| e.remote_label_visible(7)));
}

#[gpui::test]
fn unresolvable_cursor_skipped(cx: &mut TestAppContext) {
    let (local, remote) = setup(cx);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(local.clone(), style, w, cx));
    let good = cursor(&remote, 1, 2, 2);
    let mut garbage = cursor(&remote, 2, 0, 0);
    garbage.anchor = vec![0xde, 0xad];
    let mut empty = cursor(&remote, 3, 0, 0);
    empty.head = Vec::new();
    editor.update(cx, |e, cx| {
        e.set_remote_cursors(vec![garbage, good, empty], cx)
    });
    cx.run_until_parked();
    let ranges = editor.read_with(cx, |e, _| e.resolved_remote_cursors());
    assert_eq!(ranges, [(1, 2..2)]);
}

#[gpui::test]
fn label_hides_after_two_seconds_and_returns_on_movement(cx: &mut TestAppContext) {
    let (local, remote) = setup(cx);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|w, cx| Editor::new(local.clone(), style, w, cx));
    let c = cursor(&remote, 5, 1, 1);
    editor.update(cx, |e, cx| e.set_remote_cursors(vec![c.clone()], cx));
    assert!(editor.read_with(cx, |e, _| e.remote_label_visible(5)));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(2_100));
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |e, _| e.remote_label_visible(5)));
    // The same position again is not movement.
    editor.update(cx, |e, cx| e.set_remote_cursors(vec![c], cx));
    assert!(!editor.read_with(cx, |e, _| e.remote_label_visible(5)));
    let moved = cursor(&remote, 5, 3, 3);
    editor.update(cx, |e, cx| e.set_remote_cursors(vec![moved], cx));
    assert!(editor.read_with(cx, |e, _| e.remote_label_visible(5)));
}
