//! Review Focus 5: typing in a 5 000-line document reshapes only the edited
//! block and stays fast.

use std::{sync::Arc, time::Instant};

use gpui::{hsla, Focusable, TestAppContext};
use veil_doc::{load_markdown, VeilDoc};
use veil_editor::{Editor, EditorStyle, Selection};

#[gpui::test]
fn typing_in_a_long_document_reshapes_only_the_edited_block(cx: &mut TestAppContext) {
    let mut source = String::new();
    for i in 0..5_000 {
        source.push_str(&format!("Line {i} with some **bold** words.\n\n"));
    }
    let doc = VeilDoc::new();
    load_markdown(&doc, &source, "long.md");
    let doc = Arc::new(doc);
    cx.update(veil_editor::init);
    let style = EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0));
    let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc.clone(), style, window, cx));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.run_until_parked();
    let at = doc.blocks(2_500..2_501)[0].start + 4;
    editor.update(cx, |e, cx| {
        e.select(
            Selection {
                anchor: at,
                head: at,
            },
            cx,
        )
    });
    cx.run_until_parked();
    // The first key scrolls the caret into view and lays out that screen.
    cx.simulate_input("x");
    cx.run_until_parked();

    let before = editor.read_with(cx, |e, _| e.shaped_block_count());
    let started = Instant::now();
    for _ in 0..20 {
        cx.simulate_input("x");
        cx.run_until_parked();
    }
    let elapsed = started.elapsed();
    let shaped = editor.read_with(cx, |e, _| e.shaped_block_count()) - before;

    assert!(shaped <= 20, "reshaped {shaped} blocks for 20 keystrokes");
    // Generous for debug builds; O(document) work per key would blow it.
    assert!(
        elapsed.as_secs_f32() < 5.0,
        "20 keystrokes took {elapsed:?}"
    );
}
