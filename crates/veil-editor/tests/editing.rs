use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui::{hsla, Entity, Focusable, Keystroke, Modifiers, TestAppContext, VisualTestContext};
use veil_doc::{load_markdown, BlockKind, Mark, Marks, VeilDoc, HARD_BREAK};
use veil_editor::{command_for, Command, Editor, EditorEvent, EditorStyle, Selection};

fn style() -> EditorStyle {
    EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0))
}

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

fn kinds(doc: &VeilDoc) -> Vec<BlockKind> {
    doc.blocks(0..doc.line_count())
        .into_iter()
        .map(|b| b.attrs.kind)
        .collect()
}

fn texts(doc: &VeilDoc) -> Vec<String> {
    doc.blocks(0..doc.line_count())
        .into_iter()
        .map(|b| b.spans.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

#[gpui::test]
fn typing_inserts_and_replaces_the_selection(cx: &mut TestAppContext) {
    let d = doc("hello\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, Selection { anchor: 1, head: 4 });
    cx.simulate_input("ipp");
    assert_eq!(texts(&d), ["hippo"]);
    assert_eq!(selection(&editor, cx), caret(4));
}

#[gpui::test]
fn typing_with_pending_bold(cx: &mut TestAppContext) {
    let d = doc("ab\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(1));
    cx.simulate_keystrokes("ctrl-b");
    cx.simulate_input("XY");
    cx.simulate_keystrokes("ctrl-b");
    cx.simulate_input("z");
    assert_eq!(texts(&d), ["aXYzb"]);
    assert!(d.marks_at(3).bold, "XY is bold");
    assert!(!d.marks_at(4).bold, "z after the second Ctrl+B is not");
    assert!(!d.marks_at(1).bold);
}

#[gpui::test]
fn ctrl_b_on_a_selection_toggles_bold(cx: &mut TestAppContext) {
    let d = doc("hello\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, Selection { anchor: 0, head: 5 });
    cx.simulate_keystrokes("ctrl-b");
    assert!(d.marks_at(3).bold);
    let active = editor.read_with(cx, |editor, _| editor.active_format());
    assert!(active.marks.bold);
}

#[gpui::test]
fn enter_in_list_continues_list(cx: &mut TestAppContext) {
    let d = doc("- one\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(3));
    cx.simulate_keystrokes("enter");
    cx.simulate_input("two");
    assert_eq!(texts(&d), ["one", "two"]);
    assert_eq!(kinds(&d), [BlockKind::Bullet, BlockKind::Bullet]);
}

#[gpui::test]
fn enter_on_empty_item_exits(cx: &mut TestAppContext) {
    let d = doc("- one\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(3));
    cx.simulate_keystrokes("enter enter");
    assert_eq!(kinds(&d), [BlockKind::Bullet, BlockKind::Paragraph]);
    assert_eq!(selection(&editor, cx), caret(4));
}

#[gpui::test]
fn backspace_at_heading_start_makes_paragraph(cx: &mut TestAppContext) {
    let d = doc("para\n\n## Title\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(5));
    cx.simulate_keystrokes("backspace");
    assert_eq!(kinds(&d), [BlockKind::Paragraph, BlockKind::Paragraph]);
    assert_eq!(texts(&d), ["para", "Title"]);
    cx.simulate_keystrokes("backspace");
    assert_eq!(texts(&d), ["paraTitle"], "a second backspace joins");
    assert_eq!(selection(&editor, cx), caret(4));
}

#[gpui::test]
fn backspace_and_delete_by_grapheme_and_word(cx: &mut TestAppContext) {
    let d = doc("say e\u{301} hello world\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(7));
    cx.simulate_keystrokes("backspace");
    assert_eq!(texts(&d), ["say  hello world"]);
    // Like Windows: before a space, Ctrl+Delete removes only the space.
    cx.simulate_keystrokes("ctrl-delete");
    assert_eq!(texts(&d), ["say hello world"]);
    cx.simulate_keystrokes("ctrl-delete");
    assert_eq!(texts(&d), ["say world"], "then the word and its space");
    select(&editor, cx, caret(9));
    cx.simulate_keystrokes("ctrl-backspace");
    assert_eq!(texts(&d), ["say "]);
    select(&editor, cx, caret(0));
    cx.simulate_keystrokes("delete");
    assert_eq!(texts(&d), ["ay "]);
}

#[gpui::test]
fn shift_enter_hard_break(cx: &mut TestAppContext) {
    let d = doc("ab\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(1));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(texts(&d), [format!("a{HARD_BREAK}b")]);
    assert_eq!(d.line_count(), 1);
    assert_eq!(selection(&editor, cx), caret(1 + HARD_BREAK.len_utf8()));
}

#[gpui::test]
fn tab_indents_list_items(cx: &mut TestAppContext) {
    let d = doc("- a\n- b\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(3));
    cx.simulate_keystrokes("tab");
    assert_eq!(d.blocks(1..2)[0].attrs.indent, 1);
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(d.blocks(1..2)[0].attrs.indent, 0);
}

#[gpui::test]
fn input_rule_heading(cx: &mut TestAppContext) {
    let d = doc("");
    let (_editor, cx) = open(cx, d.clone());
    cx.simulate_input("## Hi");
    assert_eq!(kinds(&d), [BlockKind::Heading(2)]);
    assert_eq!(texts(&d), ["Hi"]);
}

#[gpui::test]
fn input_rules_for_lists_quotes_and_tasks(cx: &mut TestAppContext) {
    for (typed, kind, quote) in [
        ("* x", BlockKind::Bullet, false),
        ("+ x", BlockKind::Bullet, false),
        ("1. x", BlockKind::Ordered, false),
        ("[ ] x", BlockKind::Task { checked: false }, false),
        ("[x] x", BlockKind::Task { checked: true }, false),
        ("> x", BlockKind::Paragraph, true),
    ] {
        let d = doc("");
        let (_editor, cx) = open(cx, d.clone());
        cx.simulate_input(typed);
        let block = &d.blocks(0..1)[0];
        assert_eq!(
            (&block.attrs.kind, block.attrs.quote),
            (&kind, quote),
            "{typed}"
        );
        assert_eq!(texts(&d), ["x"], "{typed}");
    }
}

#[gpui::test]
fn input_rule_only_at_paragraph_start(cx: &mut TestAppContext) {
    let d = doc("");
    let (_editor, cx) = open(cx, d.clone());
    cx.simulate_input("a # b");
    assert_eq!(kinds(&d), [BlockKind::Paragraph]);
    assert_eq!(texts(&d), ["a # b"]);
}

#[gpui::test]
fn input_rule_undo_restores_marker(cx: &mut TestAppContext) {
    let d = doc("");
    let (_editor, cx) = open(cx, d.clone());
    cx.simulate_input("## ");
    assert_eq!(kinds(&d), [BlockKind::Heading(2)]);
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(kinds(&d), [BlockKind::Paragraph]);
    assert_eq!(texts(&d), ["## "]);
}

#[gpui::test]
fn fence_on_enter_makes_code_block(cx: &mut TestAppContext) {
    let d = doc("");
    let (_editor, cx) = open(cx, d.clone());
    cx.simulate_input("```rust");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        kinds(&d),
        [BlockKind::CodeBlock {
            language: "rust".into()
        }]
    );
    assert_eq!(texts(&d), [""]);
}

#[gpui::test]
fn dashes_on_enter_make_rule(cx: &mut TestAppContext) {
    let d = doc("");
    let (editor, cx) = open(cx, d.clone());
    cx.simulate_input("---");
    cx.simulate_keystrokes("enter");
    assert_eq!(kinds(&d), [BlockKind::Rule, BlockKind::Paragraph]);
    assert_eq!(selection(&editor, cx), caret(1));
}

#[gpui::test]
fn checkbox_click_toggles_without_moving_caret(cx: &mut TestAppContext) {
    let d = doc("- [ ] task\n\nafter\n");
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(9));
    let at = editor
        .read_with(cx, |editor, _| editor.checkbox_window_point(0))
        .unwrap();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(kinds(&d)[0], BlockKind::Task { checked: true });
    assert_eq!(selection(&editor, cx), caret(9));
}

#[gpui::test]
fn ctrl_z_undoes_only_local(cx: &mut TestAppContext) {
    let d = doc("base\n");
    let remote = VeilDoc::new();
    remote.import(&d.export_snapshot()).unwrap();
    let (editor, cx) = open(cx, d.clone());
    select(&editor, cx, caret(4));
    cx.simulate_input("!");
    let before = remote.version();
    remote.insert(0, ">", Marks::default()).unwrap();
    d.import(&remote.export_since(&before).unwrap()).unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(texts(&d), [">base"]);
    cx.simulate_keystrokes("ctrl-y");
    assert_eq!(texts(&d), [">base!"]);
}

#[gpui::test]
fn edits_emit_edited_and_typing(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, doc("x\n"));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| match event {
            EditorEvent::Edited => sink.borrow_mut().push("edited"),
            EditorEvent::Activity(veil_net::Activity::Typing) => sink.borrow_mut().push("typing"),
            _ => {}
        })
    });
    cx.simulate_input("a");
    assert!(
        events.borrow().starts_with(&["edited", "typing"]),
        "{:?}",
        events.borrow()
    );
}

/// Every shortcut in the plan's Global Constraints, as gpui reports it on
/// a US layout (Windows gives letters from the virtual key, digits
/// physically).
#[test]
fn shortcuts_map_to_commands() {
    let ks = |s: &'static str| Keystroke::parse(s).unwrap();
    for (keys, command) in [
        ("ctrl-b", Command::ToggleMark(Mark::Bold)),
        ("ctrl-i", Command::ToggleMark(Mark::Italic)),
        ("ctrl-e", Command::ToggleMark(Mark::Code)),
        ("ctrl-shift-x", Command::ToggleMark(Mark::Strike)),
        ("ctrl-shift-8", Command::SetBlock(BlockKind::Bullet)),
        ("ctrl-shift-7", Command::SetBlock(BlockKind::Ordered)),
        (
            "ctrl-shift-9",
            Command::SetBlock(BlockKind::Task { checked: false }),
        ),
        ("ctrl-shift-b", Command::ToggleQuote),
        (
            "ctrl-alt-c",
            Command::SetBlock(BlockKind::CodeBlock {
                language: String::new(),
            }),
        ),
        ("ctrl-alt-0", Command::SetBlock(BlockKind::Paragraph)),
        ("ctrl-alt-1", Command::SetBlock(BlockKind::Heading(1))),
        ("ctrl-alt-2", Command::SetBlock(BlockKind::Heading(2))),
        ("ctrl-alt-3", Command::SetBlock(BlockKind::Heading(3))),
        ("tab", Command::Indent),
        ("shift-tab", Command::Outdent),
        ("ctrl-z", Command::Undo),
        ("ctrl-y", Command::Redo),
        ("ctrl-shift-z", Command::Redo),
    ] {
        assert_eq!(command_for(&ks(keys)), Some(command), "{keys}");
    }
    for keys in ["b", "ctrl-alt-4", "ctrl-shift-1", "alt-b", "ctrl-q"] {
        assert_eq!(command_for(&ks(keys)), None, "{keys}");
    }
}

/// The number row stays physical whatever character it types.
#[test]
fn number_row_shortcuts_are_physical() {
    let with_char = |s: &'static str, c: &str| {
        let mut k = Keystroke::parse(s).unwrap();
        k.key_char = Some(c.into());
        k
    };
    assert_eq!(
        command_for(&with_char("ctrl-shift-8", "*")),
        Some(Command::SetBlock(BlockKind::Bullet))
    );
    assert_eq!(
        command_for(&with_char("ctrl-shift-8", "8")),
        Some(Command::SetBlock(BlockKind::Bullet))
    );
    // AZERTY: the 2 key types é; Ctrl+Alt+2 is still heading 2.
    assert_eq!(
        command_for(&with_char("ctrl-alt-2", "é")),
        Some(Command::SetBlock(BlockKind::Heading(2)))
    );
    // Polish AltGr+C types ć: text, not the code block shortcut.
    assert_eq!(command_for(&with_char("ctrl-alt-c", "ć")), None);
}
