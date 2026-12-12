//! Opening, saving and recovering Markdown files through the workspace.

use std::path::Path;

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use veil_app::{
    app::AppDirs,
    files::{self, RecoveryTab, RecoveryWorkspace},
    workspace::{Choice, TabKind, Workspace},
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

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

#[gpui::test]
fn opening_a_file_titles_the_tab_from_its_heading_or_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let notes = dir.path().join("weekly notes.md");
    write(&notes, "Body only\n");
    workspace.update_in(cx, |w, window, cx| w.open_path(&notes, window, cx).unwrap());
    workspace.read_with(cx, |w, cx| {
        assert_eq!(w.tabs().len(), 2, "keeps the pinned Home tab");
        let tab = w.selected().unwrap();
        assert_eq!(tab.kind, TabKind::Document);
        assert_eq!(tab.label(), "weekly notes");
        assert_eq!(tab.title_input.read(cx).value().as_ref(), "weekly notes");
        assert!(!tab.is_dirty(), "a freshly opened file is saved");
    });
}

#[gpui::test]
fn home_reopens_the_latest_file_and_clears_only_shortcuts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let path = dir.path().join("notes.md");
    let other = dir.path().join("other.md");
    write(&path, "# Notes");
    write(&other, "# Other");
    let latest = workspace.update_in(cx, |w, window, cx| {
        w.open_path(&path, window, cx).unwrap();
        w.open_path(&other, window, cx).unwrap();
        w.open_path(&path, window, cx).unwrap()
    });
    let click = |name: &'static str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(name).unwrap();
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click("home-tab", cx);
    assert!(cx.debug_bounds("recent-file-1").is_some());
    assert!(cx.debug_bounds("recent-file-2").is_none());
    click("recent-file-0", cx);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.selected().unwrap().id, latest);
        assert_eq!(w.tabs().len(), 3);
    });
    click("home-tab", cx);
    click("clear-recent", cx);
    assert!(cx.debug_bounds("recent-file-0").is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "# Notes");
    assert!(other.exists());
}

#[gpui::test]
fn reopen_selects_existing_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let path = dir.path().join("a.md");
    write(&path, "# A\n\ntext\n");
    let first = workspace.update_in(cx, |w, window, cx| w.open_path(&path, window, cx).unwrap());
    workspace.update_in(cx, |w, window, cx| {
        w.new_document(window, cx);
    });
    // Another spelling of the same file.
    let again = dir.path().join(".").join("A.MD");
    let second = workspace.update_in(cx, |w, window, cx| w.open_path(&again, window, cx).unwrap());
    assert_eq!(first, second);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.tabs().len(), 3);
        assert_eq!(w.selected().unwrap().id, first);
    });
}

#[gpui::test]
fn save_detects_external_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let path = dir.path().join("shared.md");
    write(&path, "# Shared\n\noriginal\n");
    let id = workspace.update_in(cx, |w, window, cx| w.open_path(&path, window, cx).unwrap());
    workspace.read_with(cx, |w, _| {
        let doc = &w.selected().unwrap().doc;
        doc.insert(0, "mine ", Default::default()).unwrap();
    });
    write(&path, "# Shared\n\nsomeone else's edit\n");

    workspace.update_in(cx, |w, window, cx| w.save(id, false, window, cx));
    cx.run_until_parked();
    let prompt = workspace.read_with(cx, |w, _| {
        w.prompt().map(|p| (p.0.to_owned(), p.1.to_owned()))
    });
    assert_eq!(
        prompt,
        Some((
            "File changed outside Veil".into(),
            "Overwrite the external changes, or save your document to another file?".into()
        ))
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# Shared\n\nsomeone else's edit\n",
        "nothing is written before the choice"
    );

    workspace.update(cx, |w, cx| w.resolve_prompt(Choice::Overwrite, cx));
    cx.run_until_parked();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("mine original"), "{saved}");
    workspace.read_with(cx, |w, _| {
        assert!(w.prompt().is_none());
        assert!(!w.selected().unwrap().is_dirty());
    });

    // Saving again without outside changes writes directly.
    workspace.read_with(cx, |w, _| {
        w.selected()
            .unwrap()
            .doc
            .insert(0, "again ", Default::default())
            .unwrap();
    });
    workspace.update_in(cx, |w, window, cx| w.save(id, false, window, cx));
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.prompt().is_none()));
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("again mine"));
}

#[gpui::test]
fn rejects_non_utf8_and_over_16_mib(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir, cx);
    let latin1 = dir.path().join("latin1.md");
    std::fs::write(&latin1, [0x63, 0x61, 0x66, 0xe9]).unwrap();
    let big = dir.path().join("big.md");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(files::LIMIT + 1)
        .unwrap();
    for (path, message) in [
        (
            &latin1,
            "This file is not UTF-8 Markdown. Convert its encoding before opening it.",
        ),
        (&big, "The file exceeds Veil's 16 MiB document limit."),
    ] {
        let result = workspace.update_in(cx, |w, window, cx| w.open_path(path, window, cx));
        assert_eq!(result.map_err(|e| e.to_string()), Err(message.to_owned()));
        workspace.read_with(cx, |w, _| {
            assert_eq!(w.error(), Some(message));
            assert_eq!(w.tabs().len(), 1);
            assert_eq!(
                w.tabs()[0].kind,
                TabKind::Home,
                "no tab for a rejected file"
            );
        });
    }
}

#[gpui::test]
fn recovery_restores_saved_and_draft_without_session(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let saved = dir.path().join("saved.md");
    write(&saved, "# Saved\n\nfrom disk\n");
    let recovery = RecoveryWorkspace {
        tabs: vec![
            RecoveryTab {
                id: "saved".into(),
                path: Some(saved.to_string_lossy().into_owned()),
                markdown: "# Saved\n\nstale copy\n".into(),
                dirty: false,
                baseline: None,
            },
            RecoveryTab {
                id: "draft".into(),
                path: None,
                markdown: "# Draft\n\nunsaved words\n".into(),
                dirty: true,
                baseline: None,
            },
        ],
        active_id: "draft".into(),
    };
    files::store_workspace(&data, true, Some(&recovery)).unwrap();

    let (workspace, cx) = open(&dir, cx);
    workspace.update_in(cx, |w, window, cx| w.restore(window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert!(w.recovery_enabled());
        let tabs = &w.tabs()[1..];
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].label(), "Saved");
        assert!(
            veil_doc::save_markdown(&tabs[0].doc).contains("from disk"),
            "saved files come from disk"
        );
        assert!(!tabs[0].is_dirty());
        assert_eq!(tabs[1].label(), "Draft");
        assert!(tabs[1].is_dirty(), "a draft stays unsaved");
        assert!(tabs.iter().all(|t| t.session.is_none()), "never sessions");
        assert_eq!(w.selected().unwrap().id, tabs[1].id);
    });

    // Edits are written back after a short delay.
    workspace.read_with(cx, |w, _| {
        w.tabs()[2]
            .doc
            .insert(0, "more ", Default::default())
            .unwrap();
    });
    workspace.update(cx, |_, cx| cx.notify());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let stored = files::load_workspace(&data).workspace.unwrap();
    assert!(
        stored
            .tabs
            .iter()
            .any(|t| t.markdown.contains("more unsaved")),
        "{stored:?}"
    );
}
