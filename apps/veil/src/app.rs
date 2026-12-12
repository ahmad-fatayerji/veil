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

/// Where Veil keeps its files: `%APPDATA%\\veil` (settings) and
/// `%LOCALAPPDATA%\\veil` (recovery), both shared with 1.x.
#[derive(Clone, Debug)]
pub struct AppDirs {
    pub config: std::path::PathBuf,
    pub data: std::path::PathBuf,
}

impl gpui::Global for AppDirs {}

impl AppDirs {
    /// The real folders, or `VEIL_CONFIG_DIR` / `VEIL_DATA_DIR` when set.
    pub fn from_env() -> Self {
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("VEIL_TEST_SETTINGS_DIR") {
            return Self {
                config: dir.clone().into(),
                data: dir.into(),
            };
        }
        let pick = |var: &str, base: Option<std::path::PathBuf>| {
            std::env::var_os(var).map_or_else(
                || base.unwrap_or_else(std::env::temp_dir).join("veil"),
                std::path::PathBuf::from,
            )
        };
        Self {
            config: pick("VEIL_CONFIG_DIR", dirs::config_dir()),
            data: pick("VEIL_DATA_DIR", dirs::data_local_dir()),
        }
    }
}

/// The control panel window and its workspace.
pub struct MainWindow {
    pub window: gpui::AnyWindowHandle,
    pub workspace: gpui::WeakEntity<Workspace>,
}
impl gpui::Global for MainWindow {}

/// Shows the control panel (also from the tray) and gives it focus.
pub fn show_main(cx: &mut App) {
    let Some(handle) = cx.try_global::<MainWindow>().map(|m| m.window) else {
        return;
    };
    let _ = handle.update(cx, |_, window, _| {
        if let Some(native) = veil_platform::NativeWindow::from_gpui(window) {
            native.focus();
        }
        window.activate_window();
    });
}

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
    cx.defer(crate::lifecycle::apply_icon_theme);
}

/// Changes prefs: saved to `app.json` first, then applied (theme at once).
pub fn update_prefs(cx: &mut App, f: impl FnOnce(&mut AppPrefs)) -> Result<(), String> {
    let mut prefs = cx.global::<Prefs>().0.clone();
    f(&mut prefs);
    if prefs == cx.global::<Prefs>().0 {
        return Ok(());
    }
    let dir = cx.global::<AppDirs>().config.clone();
    crate::prefs::save_prefs_to(&dir, &prefs).map_err(|_| "Could not save settings.".to_owned())?;
    cx.set_global(veil_editor::SmoothCaret(prefs.smooth_caret));
    cx.set_global(Prefs(prefs));
    apply_theme(cx.window_appearance(), cx);
    cx.refresh_windows();
    Ok(())
}

pub fn init(prefs: AppPrefs, dirs: AppDirs, cx: &mut App) {
    cx.set_global(dirs);
    gpui_component::init(cx);
    veil_editor::init(cx);
    cx.set_global(veil_editor::SmoothCaret(prefs.smooth_caret));
    cx.set_global(Prefs(prefs));
    cx.set_global(Keybinds::load(&cx.global::<AppDirs>().config.clone()));
    cx.set_global(crate::hosting::Hosting(std::sync::Arc::new(
        crate::hosting::NetHosting::new(),
    )));
    cx.set_global(crate::sharing::Sharing(std::sync::Arc::new(
        crate::sharing::NetSharing::new(),
    )));
    apply_theme(cx.window_appearance(), cx);
    crate::motion::sync_reduce_motion(cx);
}

/// Opens the main window, restores recovery, then opens `args` (from the
/// command line); the task resolves once the window exists. A `background`
/// launch (sign-in) starts hidden in the tray, overlay included.
pub fn open_main_window(
    args: Vec<String>,
    background: bool,
    cx: &mut App,
) -> gpui::Task<gpui::Result<gpui::WindowHandle<Root>>> {
    let bounds = Bounds::centered(None, size(px(1180.), px(860.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(480.), px(600.))),
        window_decorations: Some(WindowDecorations::Client),
        show: !background,
        focus: !background,
        ..TitleBar::window_options()
    };
    cx.open_window(options, move |window, cx| {
        window
            .observe_window_appearance(|window, cx| {
                apply_theme(window.appearance(), cx);
                // "Animation effects" is read at startup and again whenever
                // the appearance changes; toggling it alone may need a restart.
                crate::motion::sync_reduce_motion(cx);
            })
            .detach();
        let view = cx.new(|cx| {
            let mut workspace = Workspace::new(window, cx);
            workspace.restore(window, cx);
            workspace.receive_launch(&args, window, cx);
            workspace
        });
        cx.set_global(MainWindow {
            window: window.window_handle(),
            workspace: view.downgrade(),
        });
        let overlay = crate::overlay::Overlay::new(&view, cx);
        crate::overlay::Overlay::open_window(&overlay, !background, cx).detach();
        crate::updates::UpdateService::start(cx);
        crate::discord::Discord::start(&view, cx);
        crate::shortcuts::init(cx);
        crate::lifecycle::init_tray(background, cx);
        cx.defer(crate::lifecycle::apply_icon_theme);
        // Closing hides to the tray, or quits after unsaved tabs are resolved.
        window.on_window_should_close(cx, crate::lifecycle::should_close);
        cx.subscribe(&view, |_, event, cx| {
            if matches!(event, crate::workspace::WorkspaceEvent::QuitResolved) {
                cx.quit();
            }
        })
        .detach();
        cx.new(|cx| Root::new(view, window, cx))
    })
}
