//! Workspace, tabs and the document screen, driven through a real window.

use gpui::{AppContext as _, Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use veil_app::workspace::{TabKind, Workspace};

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

fn selected_work_index(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    workspace.read_with(cx, |w, _| {
        let id = w.selected().unwrap().id;
        w.tabs().iter().skip(1).position(|t| t.id == id).unwrap()
    })
}

fn new_documents(workspace: &Entity<Workspace>, n: usize, cx: &mut VisualTestContext) {
    for _ in 0..n {
        workspace.update_in(cx, |w, window, cx| {
            w.new_document(window, cx);
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn home_stays_pinned_when_opening_documents(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 1);
        assert_eq!(w.tabs()[0].kind, TabKind::Home);
    });
    new_documents(&workspace, 1, cx);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 2, "Home stays pinned");
        assert_eq!(w.tabs()[1].kind, TabKind::Document);
        assert_eq!(w.selected().unwrap().id, w.tabs()[1].id);
    });
    new_documents(&workspace, 1, cx);
    workspace.read_with(cx, |w, _| assert_eq!(w.tabs().len(), 3));
    assert_eq!(
        selected_work_index(&workspace, cx),
        1,
        "a new tab is selected"
    );

    let home = cx.debug_bounds("home-tab").unwrap();
    assert!(home.size.width <= gpui::px(44.));
    cx.simulate_click(home.center(), Modifiers::none());
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().kind, TabKind::Home);
        assert_eq!(w.tabs().len(), 3);
    });

    // Ctrl+N goes through the app keybind matcher.
    cx.simulate_keystrokes("ctrl-n");
    workspace.read_with(cx, |w, _| assert_eq!(w.tabs().len(), 4));
}

#[gpui::test]
fn closing_the_last_tab_leaves_home(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 2, cx);
    for _ in 0..2 {
        workspace.update_in(cx, |w, window, cx| {
            let id = w.selected().unwrap().id;
            w.request_close(id, window, cx);
        });
        cx.run_until_parked();
    }
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 1);
        assert_eq!(w.tabs()[0].kind, TabKind::Home);
    });
}

#[gpui::test]
fn ctrl_tab_previews_then_commits_on_release(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 3, cx);
    let release = |cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ModifiersChangedEvent {
            modifiers: Modifiers::none(),
            capslock: Default::default(),
        })
    };
    cx.simulate_keystrokes("ctrl-tab");
    assert!(cx.debug_bounds("tab-switcher").is_some());
    assert_eq!(selected_work_index(&workspace, cx), 2);
    release(cx);
    assert_eq!(selected_work_index(&workspace, cx), 1);
    cx.simulate_keystrokes("ctrl-tab");
    release(cx);
    assert_eq!(selected_work_index(&workspace, cx), 2, "quick toggle");
    cx.simulate_keystrokes("ctrl-tab ctrl-tab escape");
    release(cx);
    assert_eq!(selected_work_index(&workspace, cx), 2, "cancel");
    cx.simulate_keystrokes("ctrl-shift-tab");
    release(cx);
    assert_eq!(selected_work_index(&workspace, cx), 0, "wraps backward");
}

#[gpui::test]
fn ctrl_9_selects_last(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 4, cx);
    cx.simulate_keystrokes("ctrl-1");
    assert_eq!(selected_work_index(&workspace, cx), 0);
    cx.simulate_keystrokes("ctrl-3");
    assert_eq!(selected_work_index(&workspace, cx), 2);
    cx.simulate_keystrokes("ctrl-9");
    assert_eq!(selected_work_index(&workspace, cx), 3);
    cx.simulate_keystrokes("ctrl-8");
    assert_eq!(
        selected_work_index(&workspace, cx),
        3,
        "no eighth tab: unchanged"
    );
}

#[gpui::test]
fn native_title_follows_the_selected_tab(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    assert_eq!(cx.window_title().as_deref(), Some("Home — Veil"));
    new_documents(&workspace, 1, cx);
    assert_eq!(cx.window_title().as_deref(), Some("Untitled — Veil"));
    let title = workspace.read_with(cx, |w, _| w.selected().unwrap().title_input.clone());
    title.update_in(cx, |input, window, cx| input.focus(window, cx));
    cx.simulate_input("Meeting notes");
    cx.run_until_parked();
    // The tab label changes immediately, the OS caption after typing pauses.
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().label(), "Meeting notes")
    });
    assert_eq!(cx.window_title().as_deref(), Some("Untitled — Veil"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(180));
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("Meeting notes — Veil"));
    // Switch away and back before a second caption delay expires.
    cx.simulate_input("!");
    cx.run_until_parked();
    new_documents(&workspace, 1, cx);
    assert_eq!(cx.window_title().as_deref(), Some("Untitled — Veil"));
    cx.simulate_keystrokes("ctrl-1");
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("Meeting notes! — Veil"));
}

#[gpui::test]
fn title_edit_updates_doc_title(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 1, cx);
    let title = workspace.read_with(cx, |w, _| w.selected().unwrap().title_input.clone());
    title.update_in(cx, |input, window, cx| input.focus(window, cx));
    cx.simulate_input("Meeting notes");
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        let tab = w.selected().unwrap();
        assert_eq!(tab.doc.title(), "Meeting notes");
        assert_eq!(tab.label(), "Meeting notes");
        assert!(tab.is_dirty(), "a titled new document has unsaved changes");
    });

    // Enter moves to the editor.
    cx.simulate_keystrokes("enter");
    let editor = workspace.read_with(cx, |w, _| w.selected().unwrap().editor.clone());
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused, "Enter in the title focuses the editor");
}

#[gpui::test]
fn toolbar_reflects_active_format(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 1, cx);
    let editor = workspace.read_with(cx, |w, _| w.selected().unwrap().editor.clone());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_input("hello");
    cx.simulate_keystrokes("ctrl-a ctrl-b");
    cx.run_until_parked();
    let state = workspace.read_with(cx, |w, cx| w.toolbar_state(cx).unwrap());
    assert_eq!(state.style, "Text");
    assert!(state.is_pressed("Bold"));
    assert!(!state.is_pressed("Italic"));

    // Clicking a toolbar button runs its command on the editor.
    let italic = cx.debug_bounds("toolbar-Italic").expect("italic button");
    cx.simulate_click(italic.center(), Modifiers::none());
    cx.simulate_keystrokes("ctrl-alt-1");
    cx.run_until_parked();
    let state = workspace.read_with(cx, |w, cx| w.toolbar_state(cx).unwrap());
    assert!(state.is_pressed("Italic"), "{state:?}");
    assert_eq!(state.style, "Heading 1");

    // Markdown view: nothing is shown as active.
    let markdown = cx
        .debug_bounds("editor-mode-markdown")
        .expect("mode switch");
    cx.simulate_click(markdown.center(), Modifiers::none());
    cx.run_until_parked();
    let state = workspace.read_with(cx, |w, cx| w.toolbar_state(cx).unwrap());
    assert!(
        !state.is_pressed("Bold") && state.style == "Text",
        "{state:?}"
    );
    assert!(state.markdown);
}

#[gpui::test]
fn rename_focuses_and_selects_the_title(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    new_documents(&workspace, 1, cx);
    let (id, editor, title) = workspace.read_with(cx, |w, _| {
        let tab = w.selected().unwrap();
        (tab.id, tab.editor.clone(), tab.title_input.clone())
    });
    title.update_in(cx, |input, window, cx| input.focus(window, cx));
    cx.simulate_input("Draft");
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    workspace.update_in(cx, |w, window, cx| w.rename(id, window, cx));
    // Typing replaces the selected title.
    cx.simulate_input("Final");
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().doc.title(), "Final")
    });
}

#[gpui::test]
fn rapid_links_all_delivered(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let links = [
        "veil://join/first".to_string(),
        "veil://join/second".to_string(),
    ];
    for link in &links {
        workspace.update_in(cx, |w, window, cx| {
            w.receive_launch(std::slice::from_ref(link), window, cx)
        });
    }
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| {
        assert_eq!(w.tabs().len(), 3);
        for (tab, link) in w.tabs().iter().skip(1).zip(links) {
            assert_eq!(tab.kind, TabKind::Join);
            assert!(tab.session.is_none());
            assert_eq!(tab.start.invitation.read(cx).value().as_ref(), link);
        }
    });
}

#[gpui::test]
fn forwarded_file_selects_existing_tab(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two words.MD");
    std::fs::write(&path, "hello").unwrap();
    let args = [path.to_str().unwrap().to_owned()];
    workspace.update_in(cx, |w, window, cx| {
        w.receive_launch(&args, window, cx);
        let id = w.selected().unwrap().id;
        assert_eq!(w.selected().unwrap().kind, TabKind::Document);
        w.new_document(window, cx);
        w.receive_launch(&args, window, cx);
        assert_eq!(w.tabs().len(), 3);
        assert_eq!(w.selected().unwrap().id, id);
    });
}
