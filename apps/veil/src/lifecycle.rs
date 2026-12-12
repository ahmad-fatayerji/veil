//! Closing the main window, the tray and quitting (1.x `lifecycle.rs`).
//!
//! Closing the control panel hides it to the tray by default
//! (`closeBehavior` in `overlay.json`), keeping documents, sessions and the
//! overlay running. Every quit, from the window or the tray, goes through
//! the workspace's unsaved-changes flow and exits only once it resolves.

mod tray_menu;

use futures::{channel::mpsc, StreamExt};
use gpui::{App, Global, Window};
use veil_platform::{
    tray::{self, IconTheme, Tray},
    CloseBehavior, NativeWindow,
};

pub use veil_platform::tray::TrayCommand;

use crate::{
    app::MainWindow,
    overlay::{Overlay, OverlayEvent},
};

/// Whether the control panel is hidden in the tray.
#[derive(Default)]
struct Lifecycle {
    main_hidden: bool,
    /// The tray icon could not be created: hiding would leave no way back.
    no_tray: bool,
}
impl Global for Lifecycle {}

struct TrayGlobal(Tray);
impl Global for TrayGlobal {}

pub fn main_hidden(cx: &App) -> bool {
    cx.try_global::<Lifecycle>().is_some_and(|l| l.main_hidden)
}

pub fn tray_available(cx: &App) -> bool {
    !cx.try_global::<Lifecycle>().is_some_and(|l| l.no_tray)
}

fn set_hidden(hidden: bool, cx: &mut App) {
    cx.default_global::<Lifecycle>().main_hidden = hidden;
}

fn close_behavior(cx: &App) -> CloseBehavior {
    Overlay::global(cx)
        .map(|o| o.read(cx).settings().close_behavior)
        .unwrap_or_default()
}

/// The main window's close button or Alt+F4. Always keeps the window:
/// it hides to the tray, or a quit starts and finishes on its own.
pub fn should_close(window: &mut Window, cx: &mut App) -> bool {
    match close_behavior(cx) {
        CloseBehavior::Tray if tray_available(cx) => hide_main(window, cx),
        _ => request_quit(cx),
    }
    false
}

fn hide_main(window: &mut Window, cx: &mut App) {
    if let Some(native) = NativeWindow::from_gpui(window) {
        let _ = native.set_visible(false);
    }
    set_hidden(true, cx);
}

/// Shows the control panel, then asks the workspace to quit: unsaved tabs
/// are resolved first, and Cancel keeps Veil running.
pub fn request_quit(cx: &mut App) {
    let Some(main) = cx.try_global::<MainWindow>() else {
        return;
    };
    let (handle, workspace) = (main.window, main.workspace.clone());
    // Deferred: the request may come from inside the main window's own
    // update (its close handler), which holds the window.
    cx.defer(move |cx| {
        show_main(cx);
        let _ = handle.update(cx, |_, window, cx| {
            let _ = workspace.update(cx, |w, cx| w.request_quit(window, cx));
        });
    });
}

pub fn show_main(cx: &mut App) {
    set_hidden(false, cx);
    crate::app::show_main(cx);
}

pub fn tray_command(command: TrayCommand, cx: &mut App) {
    match command {
        TrayCommand::Menu(anchor) => tray_menu::open(anchor, cx),
        TrayCommand::ShowMain => show_main(cx),
        TrayCommand::NewDocument
        | TrayCommand::OpenDocument
        | TrayCommand::Join
        | TrayCommand::Settings => {
            show_main(cx);
            let Some(main) = cx.try_global::<MainWindow>() else {
                return;
            };
            let (handle, workspace) = (main.window, main.workspace.clone());
            let _ = handle.update(cx, |_, window, cx| {
                let _ = workspace.update(cx, |w, cx| {
                    if !w.can_use_tray_actions() {
                        return;
                    }
                    w.close_search(false, window, cx);
                    match command {
                        TrayCommand::NewDocument => {
                            w.new_document(window, cx);
                        }
                        TrayCommand::OpenDocument => w.open(window, cx),
                        TrayCommand::Join => {
                            w.join_tab(window, cx);
                        }
                        TrayCommand::Settings => {
                            w.open_settings(crate::settings::Section::General, window, cx);
                        }
                        _ => unreachable!(),
                    }
                });
            });
        }
        TrayCommand::ToggleOverlay => {
            if let Some(overlay) = Overlay::global(cx) {
                overlay.update(cx, |o, cx| o.toggle_visible(cx));
            }
        }
        TrayCommand::RestoreControls => {
            crate::shortcuts::restore_controls(cx);
        }
        TrayCommand::Quit => request_quit(cx),
    }
}

/// Creates the tray icon (on the UI thread) and routes its commands.
pub fn init_tray(background: bool, cx: &mut App) {
    set_hidden(background, cx);
    let visible = Overlay::global(cx).is_some_and(|o| o.read(cx).settings().visible);
    let Ok(tray) = Tray::new(icon_theme(cx), visible) else {
        cx.default_global::<Lifecycle>().no_tray = true;
        if background {
            cx.defer(show_main);
        }
        return;
    };
    cx.set_global(TrayGlobal(tray));
    let (send, mut commands) = mpsc::unbounded::<TrayCommand>();
    tray::on_command(move |command| {
        let _ = send.unbounded_send(command);
    });
    cx.spawn(async move |cx| {
        while let Some(command) = commands.next().await {
            cx.update(|cx| tray_command(command, cx));
        }
    })
    .detach();
    if let Some(overlay) = Overlay::global(cx) {
        cx.subscribe(&overlay, |_, event, cx| {
            let OverlayEvent::VisibilityChanged(visible) = event;
            if let Some(tray) = cx.try_global::<TrayGlobal>() {
                tray.0.set_overlay_visible(*visible);
            }
        })
        .detach();
    }
}

fn icon_theme(cx: &App) -> IconTheme {
    if cx
        .try_global::<crate::theme::Theme>()
        .is_some_and(|t| t.dark)
    {
        IconTheme::Dark
    } else {
        IconTheme::Light
    }
}

/// Matches the tray and window icons to the resolved light/dark appearance.
pub fn apply_icon_theme(cx: &mut App) {
    let theme = icon_theme(cx);
    if let Some(tray) = cx.try_global::<TrayGlobal>() {
        tray.0.set_theme(theme);
    }
    let windows: Vec<_> = [
        cx.try_global::<MainWindow>().map(|m| m.window),
        Overlay::global(cx).and_then(|o| o.read(cx).window()),
    ]
    .into_iter()
    .flatten()
    .collect();
    for handle in windows {
        let _ = handle.update(cx, |_, window, _| {
            if let Some(native) = NativeWindow::from_gpui(window) {
                tray::set_window_icon(native, theme);
            }
        });
    }
}
