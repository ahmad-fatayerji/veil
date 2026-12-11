//! Application bootstrap: theme, the main window and its root view.

use gpui::{
    px, size, App, AppContext, Bounds, WindowAppearance, WindowBounds, WindowDecorations,
    WindowOptions,
};
use gpui_component::{Root, TitleBar};

use crate::{
    keybinds::Keybinds,
    prefs::{AppPrefs, ThemeChoice},
    theme::{self, Theme},
    workspace::Workspace,
};

/// Prefs as loaded at startup, kept for theme resolution.
pub struct Prefs(pub AppPrefs);
impl gpui::Global for Prefs {}

/// Resolves the theme choice against the system appearance and installs it.
pub fn apply_theme(appearance: WindowAppearance, cx: &mut App) {
    let prefs = &cx.global::<Prefs>().0;
    let dark = match prefs.theme {
        ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
        ThemeChoice::System => matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    let palette = theme::system_palette();
    Theme::new(dark, prefs.accent.as_deref(), palette.as_deref()).install(cx);
}

pub fn init(prefs: AppPrefs, cx: &mut App) {
    gpui_component::init(cx);
    veil_editor::init(cx);
    cx.set_global(Prefs(prefs));
    cx.set_global(Keybinds::default());
    apply_theme(cx.window_appearance(), cx);
}

/// Opens the main window; the task resolves once it exists.
pub fn open_main_window(cx: &mut App) -> gpui::Task<gpui::Result<gpui::WindowHandle<Root>>> {
    let bounds = Bounds::centered(None, size(px(1180.), px(860.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(480.), px(600.))),
        window_decorations: Some(WindowDecorations::Client),
        ..TitleBar::window_options()
    };
    cx.open_window(options, |window, cx| {
        window
            .observe_window_appearance(|window, cx| apply_theme(window.appearance(), cx))
            .detach();
        let view = cx.new(|cx| Workspace::new(window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    })
}
