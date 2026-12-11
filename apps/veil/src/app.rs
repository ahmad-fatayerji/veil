//! Application bootstrap: theme, the main window and its root view.

use gpui::{
    div, px, size, App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Window, WindowAppearance, WindowBounds, WindowControlArea,
    WindowDecorations, WindowOptions,
};
use gpui_component::{Root, TitleBar};

use crate::{
    prefs::{AppPrefs, ThemeChoice},
    shell::window_controls::WindowControls,
    theme::{self, Theme},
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
        let view = cx.new(MainWindow::new);
        cx.new(|cx| Root::new(view, window, cx))
    })
}

pub struct MainWindow {}

impl MainWindow {
    fn new(_cx: &mut Context<Self>) -> Self {
        Self {}
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .text_color(theme.fg)
            .font_family(theme::FONT_UI)
            .text_size(px(14.))
            .child(
                div()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .pl(px(16.))
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .text_color(theme.fg_muted)
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child("Veil"),
                            ),
                    )
                    .child(WindowControls),
            )
            .child(div().flex_1())
    }
}

pub type MainView = Entity<MainWindow>;
