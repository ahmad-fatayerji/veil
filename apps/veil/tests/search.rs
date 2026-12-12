//! Ctrl+K search, driven through a real window.

use gpui::{px, AppContext as _, Entity, Focusable, TestAppContext, VisualTestContext};
use veil_app::{
    keybinds::Keybinds,
    workspace::{SearchAction, SearchRow, TabKind, Workspace},
};
use veil_doc::{load_markdown, VeilDoc};
use veil_editor::Selection;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    // Never the real settings folders; these tests do not write files.
    let dirs = veil_app::app::AppDirs {
        config: std::env::temp_dir().join("veil-test-unused"),
        data: std::env::temp_dir().join("veil-test-unused"),
    };
    cx.update(|cx| veil_app::app::init(veil_app::prefs::AppPrefs::default(), dirs, cx));
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    cx.run_until_parked();
    (workspace.unwrap(), cx)
}

/// A new document tab holding `markdown`, selected, with the editor focused.
fn document(
    workspace: &Entity<Workspace>,
    markdown: &str,
    cx: &mut VisualTestContext,
) -> std::sync::Arc<VeilDoc> {
    let doc = workspace.update_in(cx, |w, window, cx| {
        w.new_document(window, cx);
        w.selected().unwrap().doc.clone()
    });
    load_markdown(&doc, markdown, "t.md");
    workspace.update_in(cx, |w, window, cx| {
        let handle = w.selected().unwrap().editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    doc
}

fn search_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |w, _| w.search().is_some())
}

fn counter(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).counter())
}

fn selected_row(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<SearchRow> {
    workspace.read_with(cx, |w, cx| {
        w.search().unwrap().read(cx).selected_row().cloned()
    })
}

fn editor_selection(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Selection {
    workspace.read_with(cx, |w, cx| {
        w.selected().unwrap().editor.read(cx).selection()
    })
}

fn highlights(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    workspace.read_with(cx, |w, cx| {
        w.selected()
            .unwrap()
            .editor
            .read(cx)
            .search_highlights()
            .0
            .len()
    })
}

/// Opens search and types `query`.
fn find(workspace: &Entity<Workspace>, query: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(search_open(workspace, cx));
    cx.simulate_input(query);
    cx.run_until_parked();
}

#[gpui::test]
fn ctrl_k_opens_and_focuses_search(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "hello\n", cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(search_open(&workspace, cx));
    cx.simulate_input("hel");
    cx.run_until_parked();
    let query = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).query(cx));
    assert_eq!(query.as_ref(), "hel", "typing goes to the search field");
}

#[gpui::test]
fn typing_highlights_and_counts(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "budget a\n\nb budget\n", cx);
    find(&workspace, "budget", cx);
    assert_eq!(counter(&workspace, cx), "1 of 2");
    assert_eq!(highlights(&workspace, cx), 2);
}

#[gpui::test]
fn arrows_step_through_matches_and_count(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "budget a\n\nb budget\n", cx);
    find(&workspace, "budget", cx);
    assert_eq!(counter(&workspace, cx), "1 of 2");
    cx.simulate_keystrokes("down");
    assert_eq!(counter(&workspace, cx), "2 of 2");
    cx.simulate_keystrokes("up");
    assert_eq!(counter(&workspace, cx), "1 of 2");
    assert!(search_open(&workspace, cx), "the arrows do not close");
}

#[gpui::test]
fn enter_lands_on_the_selected_match(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "budget a\n\nb budget\n", cx);
    find(&workspace, "budget", cx);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    let at = doc.text().rfind("budget").unwrap();
    assert_eq!(
        editor_selection(&workspace, cx),
        Selection {
            anchor: at,
            head: at + 6
        }
    );
}

#[gpui::test]
fn escape_restores_selection_and_scroll(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let markdown: String = (0..300).map(|i| format!("line {i}\n\n")).collect();
    document(&workspace, &markdown, cx);
    let before = Selection { anchor: 2, head: 4 };
    workspace.update_in(cx, |w, _, cx| {
        let editor = w.selected().unwrap().editor.clone();
        editor.update(cx, |e, cx| e.select(before, cx));
    });
    cx.run_until_parked();
    find(&workspace, "line 250", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    assert_eq!(editor_selection(&workspace, cx), before);
    assert_eq!(highlights(&workspace, cx), 0);
    let scroll = workspace.read_with(cx, |w, cx| {
        w.selected().unwrap().editor.read(cx).scroll_top()
    });
    assert_eq!(scroll, px(0.));
}

#[gpui::test]
fn ctrl_enter_lands_selects_match_and_focuses_editor(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "one budget\n", cx);
    find(&workspace, "budget", cx);
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    let at = doc.text().find("budget").unwrap();
    assert_eq!(
        editor_selection(&workspace, cx),
        Selection {
            anchor: at,
            head: at + 6
        }
    );
    assert_eq!(highlights(&workspace, cx), 0);
    let focused = workspace.update_in(cx, |w, window, cx| {
        w.selected()
            .unwrap()
            .editor
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(focused);
}

#[gpui::test]
fn arrows_move_through_all_rows(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "a new line\n", cx);
    // "new" matches the text and the New document action.
    find(&workspace, "new", cx);
    assert!(matches!(
        selected_row(&workspace, cx),
        Some(SearchRow::Match { .. })
    ));
    cx.simulate_keystrokes("down");
    assert_eq!(
        selected_row(&workspace, cx),
        Some(SearchRow::Action(SearchAction::NewDocument))
    );
    cx.simulate_keystrokes("down");
    assert!(
        matches!(selected_row(&workspace, cx), Some(SearchRow::Match { .. })),
        "wraps to the top"
    );
    cx.simulate_keystrokes("up");
    assert_eq!(
        selected_row(&workspace, cx),
        Some(SearchRow::Action(SearchAction::NewDocument))
    );
}

#[gpui::test]
fn enter_after_typing_save_does_not_save(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "nothing here\n", cx);
    find(&workspace, "save", cx);
    assert_eq!(selected_row(&workspace, cx), None);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(search_open(&workspace, cx), "Enter did nothing");
}

#[gpui::test]
fn empty_query_enter_runs_new_document(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "text\n", cx);
    let tabs = workspace.read_with(cx, |w, _| w.tabs().len());
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    assert_eq!(workspace.read_with(cx, |w, _| w.tabs().len()), tabs + 1);
}

#[gpui::test]
fn ctrl_k_again_selects_the_query(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "text\n", cx);
    find(&workspace, "abc", cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("x");
    cx.run_until_parked();
    let query = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).query(cx));
    assert_eq!(query.as_ref(), "x", "the selected query was typed over");
}

#[gpui::test]
fn custom_keybind_on_ctrl_k_wins(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    cx.update(|_, cx| {
        let mut binds = cx.global::<Keybinds>().clone();
        binds.new_document = "Ctrl+K".into();
        cx.set_global(binds);
    });
    let tabs = workspace.read_with(cx, |w, _| w.tabs().len());
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    assert!(workspace.read_with(cx, |w, _| w.tabs().len()) >= tabs);
    assert_eq!(
        workspace.read_with(cx, |w, _| w.selected().unwrap().kind),
        TabKind::Document
    );
}

#[gpui::test]
fn ctrl_k_blocked_while_settings_open(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    workspace.update_in(cx, |w, window, cx| {
        w.open_settings(veil_app::settings::Section::General, window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
}

#[gpui::test]
fn closing_the_current_tab_closes_search(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "budget\n", cx);
    document(&workspace, "budget too\n", cx);
    find(&workspace, "budget", cx);
    workspace.update_in(cx, |w, window, cx| {
        let id = w.selected().unwrap().id;
        w.select(w.tabs()[1].id, cx);
        w.request_close(id, window, cx);
    });
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
}

#[gpui::test]
fn clicking_into_the_document_closes_search(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    // GPUI only delivers focus transitions to the active window.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    document(&workspace, "one budget\n", cx);
    find(&workspace, "budget", cx);
    workspace.update_in(cx, |w, window, cx| {
        let handle = w.selected().unwrap().editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    assert_eq!(highlights(&workspace, cx), 0);
}

/// Selects the first row matching `pick` and lands on it with Ctrl+Enter.
fn land_on(
    workspace: &Entity<Workspace>,
    pick: impl Fn(&SearchRow) -> bool,
    cx: &mut VisualTestContext,
) {
    let rows = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).rows().to_vec());
    let target = rows.iter().position(pick).expect("a matching row");
    for _ in 0..rows.len() {
        let at = workspace.read_with(cx, |w, cx| {
            let search = w.search().unwrap().read(cx);
            search
                .selected_row()
                .and_then(|row| search.rows().iter().position(|r| r == row))
        });
        if at == Some(target) {
            break;
        }
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
}

#[gpui::test]
fn other_tab_match_switches_tab_and_selects(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let other = document(&workspace, "far budget\n", cx);
    document(&workspace, "nothing\n", cx);
    find(&workspace, "budget", cx);
    land_on(&workspace, |r| matches!(r, SearchRow::Match { .. }), cx);
    let doc = workspace.read_with(cx, |w, _| w.selected().unwrap().doc.clone());
    assert!(std::sync::Arc::ptr_eq(&doc, &other));
    let at = other.text().find("budget").unwrap();
    assert_eq!(
        editor_selection(&workspace, cx),
        Selection {
            anchor: at,
            head: at + 6
        }
    );
}

#[gpui::test]
fn more_row_reopens_search_in_that_tab_with_query(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let many: String = (0..25).map(|i| format!("x{i}\n\n")).collect();
    let other = document(&workspace, &many, cx);
    document(&workspace, "nothing\n", cx);
    find(&workspace, "x", cx);
    land_on(
        &workspace,
        |r| matches!(r, SearchRow::More { count: 5, .. }),
        cx,
    );
    assert!(search_open(&workspace, cx));
    let doc = workspace.read_with(cx, |w, _| w.selected().unwrap().doc.clone());
    assert!(std::sync::Arc::ptr_eq(&doc, &other));
    let query = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).query(cx));
    assert_eq!(query.as_ref(), "x");
    assert_eq!(counter(&workspace, cx), "1 of 25");
}

#[gpui::test]
fn tab_row_switches_tab(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let first = document(&workspace, "a\n", cx);
    first.set_title("Groceries");
    document(&workspace, "b\n", cx);
    find(&workspace, "groc", cx);
    land_on(&workspace, |r| matches!(r, SearchRow::Tab { .. }), cx);
    let doc = workspace.read_with(cx, |w, _| w.selected().unwrap().doc.clone());
    assert!(std::sync::Arc::ptr_eq(&doc, &first));
}

#[gpui::test]
fn title_row_focuses_title_and_selects_match(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "body\n", cx);
    // `set_value` emits no Change, so the document's title is set directly.
    doc.set_title("Budget plan");
    workspace.update_in(cx, |w, window, cx| {
        let input = w.selected().unwrap().title_input.clone();
        input.update(cx, |i, cx| i.set_value("Budget plan", window, cx));
    });
    cx.run_until_parked();
    find(&workspace, "plan", cx);
    land_on(&workspace, |r| matches!(r, SearchRow::Title { .. }), cx);
    let focused = workspace.update_in(cx, |w, window, cx| {
        w.selected()
            .unwrap()
            .title_input
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(focused);
}

#[gpui::test]
fn remote_edit_while_open_keeps_current_match(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "x one\n\nx two\n", cx);
    find(&workspace, "x", cx);
    cx.simulate_keystrokes("down");
    assert_eq!(counter(&workspace, cx), "2 of 2");
    doc.insert(0, "intro ", veil_doc::Marks::default()).unwrap();
    cx.run_until_parked();
    assert_eq!(counter(&workspace, cx), "2 of 2");
    let (ranges, current) = workspace.read_with(cx, |w, cx| {
        let (ranges, current) = w.selected().unwrap().editor.read(cx).search_highlights();
        (ranges.to_vec(), current)
    });
    let text = doc.text();
    assert_eq!(ranges.len(), 2);
    assert_eq!(&text[ranges[1].clone()], "x");
    assert_eq!(current, Some(1));
}

#[gpui::test]
fn remote_delete_above_keeps_current_match(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "x one\n\nx two\n\nx three\n", cx);
    find(&workspace, "x", cx);
    cx.simulate_keystrokes("down");
    assert_eq!(counter(&workspace, cx), "2 of 3");
    // A collaborator deletes one character above the current match.
    let o = doc.text().find("one").unwrap();
    doc.delete(o..o + 1).unwrap();
    cx.run_until_parked();
    assert_eq!(counter(&workspace, cx), "2 of 3");
}

#[gpui::test]
fn picked_row_survives_a_remote_edit(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "budget elsewhere\n", cx);
    let doc = document(&workspace, "budget\n", cx);
    find(&workspace, "budget", cx);
    // Up from this document's only match wraps to the other tab's match.
    cx.simulate_keystrokes("up");
    let picked = selected_row(&workspace, cx);
    let first = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).rows()[0].clone());
    assert!(picked.is_some());
    assert_ne!(picked.as_ref(), Some(&first));
    doc.insert(0, "intro ", veil_doc::Marks::default()).unwrap();
    cx.run_until_parked();
    assert_eq!(selected_row(&workspace, cx), picked);
}

#[gpui::test]
fn remote_edit_adding_a_match_updates_counter(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "x one\n", cx);
    find(&workspace, "x", cx);
    assert_eq!(counter(&workspace, cx), "1 of 1");
    let remote = VeilDoc::new();
    remote.import(&doc.export_snapshot()).unwrap();
    let before = remote.version();
    let end = remote.split_block(remote.len() - 1).unwrap();
    remote
        .insert(end, "x again", veil_doc::Marks::default())
        .unwrap();
    doc.import(&remote.export_since(&before).unwrap()).unwrap();
    cx.run_until_parked();
    assert_eq!(counter(&workspace, cx), "1 of 2");
}

#[gpui::test]
fn rows_show_snippet_with_heading_prefix(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "intro\n\n# Plan\n\nthe budget is fixed\n", cx);
    find(&workspace, "budget", cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("search-row-0").is_some());
    let row = workspace.read_with(cx, |w, cx| w.search().unwrap().read(cx).rows()[0].clone());
    let SearchRow::Match {
        heading, snippet, ..
    } = row
    else {
        panic!("not a match row");
    };
    assert_eq!(heading.as_deref(), Some("Plan"));
    assert_eq!(snippet.hit, "budget");
}

#[gpui::test]
fn action_rows_show_live_shortcuts(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    document(&workspace, "text\n", cx);
    cx.update(|_, cx| {
        let mut binds = cx.global::<Keybinds>().clone();
        binds.new_document = "Ctrl+Shift+N".into();
        cx.set_global(binds);
    });
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(cx.debug_bounds("search-shortcut-NewDocument").is_some());
    assert!(cx.debug_bounds("search-shortcut-Settings").is_none());
}

#[gpui::test]
fn clicking_a_row_lands(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let doc = document(&workspace, "x one\n\nx two\n", cx);
    find(&workspace, "x", cx);
    let bounds = cx.debug_bounds("search-row-1").expect("second row painted");
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!search_open(&workspace, cx));
    let at = doc.text().rfind('x').unwrap();
    assert_eq!(
        editor_selection(&workspace, cx),
        Selection {
            anchor: at,
            head: at + 1
        }
    );
}

#[gpui::test]
fn renders_with_reduce_motion(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    document(&workspace, "x\n", cx);
    find(&workspace, "x", cx);
    assert!(cx.debug_bounds("search-box").is_some());
    assert!(cx.debug_bounds("search-row-0").is_some());
}
