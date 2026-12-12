//! Closing the main window, the tray and quitting (1.x `lifecycle.rs`).

use std::{cell::Cell, rc::Rc};

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use veil_app::{
    app::MainWindow,
    lifecycle::{self, TrayCommand},
    overlay::Overlay,
    workspace::{Choice, Workspace, WorkspaceEvent},
};
use veil_platform::CloseBehavior;

struct Harness {
    workspace: Entity<Workspace>,
    overlay: Entity<Overlay>,
    quits: Rc<Cell<usize>>,
    _dir: tempfile::TempDir,
}

fn open(cx: &mut TestAppContext) -> (Harness, VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let dirs = veil_app::app::AppDirs {
        config: dir.path().to_owned(),
        data: dir.path().to_owned(),
    };
    cx.update(|cx| veil_app::app::init(veil_app::prefs::AppPrefs::default(), dirs, cx));
    let mut workspace = None;
    let main = cx.add_window(|window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    let workspace = workspace.unwrap();
    let quits = Rc::new(Cell::new(0));
    let overlay = cx.update(|cx| {
        cx.set_global(MainWindow {
            window: main.into(),
            workspace: workspace.downgrade(),
        });
        let counter = quits.clone();
        cx.subscribe(&workspace, move |_, event, _| {
            if matches!(event, WorkspaceEvent::QuitResolved) {
                counter.set(counter.get() + 1);
            }
        })
        .detach();
        Overlay::new(&workspace, cx)
    });
    let cx = VisualTestContext::from_window(main.into(), cx);
    cx.run_until_parked();
    (
        Harness {
            workspace,
            overlay,
            quits,
            _dir: dir,
        },
        cx,
    )
}

/// An unsaved document.
fn draft(h: &Harness, cx: &mut VisualTestContext) {
    let id = h
        .workspace
        .update_in(cx, |w, window, cx| w.new_document(window, cx));
    h.workspace.update_in(cx, |w, window, cx| {
        let tab = w.selected().unwrap();
        tab.doc.set_title("Notes");
        tab.doc.insert(0, "words", Default::default()).unwrap();
        w.refresh_title(id, window, cx);
    });
    cx.run_until_parked();
}

fn prompt(h: &Harness, cx: &mut VisualTestContext) -> Option<String> {
    h.workspace
        .read_with(cx, |w, _| w.prompt().map(|(title, _)| title.to_owned()))
}

#[gpui::test]
fn close_hides_to_tray_by_default(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    draft(&h, cx);
    h.overlay.read_with(cx, |o, _| {
        assert_eq!(o.settings().close_behavior, CloseBehavior::Tray)
    });
    let close = cx.update(lifecycle::should_close);
    cx.run_until_parked();
    assert!(!close, "the window stays, hidden");
    assert!(cx.update(|_, cx| lifecycle::main_hidden(cx)));
    assert_eq!(
        prompt(&h, cx),
        None,
        "nothing is asked: the document stays open"
    );
    assert_eq!(h.quits.get(), 0);
    // The tray brings it back.
    cx.update(|_, cx| lifecycle::tray_command(TrayCommand::ShowMain, cx));
    assert!(!cx.update(|_, cx| lifecycle::main_hidden(cx)));
}

#[gpui::test]
fn close_behavior_quit_runs_unsaved_flow(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    draft(&h, cx);
    h.overlay
        .update(cx, |o, cx| {
            o.update(|s| s.close_behavior = CloseBehavior::Quit, cx)
        })
        .unwrap();
    let close = cx.update(lifecycle::should_close);
    cx.run_until_parked();
    assert!(!close, "quitting waits for the unsaved-changes answer");
    assert!(
        prompt(&h, cx).is_some(),
        "the unsaved document is asked about"
    );
    h.workspace
        .update(cx, |w, cx| w.resolve_prompt(Choice::Discard, cx));
    cx.run_until_parked();
    assert_eq!(h.quits.get(), 1, "quits once resolved");
}

#[gpui::test]
fn tray_quit_cancel_keeps_running(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    draft(&h, cx);
    // Hidden in the tray, then Quit from the tray menu.
    cx.update(lifecycle::should_close);
    cx.run_until_parked();
    cx.update(|_, cx| lifecycle::tray_command(TrayCommand::Quit, cx));
    cx.run_until_parked();
    assert!(
        !cx.update(|_, cx| lifecycle::main_hidden(cx)),
        "the control panel shows to ask"
    );
    assert!(prompt(&h, cx).is_some());
    h.workspace
        .update(cx, |w, cx| w.resolve_prompt(Choice::Cancel, cx));
    cx.run_until_parked();
    assert_eq!(h.quits.get(), 0, "Cancel keeps Veil running");
    assert_eq!(prompt(&h, cx), None);
}

#[gpui::test]
fn shortcut_recovery_reopens_both_windows(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    h.overlay.update(&mut cx, |o, cx| o.set_visible(false, cx));
    cx.update(lifecycle::should_close);
    assert!(cx.update(|_, cx| lifecycle::main_hidden(cx)));
    cx.update(|_, cx| veil_app::shortcuts::restore_controls(cx));
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| lifecycle::main_hidden(cx)));
    assert!(h.overlay.read_with(&cx, |o, _| o.settings().visible));
}

#[gpui::test]
fn tray_opens_work_tabs_and_respects_settings(cx: &mut TestAppContext) {
    use veil_app::workspace::TabKind;
    let (h, _window) = open(cx);
    for (command, kind) in [
        (TrayCommand::NewDocument, TabKind::Document),
        (TrayCommand::Join, TabKind::Join),
    ] {
        cx.update(|cx| lifecycle::tray_command(command, cx));
        h.workspace
            .read_with(cx, |w, _| assert_eq!(w.selected().unwrap().kind, kind));
    }
    cx.update(|cx| lifecycle::tray_command(TrayCommand::Settings, cx));
    cx.update(|cx| lifecycle::tray_command(TrayCommand::NewDocument, cx));
    h.workspace.read_with(cx, |w, _| {
        assert!(w.settings().is_some());
        assert_eq!(w.tabs().len(), 3);
    });
}
