//! The overlay window: a second view on the selected tab's document.

use std::sync::Arc;

use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Focusable, TestAppContext, VisualTestContext,
};
use veil_app::{
    overlay::{Overlay, OverlayView},
    workspace::Workspace,
};

struct Harness {
    workspace: Entity<Workspace>,
    overlay: Entity<Overlay>,
    view: Entity<OverlayView>,
    overlay_window: AnyWindowHandle,
    dir: tempfile::TempDir,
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
    let overlay = cx.update(|cx| Overlay::new(&workspace, cx));
    let mut view = None;
    let (ws, ov) = (workspace.clone(), overlay.clone());
    let overlay_window = cx.add_window(|window, cx| {
        let v = cx.new(|cx| OverlayView::new(ov, ws, window, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, window, cx)
    });
    let main = VisualTestContext::from_window(main.into(), cx);
    main.run_until_parked();
    (
        Harness {
            workspace,
            overlay,
            view: view.unwrap(),
            overlay_window: overlay_window.into(),
            dir,
        },
        main,
    )
}

fn new_document(h: &Harness, cx: &mut VisualTestContext) {
    h.workspace
        .update_in(cx, |w, window, cx| w.new_document(window, cx));
    cx.run_until_parked();
}

/// The overlay shows the selected tab's own document.
fn assert_follows(h: &Harness, cx: &mut VisualTestContext) {
    let selected = h.workspace.read_with(cx, |w, _| {
        let tab = w.selected().unwrap();
        (tab.id, tab.doc.clone())
    });
    h.view.read_with(cx, |view, cx| {
        assert_eq!(view.tab(), Some(selected.0));
        let editor = view.editor().expect("a document tab has an overlay editor");
        assert!(Arc::ptr_eq(editor.read(cx).doc(), &selected.1));
    });
}

#[gpui::test]
fn overlay_follows_selected_tab(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    // Only a Home tab: the empty state.
    h.view
        .read_with(cx, |view, _| assert!(view.editor().is_none()));
    new_document(&h, cx);
    assert_follows(&h, cx);
    new_document(&h, cx);
    assert_follows(&h, cx);
    let first = h.workspace.read_with(cx, |w, _| w.tabs()[0].id);
    h.workspace.update(cx, |w, cx| w.select(first, cx));
    cx.run_until_parked();
    assert_follows(&h, cx);
}

#[gpui::test]
fn closing_selected_tab_rebinds_overlay(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    new_document(&h, cx);
    new_document(&h, cx);
    let closing = h.workspace.read_with(cx, |w, _| w.selected().unwrap().id);
    h.workspace
        .update_in(cx, |w, window, cx| w.request_close(closing, window, cx));
    cx.run_until_parked();
    assert_follows(&h, cx);
    // Closing the last document leaves Home: the overlay drops its editor.
    let last = h.workspace.read_with(cx, |w, _| w.selected().unwrap().id);
    h.workspace
        .update_in(cx, |w, window, cx| w.request_close(last, window, cx));
    cx.run_until_parked();
    h.view.read_with(cx, |view, _| {
        assert!(view.editor().is_none(), "no dangling document");
        assert_ne!(view.tab(), Some(last));
    });
}

#[gpui::test]
fn opacity_settings_apply(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    new_document(&h, cx);
    h.overlay
        .update(cx, |o, cx| {
            o.update(
                |s| {
                    s.opacity = 0.4;
                    s.text_opacity = 0.7;
                    s.font_size = 28;
                },
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    h.view.read_with(cx, |view, cx| {
        assert_eq!(view.background_opacity(cx), 0.4);
        let style = view.editor().unwrap().read(cx).style().clone();
        assert_eq!(style.text_opacity, 0.7);
        assert_eq!(style.font_size, gpui::px(28.));
    });
    // Saved on this device, in 1.x's file.
    let saved = veil_platform::overlay_settings::load(h.dir.path()).unwrap();
    assert_eq!(
        (saved.opacity, saved.text_opacity, saved.font_size),
        (0.4, 0.7, 28)
    );
    // Out-of-range values are refused and change nothing.
    let refused = h
        .overlay
        .update(cx, |o, cx| o.update(|s| s.opacity = 1.5, cx));
    assert!(refused.is_err());
    h.overlay
        .read_with(cx, |o, _| assert_eq!(o.settings().opacity, 0.4));
}

#[gpui::test]
fn edit_in_overlay_appears_in_main_editor(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    new_document(&h, cx);
    let (main_editor, doc) = h.workspace.read_with(cx, |w, _| {
        let tab = w.selected().unwrap();
        (tab.editor.clone(), tab.doc.clone())
    });
    // Type into the overlay's editor.
    let overlay_editor = h.view.read_with(cx, |v, _| v.editor().unwrap().clone());
    let mut ocx = VisualTestContext::from_window(h.overlay_window, cx);
    ocx.update(|window, cx| window.focus(&overlay_editor.focus_handle(cx), cx));
    ocx.simulate_input("from overlay");
    ocx.run_until_parked();
    assert!(doc.text().starts_with("from overlay"));
    // The main editor shows the same document.
    main_editor.read_with(cx, |e, _| assert!(Arc::ptr_eq(e.doc(), &doc)));

    // And the other way round.
    cx.update(|window, cx| window.focus(&main_editor.focus_handle(cx), cx));
    cx.simulate_input(" and main");
    cx.run_until_parked();
    overlay_editor.read_with(cx, |e, _| {
        let text = e.doc().text();
        assert!(
            text.contains("from overlay") && text.contains(" and main"),
            "{text:?}"
        );
    });
}
