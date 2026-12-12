//! Settings → Keybinds: recording, duplicates, reset and persistence in
//! `overlay.json`.

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use veil_app::{
    app::AppDirs,
    keybinds::{KeybindAction, Keybinds},
    settings::{Section, SettingsView},
    workspace::Workspace,
};

fn open<'a>(
    dir: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let dirs = AppDirs {
        config: dir.path().join("config"),
        data: dir.path().join("data"),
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

fn keybinds_page(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<SettingsView> {
    let view = workspace.update_in(cx, |w, window, cx| {
        w.open_settings(Section::Keybinds, window, cx)
    });
    cx.run_until_parked();
    view
}

/// Records `keys` as the new shortcut for `action`.
fn rebind(
    view: &Entity<SettingsView>,
    action: KeybindAction,
    keys: &str,
    cx: &mut VisualTestContext,
) {
    view.update_in(cx, |s, window, cx| s.record(action, window, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |s, _| s.recording()), Some(action));
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn bindings(cx: &mut VisualTestContext) -> Keybinds {
    cx.update(|_, cx| cx.global::<Keybinds>().clone())
}

fn saved(dir: &tempfile::TempDir) -> Option<serde_json::Value> {
    let bytes = std::fs::read(dir.path().join("config").join("overlay.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Review Focus 5.
#[gpui::test]
fn duplicate_rejected(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let view = keybinds_page(&workspace, cx);
    rebind(&view, KeybindAction::SaveDocument, "ctrl-n", cx);
    view.read_with(cx, |s, _| {
        assert_eq!(
            s.keybind_error(),
            Some("Ctrl+N is already assigned to New document.")
        );
        // Still listening: another key can be tried.
        assert_eq!(s.recording(), Some(KeybindAction::SaveDocument));
    });
    assert_eq!(bindings(cx), Keybinds::default());
    assert_eq!(saved(&dir), None, "nothing was written");
    // Escape cancels.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |s, _| s.recording()), None);
    assert!(workspace.read_with(cx, |w, _| w.settings().is_some()));
}

#[gpui::test]
fn reset_restores_defaults(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let view = keybinds_page(&workspace, cx);
    rebind(&view, KeybindAction::NewDocument, "alt-shift-n", cx);
    assert_eq!(bindings(cx).new_document, "Alt+Shift+N");
    assert_eq!(
        view.read_with(cx, |s, _| s.keybind_status().to_owned()),
        "Keybinds saved."
    );
    assert_eq!(
        saved(&dir).unwrap()["keybinds"]["newDocument"],
        "Alt+Shift+N"
    );

    view.update(cx, |s, cx| s.reset_keybind(KeybindAction::NewDocument, cx));
    assert_eq!(bindings(cx).new_document, "Ctrl+N");
    assert_eq!(saved(&dir).unwrap()["keybinds"]["newDocument"], "Ctrl+N");

    rebind(&view, KeybindAction::CloseDocument, "ctrl-shift-w", cx);
    rebind(&view, KeybindAction::OpenDocument, "ctrl-f2", cx);
    assert_ne!(bindings(cx), Keybinds::default());
    view.update(cx, |s, cx| s.reset_all_keybinds(cx));
    assert_eq!(bindings(cx), Keybinds::default());
    let file: Keybinds = serde_json::from_value(saved(&dir).unwrap()["keybinds"].clone()).unwrap();
    assert_eq!(file, Keybinds::default());
}

#[gpui::test]
fn rebind_takes_effect_without_restart(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let view = keybinds_page(&workspace, cx);
    rebind(&view, KeybindAction::NewDocument, "alt-shift-n", cx);
    workspace.update_in(cx, |w, window, cx| w.close_settings(window, cx));
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext| workspace.read_with(cx, |w, _| w.tabs().len());
    let before = count(cx);

    cx.simulate_keystrokes("alt-shift-n");
    cx.run_until_parked();
    // The blank Home tab is replaced, so look at the kind, then the count.
    assert!(workspace.read_with(cx, |w, _| {
        w.selected().unwrap().kind == veil_app::workspace::TabKind::Document
    }));
    let after_new = count(cx);
    assert_eq!(after_new, before);

    // The old shortcut no longer opens a tab.
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    assert_eq!(count(cx), after_new);
    cx.simulate_keystrokes("alt-shift-n");
    cx.run_until_parked();
    assert_eq!(count(cx), after_new + 1);
}

#[gpui::test]
fn existing_1x_overlay_json_keybinds_load(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    // As 1.x writes it: overlay settings plus customised keybinds.
    let original = r#"{"version":1,"visible":false,"opacity":0.85,"clickThrough":false,"x":100,"y":80,"width":420,"height":360,"closeBehavior":"tray","formatting":"toolbar","keybinds":{"newDocument":"Alt+Shift+N","openDocument":"Ctrl+O","saveDocument":"Ctrl+S","saveDocumentAs":"Ctrl+Shift+S","joinDocument":"Ctrl+Alt+J","copyInvite":"Ctrl+Shift+C","closeDocument":"Ctrl+W","recoverControls":"Ctrl+Alt+R","toggleOverlay":"Ctrl+Alt+Shift+V"}}"#;
    std::fs::write(config.join("overlay.json"), original).unwrap();
    let (workspace, cx) = open(&dir, cx);
    let loaded = bindings(cx);
    assert_eq!(loaded.new_document, "Alt+Shift+N");
    assert_eq!(loaded.join_document, "Ctrl+Alt+J");
    assert_eq!(loaded.recover_controls, "Ctrl+Alt+R");
    assert_eq!(loaded.save_document, "Ctrl+S");

    // The loaded binding works.
    cx.simulate_keystrokes("alt-shift-n");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| {
        w.selected().unwrap().kind == veil_app::workspace::TabKind::Document
    }));

    // Saving changes only `keybinds`; every 1.x field stays.
    let view = keybinds_page(&workspace, cx);
    rebind(&view, KeybindAction::CopyInvite, "ctrl-alt-shift-c", cx);
    let mut expected: serde_json::Value = serde_json::from_str(original).unwrap();
    expected["keybinds"]["copyInvite"] = "Ctrl+Alt+Shift+C".into();
    assert_eq!(saved(&dir).unwrap(), expected);
}
