//! Closing tabs and quitting with unsaved changes and live sessions.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use futures::{future::BoxFuture, FutureExt};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use veil_app::{
    app::AppDirs,
    files,
    sharing::{Session, SessionControl},
    workspace::{Choice, TabId, TabKind, Workspace, WorkspaceEvent},
};

fn open<'a>(
    dirs: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let dirs = AppDirs {
        config: dirs.path().join("config"),
        data: dirs.path().join("data"),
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

/// A new document titled `title` with some body text.
fn draft(workspace: &Entity<Workspace>, title: &str, cx: &mut VisualTestContext) -> TabId {
    let id = workspace.update_in(cx, |w, window, cx| w.new_document(window, cx));
    workspace.update_in(cx, |w, window, cx| {
        let tab = w.selected().unwrap();
        tab.doc.set_title(title);
        tab.doc.insert(0, "words", Default::default()).unwrap();
        w.refresh_title(id, window, cx);
    });
    cx.run_until_parked();
    id
}

fn prompt(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |w, _| w.prompt().map(|(title, _)| title.to_owned()))
}

fn answer(workspace: &Entity<Workspace>, choice: Choice, cx: &mut VisualTestContext) {
    workspace.update(cx, |w, cx| w.resolve_prompt(choice, cx));
    cx.run_until_parked();
}

#[derive(Default)]
struct FakeSession {
    closed: AtomicUsize,
}

impl SessionControl for FakeSession {
    fn close(&self) -> BoxFuture<'static, ()> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        async {}.boxed()
    }
}

fn attach(
    workspace: &Entity<Workspace>,
    id: TabId,
    hosted: bool,
    cx: &mut VisualTestContext,
) -> Arc<FakeSession> {
    let fake = Arc::new(FakeSession::default());
    let control: Arc<dyn SessionControl> = fake.clone();
    workspace.update(cx, |w, cx| {
        w.attach_session(id, Session::new(hosted, control), cx)
    });
    fake
}

/// Review Focus 1.
#[gpui::test]
fn quit_prompts_each_unsaved_tab_and_cancel_aborts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    workspace.update(cx, |w, cx| w.set_recovery(true, cx));
    let one = draft(&workspace, "One", cx);
    let saved = dir.path().join("two.md");
    std::fs::write(&saved, "# Two\n\nsaved\n").unwrap();
    workspace.update_in(cx, |w, window, cx| w.open_path(&saved, window, cx).unwrap());
    let three = draft(&workspace, "Three", cx);
    workspace.update(cx, |w, cx| w.persist(cx));
    let drafts = |dir: &tempfile::TempDir| {
        files::load_workspace(&dir.path().join("data"))
            .workspace
            .map(|w| w.tabs.iter().filter(|t| t.path.is_none()).count())
            .unwrap_or(0)
    };
    assert_eq!(drafts(&dir), 2);

    let resolved = Rc::new(Cell::new(false));
    let flag = resolved.clone();
    cx.update(|_, cx| {
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            if matches!(event, WorkspaceEvent::QuitResolved) {
                flag.set(true);
            }
        })
        .detach()
    });

    // Cancel on the second unsaved tab aborts the whole quit.
    workspace.update_in(cx, |w, window, cx| w.request_quit(window, cx));
    cx.run_until_parked();
    assert_eq!(
        prompt(&workspace, cx).as_deref(),
        Some("Save changes to One?")
    );
    assert_eq!(
        workspace.read_with(cx, |w, _| w.selected().unwrap().id),
        one
    );
    answer(&workspace, Choice::Discard, cx);
    assert_eq!(
        prompt(&workspace, cx).as_deref(),
        Some("Save changes to Three?")
    );
    assert_eq!(
        workspace.read_with(cx, |w, _| w.selected().unwrap().id),
        three
    );
    answer(&workspace, Choice::Cancel, cx);
    assert_eq!(prompt(&workspace, cx), None);
    assert!(!resolved.get());
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 4, "nothing closes before every choice");
        assert!(
            w.tabs()[1].is_dirty(),
            "a discard is not applied when quit is cancelled"
        );
    });

    // Discarding both quits, and leaves only saved files in recovery.
    workspace.update_in(cx, |w, window, cx| w.request_quit(window, cx));
    cx.run_until_parked();
    answer(&workspace, Choice::Discard, cx);
    assert_eq!(
        prompt(&workspace, cx).as_deref(),
        Some("Save changes to Three?")
    );
    answer(&workspace, Choice::Discard, cx);
    assert!(resolved.get());
    let stored = files::load_workspace(&dir.path().join("data"))
        .workspace
        .unwrap();
    assert_eq!(drafts(&dir), 0, "discarded drafts never return");
    assert_eq!(stored.tabs.len(), 1);
    assert!(!stored.tabs[0].dirty && stored.tabs[0].markdown.is_empty());
}

#[gpui::test]
fn save_choice_saves_before_closing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Notes\n\nold\n").unwrap();
    let id = workspace.update_in(cx, |w, window, cx| w.open_path(&path, window, cx).unwrap());
    workspace.read_with(cx, |w, _| {
        w.selected()
            .unwrap()
            .doc
            .insert(0, "new ", Default::default())
            .unwrap();
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
    cx.run_until_parked();
    assert_eq!(
        prompt(&workspace, cx).as_deref(),
        Some("Save changes to Notes?")
    );
    answer(&workspace, Choice::Save, cx);
    assert!(std::fs::read_to_string(&path).unwrap().contains("new old"));
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().kind, TabKind::Home)
    });
}

#[gpui::test]
fn close_clean_tab_no_prompt(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let path = dir.path().join("clean.md");
    std::fs::write(&path, "# Clean\n").unwrap();
    let id = workspace.update_in(cx, |w, window, cx| w.open_path(&path, window, cx).unwrap());
    workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
    cx.run_until_parked();
    assert_eq!(prompt(&workspace, cx), None);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 1);
        assert_eq!(w.tabs()[0].kind, TabKind::Home);
    });
}

#[gpui::test]
fn close_host_tab_stops_session(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let id = workspace.update_in(cx, |w, window, cx| w.new_document(window, cx));
    let session = attach(&workspace, id, true, cx);

    workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.prompt().map(|(t, m)| (t.to_owned(), m.to_owned()))),
        Some((
            "End this shared session?".into(),
            "Everyone connected to this document will be disconnected. Other tabs will stay connected."
                .into()
        ))
    );
    answer(&workspace, Choice::Cancel, cx);
    assert_eq!(session.closed.load(Ordering::SeqCst), 0);
    workspace.read_with(cx, |w, _| assert_eq!(w.tabs().len(), 2));

    workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
    cx.run_until_parked();
    answer(&workspace, Choice::Close, cx);
    assert_eq!(session.closed.load(Ordering::SeqCst), 1);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().kind, TabKind::Home)
    });
}

#[gpui::test]
fn leaving_a_guest_tab_closes_its_session(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let id = workspace.update_in(cx, |w, window, cx| w.new_document(window, cx));
    let session = attach(&workspace, id, false, cx);
    workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
    cx.run_until_parked();
    assert_eq!(
        prompt(&workspace, cx),
        None,
        "guests leave without a prompt"
    );
    assert_eq!(session.closed.load(Ordering::SeqCst), 1);
}

#[gpui::test]
fn dismissing_a_prompt_preserves_the_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let id = draft(&workspace, "Keep", cx);
    for escape in [true, false] {
        workspace.update_in(cx, |w, window, cx| w.request_close(id, window, cx));
        cx.run_until_parked();
        assert!(prompt(&workspace, cx).is_some());
        if escape {
            cx.simulate_keystrokes("escape");
        } else {
            cx.simulate_click(
                gpui::point(gpui::px(4.), gpui::px(4.)),
                gpui::Modifiers::none(),
            );
        }
        cx.run_until_parked();
        assert!(prompt(&workspace, cx).is_none());
        assert_eq!(
            workspace.read_with(cx, |w, _| w.selected().unwrap().doc.text()),
            "words\n"
        );
    }
}
