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
        OverlayView::root(v, window, cx)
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
    let first = h.workspace.read_with(cx, |w, _| w.tabs()[1].id);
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
fn editor_title_bar_toggles_overlay_without_opening_settings(cx: &mut TestAppContext) {
    let (h, mut main) = open(cx);
    assert!(main.debug_bounds("document-overlay-toggle").is_none());
    new_document(&h, &mut main);
    let initial = h.overlay.read_with(&main, |o, _| o.settings().visible);
    for expected in [!initial, initial] {
        let button = main.debug_bounds("document-overlay-toggle").unwrap();
        main.simulate_click(button.center(), gpui::Modifiers::none());
        main.run_until_parked();
        assert_eq!(
            h.overlay.read_with(&main, |o, _| o.settings().visible),
            expected
        );
        assert!(h.workspace.read_with(&main, |w, _| w.settings().is_none()));
    }
}

#[gpui::test]
fn window_opacity_controls_the_painted_backdrop(cx: &mut TestAppContext) {
    let (h, mut main) = open(cx);
    new_document(&h, &mut main);
    let mut overlay = VisualTestContext::from_window(h.overlay_window, &main);
    for opacity in [0.0, 0.4, 1.0] {
        h.overlay
            .update(&mut main, |o, cx| {
                o.update(
                    |s| {
                        s.opacity = opacity;
                        s.text_opacity = 0.75;
                    },
                    cx,
                )
            })
            .unwrap();
        overlay.run_until_parked();
        let center = overlay.debug_bounds("overlay-surface").unwrap().center();
        let alpha = overlay.update(|window, _| {
            // Composite the fills at an empty point in the document. An
            // opaque root would make this 1 even with the slider at zero.
            let point = center.scale(window.scale_factor());
            window
                .painted_quads()
                .iter()
                .filter(|q| q.bounds.contains(&point) && q.content_mask.bounds.contains(&point))
                .filter_map(|q| q.background.as_solid())
                .fold(0.0_f32, |alpha, color| color.a + alpha * (1. - color.a))
        });
        assert!(
            (alpha - opacity as f32).abs() < 0.001,
            "opacity {opacity}, painted {alpha}"
        );
        h.view.read_with(&overlay, |view, cx| {
            assert_eq!(view.editor().unwrap().read(cx).style().text_opacity, 0.75);
        });
    }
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

#[gpui::test]
fn click_through_refused_without_recovery(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    // The recovery shortcut could not be registered (taken by another app).
    h.overlay.update(cx, |o, cx| {
        o.set_shortcuts(
            false,
            true,
            Some(
                veil_app::shortcuts::warning("Ctrl+Alt+V", "Ctrl+Alt+Shift+V", false, true)
                    .unwrap(),
            ),
            cx,
        )
    });
    let refused = h
        .overlay
        .update(cx, |o, cx| o.update(|s| s.click_through = true, cx));
    assert_eq!(
        refused.unwrap_err().as_ref(),
        "Click-through requires an available recovery shortcut."
    );
    h.overlay.read_with(cx, |o, _| {
        assert!(!o.settings().click_through);
        assert_eq!(
            o.warning().unwrap().as_ref(),
            "Global shortcut unavailable: Ctrl+Alt+V. Change it in Settings > Keybinds or use the tray to restore controls. Click-through is disabled."
        );
    });
    assert!(
        !veil_platform::overlay_settings::load(h.dir.path())
            .unwrap()
            .click_through
    );
}

#[gpui::test]
fn restore_controls_turns_off_click_through(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    h.overlay
        .update(cx, |o, cx| o.set_shortcuts(true, true, None, cx));
    h.overlay
        .update(cx, |o, cx| o.update(|s| s.click_through = true, cx))
        .unwrap();
    h.overlay.read_with(cx, |o, _| {
        assert!(o.settings().click_through && !o.interactive())
    });
    h.overlay.update(cx, |o, cx| o.restore_controls(cx));
    h.overlay.read_with(cx, |o, _| {
        assert!(!o.settings().click_through);
        assert!(o.settings().visible && o.interactive());
    });
    let saved = veil_platform::overlay_settings::load(h.dir.path()).unwrap();
    assert!(!saved.click_through && saved.visible);

    // Losing the recovery shortcut later turns click-through off too.
    h.overlay
        .update(cx, |o, cx| o.update(|s| s.click_through = true, cx))
        .unwrap();
    h.overlay
        .update(cx, |o, cx| o.set_shortcuts(false, true, None, cx));
    h.overlay
        .read_with(cx, |o, _| assert!(!o.settings().click_through));
}

#[gpui::test]
fn dismiss_visibility_menu(cx: &mut TestAppContext) {
    let (h, mut main) = open(cx);
    h.overlay.update(&mut main, |o, cx| o.set_visible(true, cx));
    let mut cx = VisualTestContext::from_window(h.overlay_window, &main);
    cx.run_until_parked();
    let center = cx.debug_bounds("overlay-surface").unwrap().center();
    for escape in [true, false] {
        cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("overlay-visibility-toggle").is_some());
        if escape {
            cx.simulate_keystrokes("escape");
        } else {
            cx.simulate_click(
                center - gpui::point(gpui::px(60.), gpui::px(60.)),
                gpui::Modifiers::none(),
            );
        }
        cx.run_until_parked();
        assert!(cx.debug_bounds("overlay-visibility-toggle").is_none());
        assert!(h.overlay.read_with(&cx, |o, _| o.settings().visible));
    }
}

#[gpui::test]
fn overlay_formatting_follows_preference_and_selection(cx: &mut TestAppContext) {
    use veil_platform::overlay_settings::Formatting;
    let (h, mut main) = open(cx);
    new_document(&h, &mut main);
    h.overlay.update(&mut main, |o, cx| o.set_visible(true, cx));
    let mut cx = VisualTestContext::from_window(h.overlay_window, &main);
    cx.run_until_parked();
    // No toolbar row, even with the old default (Toolbar) saved.
    assert!(cx.debug_bounds("toolbar-Bold").is_none());
    let editor = h
        .view
        .read_with(&cx, |view, _| view.editor().unwrap().clone());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_input("select me");
    cx.simulate_keystrokes("ctrl-a");
    cx.run_until_parked();
    assert!(cx.debug_bounds("selection-toolbar").is_none());
    assert!(cx.debug_bounds("overlay-visibility-toggle").is_some());
    assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("overlay-visibility-toggle").is_none());
    cx.simulate_keystrokes("left ctrl-a");
    cx.run_until_parked();
    assert!(cx.debug_bounds("overlay-visibility-toggle").is_some());
    h.overlay
        .update(&mut cx, |o, cx| {
            o.update(|s| s.formatting = Formatting::None, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("overlay-visibility-toggle").is_none());
    cx.simulate_keystrokes("left ctrl-a");
    cx.run_until_parked();
    assert!(cx.debug_bounds("overlay-visibility-toggle").is_none());
}

/// A selected document long enough to scroll, the main editor focused.
fn long_document(h: &Harness, cx: &mut VisualTestContext) {
    new_document(h, cx);
    let doc = h
        .workspace
        .read_with(cx, |w, _| w.selected().unwrap().doc.clone());
    let markdown: String = (0..300).map(|i| format!("line {i}\n\n")).collect();
    veil_doc::load_markdown(&doc, &markdown, "t.md");
    h.workspace.update_in(cx, |w, window, cx| {
        let handle = w.selected().unwrap().editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
}

fn overlay_scroll(h: &Harness, cx: &mut VisualTestContext) -> gpui::Pixels {
    // Paint the overlay so a pending reveal is applied.
    cx.update_window(h.overlay_window, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
    h.view
        .read_with(cx, |view, cx| view.editor().unwrap().read(cx).scroll_top())
}

#[gpui::test]
fn landing_on_a_match_scrolls_the_overlay(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    long_document(&h, cx);
    assert_eq!(overlay_scroll(&h, cx), gpui::px(0.));
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("line 250");
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(overlay_scroll(&h, cx) > gpui::px(0.));
}

#[gpui::test]
fn stepping_does_not_scroll_the_overlay(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    long_document(&h, cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("line 2");
    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    assert_eq!(overlay_scroll(&h, cx), gpui::px(0.));
}

#[gpui::test]
fn overlay_skips_reveal_in_other_mode(cx: &mut TestAppContext) {
    let (h, mut cx) = open(cx);
    let cx = &mut cx;
    long_document(&h, cx);
    h.view.update(cx, |view, cx| {
        let editor = view.editor().unwrap().clone();
        editor.update(cx, |e, cx| {
            e.set_mode(veil_editor::EditorMode::Markdown, cx)
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_input("line 250");
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert_eq!(overlay_scroll(&h, cx), gpui::px(0.));
}
