//! The Settings dialog: appearance, recovery and hosting.

use std::sync::{Arc, Mutex};

use futures::{future::BoxFuture, FutureExt};
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use veil_app::{
    app::{AppDirs, Prefs},
    hosting::{Hosting, HostingBackend, SavedHosting},
    prefs::ThemeChoice,
    settings::{HostingMode, Section, SettingsView},
    theme::Theme,
    workspace::Workspace,
};

const OFFICIAL: &str = "https://veil.example";
/// Stands in for an operator-issued credential; never a real one.
const SECRET: &str = "test-credential-not-real-0123456789";

#[derive(Default)]
struct FakeHosting {
    configured: Mutex<Vec<(String, Option<String>)>>,
    forgotten: Mutex<Vec<String>>,
}

impl HostingBackend for FakeHosting {
    /// What the last save stored, like `networking.json`.
    fn load(&self) -> SavedHosting {
        let last = self.configured.lock().unwrap().last().cloned();
        SavedHosting {
            server: last.as_ref().map(|(s, _)| s.clone()).unwrap_or_default(),
            official: OFFICIAL.into(),
            credential: last.is_some_and(|(_, c)| c.is_some()),
        }
    }
    fn test(&self, _: String, _: Option<String>) -> BoxFuture<'static, Result<(), String>> {
        async { Ok(()) }.boxed()
    }
    fn configure(
        &self,
        server: String,
        credential: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        self.configured
            .lock()
            .unwrap()
            .push((server.clone(), credential));
        async move { Ok(server) }.boxed()
    }
    fn forget(&self, server: String) -> BoxFuture<'static, Result<(), String>> {
        self.forgotten.lock().unwrap().push(server);
        async { Ok(()) }.boxed()
    }
}

fn open<'a>(
    dir: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    Arc<FakeHosting>,
    &'a mut VisualTestContext,
) {
    let dirs = AppDirs {
        config: dir.path().join("config"),
        data: dir.path().join("data"),
    };
    let fake = Arc::new(FakeHosting::default());
    let backend: Arc<dyn HostingBackend> = fake.clone();
    cx.update(|cx| {
        veil_app::app::init(veil_app::prefs::AppPrefs::default(), dirs, cx);
        cx.set_global(Hosting(backend));
    });
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    cx.run_until_parked();
    (workspace.unwrap(), fake, cx)
}

fn settings(
    workspace: &Entity<Workspace>,
    section: Section,
    cx: &mut VisualTestContext,
) -> Entity<SettingsView> {
    let view = workspace.update_in(cx, |w, window, cx| w.open_settings(section, window, cx));
    cx.run_until_parked();
    view
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on screen"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Scrolls the Settings page to its end, as a person would to reach Save.
fn scroll_to_end(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    let bounds = cx.debug_bounds("settings-content").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn hosting_save_stores_credential_without_exposing_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, fake, cx) = open(&dir, cx);
    let view = settings(&workspace, Section::Sharing, cx);
    click("hosting-custom", cx);
    view.update_in(cx, |s, window, cx| {
        assert_eq!(s.hosting_mode(), HostingMode::Custom);
        s.hosting.server.update(cx, |i, cx| {
            i.set_value("https://signal.example.com", window, cx)
        });
        s.hosting
            .credential
            .update(cx, |i, cx| i.set_value(SECRET, window, cx));
    });
    scroll_to_end(cx);
    click("hosting-save", cx);

    assert_eq!(
        *fake.configured.lock().unwrap(),
        [(
            "https://signal.example.com".to_owned(),
            Some(SECRET.to_owned())
        )]
    );
    view.read_with(cx, |s, cx| {
        assert_eq!(s.hosting.credential.read(cx).value().as_ref(), "");
        assert_eq!(s.hosting_status(), "");
        assert_eq!(s.saved_server(), "https://signal.example.com");
    });
    assert_eq!(
        workspace.read_with(cx, |w, _| w.notice().map(str::to_owned)),
        Some("Hosting settings saved on this device.".into())
    );

    // A credential typed but not saved is dropped when Settings closes.
    view.update_in(cx, |s, window, cx| {
        s.hosting
            .credential
            .update(cx, |i, cx| i.set_value(SECRET, window, cx));
    });
    workspace.update_in(cx, |w, window, cx| w.close_settings(window, cx));
    let view = settings(&workspace, Section::Sharing, cx);
    view.read_with(cx, |s, cx| {
        assert_eq!(s.hosting.credential.read(cx).value().as_ref(), "");
        assert_eq!(s.hosting_mode(), HostingMode::Custom, "the saved choice");
    });

    // Public servers never keep a credential saved for the official address.
    click("hosting-public", cx);
    scroll_to_end(cx);
    click("hosting-save", cx);
    assert_eq!(*fake.forgotten.lock().unwrap(), [OFFICIAL.to_owned()]);
    assert_eq!(
        fake.configured.lock().unwrap().last(),
        Some(&(OFFICIAL.to_owned(), None))
    );
}

#[gpui::test]
fn theme_switch_applies_immediately(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    settings(&workspace, Section::General, cx);
    let widget_background = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| gpui_component::Theme::global(cx).colors.background)
    };

    click("theme-dark", cx);
    let dark = cx.update(|_, cx| cx.global::<Theme>().clone());
    assert!(dark.dark);
    assert_eq!(widget_background(cx), dark.bg, "gpui-component follows");

    click("theme-light", cx);
    let light = cx.update(|_, cx| cx.global::<Theme>().clone());
    assert!(!light.dark);
    assert_eq!(widget_background(cx), light.bg);
    assert_ne!(light.bg, dark.bg);
    assert_eq!(
        cx.update(|_, cx| cx.global::<Prefs>().0.theme),
        ThemeChoice::Light
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("config").join("app.json")).unwrap())
            .unwrap();
    assert_eq!(
        saved["theme"], "light",
        "saved to the temporary config folder"
    );
}

#[gpui::test]
fn accent_custom_validates_hex(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    let view = settings(&workspace, Section::General, cx);
    view.update_in(cx, |s, window, cx| {
        assert_eq!(s.set_accent("#12ABEF", window, cx), Ok(()));
    });
    let accent =
        |cx: &mut VisualTestContext| cx.update(|_, cx| cx.global::<Prefs>().0.accent.clone());
    assert_eq!(accent(cx).as_deref(), Some("#12abef"));
    let (dark, theme_accent) = cx.update(|_, cx| {
        let theme = cx.global::<Theme>();
        (theme.dark, theme.accent)
    });
    assert_eq!(
        theme_accent,
        Theme::new(dark, Some("#12abef"), None).accent,
        "the theme uses the new accent"
    );

    for bad in ["#12ab", "12abef", "#12abeg", "red", "javascript:alert(1)"] {
        view.update_in(cx, |s, window, cx| {
            assert_eq!(
                s.set_accent(bad, window, cx),
                Err("Enter a color like #0f62d6."),
                "{bad}"
            );
        });
        assert_eq!(accent(cx).as_deref(), Some("#12abef"), "unchanged by {bad}");
    }
}

#[gpui::test]
fn recovery_switch_turns_recovery_on(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    settings(&workspace, Section::General, cx);
    assert!(!workspace.read_with(cx, |w, _| w.recovery_enabled()));
    // The appearance controls above Documents can push the switch below
    // the viewport. Bring it into view before dispatching a real click.
    let content = cx.debug_bounds("settings-content").unwrap();
    let toggle = cx.debug_bounds("restore-tabs").unwrap();
    if toggle.bottom() > content.bottom() {
        cx.simulate_event(gpui::ScrollEvent {
            position: content.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(
                gpui::px(0.),
                content.center().y - toggle.center().y,
            )),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    click("restore-tabs", cx);
    assert!(workspace.read_with(cx, |w, _| w.recovery_enabled()));
    assert!(
        veil_app::files::load_workspace(&dir.path().join("data")).enabled,
        "the choice is written first"
    );
}

#[gpui::test]
fn settings_dismissal(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    let is_open =
        |cx: &mut VisualTestContext| workspace.read_with(cx, |w, _| w.settings().is_some());
    settings(&workspace, Section::General, cx);
    click("settings-close", cx);
    assert!(!is_open(cx));
    settings(&workspace, Section::General, cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!is_open(cx));
    settings(&workspace, Section::General, cx);
    let card = cx.debug_bounds("settings-card").unwrap();
    cx.simulate_click(
        gpui::point(card.center().x, card.top() + gpui::px(10.)),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(is_open(cx));
    cx.simulate_click(gpui::point(gpui::px(4.), gpui::px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(cx));
}

#[gpui::test]
fn text_opacity_previews_until_release(cx: &mut TestAppContext) {
    use gpui::MouseButton::Left;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    let overlay = cx.update(|_, cx| veil_app::overlay::Overlay::new(&workspace, cx));
    settings(&workspace, Section::Overlay, cx);
    let config = dir.path().join("config");
    let bounds = cx.debug_bounds("overlay-text-opacity").unwrap();
    let at = |ratio: f32| gpui::point(bounds.left() + bounds.size.width * ratio, bounds.center().y);
    let opacity =
        |cx: &mut VisualTestContext| overlay.read_with(cx, |o, _| o.settings().text_opacity);
    cx.simulate_mouse_down(at(0.6), Left, Modifiers::none());
    cx.run_until_parked();
    let first = opacity(cx);
    assert!(first < 1., "{bounds:?}");
    // Cross GPUI's drag threshold before the first drag move.
    cx.simulate_mouse_move(at(0.55), Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(at(0.3), Left, Modifiers::none());
    cx.run_until_parked();
    let last = opacity(cx);
    assert!(last < first, "{first} -> {last}");
    assert!(!config.join("overlay.json").exists());
    cx.simulate_mouse_up(at(0.3), Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        veil_platform::overlay_settings::load(&config)
            .unwrap()
            .text_opacity,
        last
    );
}

#[gpui::test]
fn about_is_available_without_the_updater(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    settings(&workspace, Section::Updates, cx);
    assert!(cx.debug_bounds("about-veil").is_some());
}

#[gpui::test]
fn accent_button_stays_inside_row_and_toggles_palette(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    let view = settings(&workspace, Section::General, cx);
    view.update_in(cx, |s, window, cx| {
        s.set_accent("#e81123", window, cx).unwrap()
    });
    cx.run_until_parked();
    let header = cx.debug_bounds("accent-header").unwrap();
    let closed = cx.debug_bounds("accent-disclosure").unwrap();
    assert!(closed.right() <= header.right() - gpui::px(15.));
    click("accent-disclosure", cx);
    assert!(cx.debug_bounds("accent-grid").is_some());
    let expanded = cx.debug_bounds("accent-disclosure").unwrap();
    assert_eq!(expanded.size, closed.size);
    assert_eq!(expanded.left(), closed.left());
    click("accent-disclosure", cx);
    assert!(cx.debug_bounds("accent-grid").is_none());
}

#[gpui::test]
fn clicking_away_leaves_the_name_field(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, _, cx) = open(&dir, cx);
    let view = settings(&workspace, Section::General, cx);
    let editing =
        |cx: &mut VisualTestContext| view.update_in(cx, |s, window, cx| s.editing_name(window, cx));

    click("settings-name", cx);
    assert!(editing(cx), "clicking the field puts the caret in it");

    // Empty space in the card, beside the Settings heading.
    let card = cx.debug_bounds("settings-card").unwrap();
    cx.simulate_click(
        card.origin + gpui::point(gpui::px(320.), gpui::px(30.)),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(!editing(cx), "clicking elsewhere leaves the field");
}
