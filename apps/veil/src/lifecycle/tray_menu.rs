//! A short-lived, themed Windows tray popup. The native menu stays available
//! if creation or placement fails.
use super::{tray_command, MainWindow, Overlay, TrayCommand, TrayGlobal};
use crate::{
    keybinds::Keybinds,
    theme::{self, Theme},
    ui::{icon, kbd, IconName},
};
use gpui::{
    div, prelude::*, px, App, Context, FocusHandle, KeyDownEvent, Subscription, Window,
    WindowBackgroundAppearance, WindowKind, WindowOptions,
};
use veil_platform::{tray::overlay_label, NativeWindow, Rect};

const WIDTH: f32 = 232.;
const ROW: f32 = 27.;
const DIVIDER: f32 = 7.;
const PADDING: f32 = 4.;
const ITEMS: [TrayCommand; 8] = [
    TrayCommand::ShowMain,
    TrayCommand::NewDocument,
    TrayCommand::OpenDocument,
    TrayCommand::Join,
    TrayCommand::ToggleOverlay,
    TrayCommand::RestoreControls,
    TrayCommand::Settings,
    TrayCommand::Quit,
];
const BREAKS: [usize; 3] = [1, 4, 6];
const HEIGHT: f32 = ROW * ITEMS.len() as f32 + DIVIDER * BREAKS.len() as f32 + 2. * (PADDING + 1.);

fn placement(anchor: Rect, scale: f32, areas: &[(i32, i32, u32, u32)]) -> Option<Rect> {
    let x = anchor.left + (anchor.right - anchor.left) / 2;
    let y = anchor.top + (anchor.bottom - anchor.top) / 2;
    // The icon can be outside the work area, over the taskbar itself.
    let &(l, t, w, h) = areas.iter().min_by_key(|&&(l, t, w, h)| {
        let dx = x - x.clamp(l, l + w as i32);
        let dy = y - y.clamp(t, t + h as i32);
        i64::from(dx).pow(2) + i64::from(dy).pow(2)
    })?;
    let width = (WIDTH * scale).ceil() as i32;
    let height = (HEIGHT * scale).ceil() as i32;
    let gap = (6. * scale).round() as i32;
    let right = l + w as i32 - gap;
    let bottom = t + h as i32 - gap;
    if right - width < l + gap || bottom - height < t + gap {
        return None;
    }
    let left = (x - width / 2).clamp(l + gap, right - width);
    let above = anchor.top - gap - height;
    let top = if above >= t + gap {
        above
    } else {
        anchor.bottom + gap
    }
    .clamp(t + gap, bottom - height);
    Some(Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

fn present(window: &mut Window, anchor: Rect) -> Option<()> {
    let native = NativeWindow::from_gpui(window)?;
    native.set_frameless().ok()?;
    native.set_tool_window(true).ok()?;
    let areas = veil_platform::work_areas();
    let scale = native.scale();
    native.set_bounds(placement(anchor, scale, &areas)?).ok()?;
    // Moving to a monitor with a different scale triggers WM_DPICHANGED.
    if native.scale() != scale {
        native
            .set_bounds(placement(anchor, native.scale(), &areas)?)
            .ok()?;
    }
    native.set_topmost(true).ok()?;
    // GPUI activate_window asynchronously reapplies the hidden window's
    // initial placement. Show and focus the positioned HWND only once.
    native.focus();
    native.is_visible().then_some(())
}

pub(super) fn open(anchor: Rect, cx: &mut App) {
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                gpui::point(px(0.), px(0.)),
                gpui::size(px(WIDTH), px(HEIGHT)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            show: false,
            focus: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let activation =
                    cx.observe_window_activation(window, |_: &mut Popup, window, _| {
                        if !window.is_window_active() {
                            window.remove_window();
                        }
                    });
                Popup {
                    focus,
                    _activation: activation,
                    cursor: None,
                }
            })
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(handle) = opening.await {
            let shown = handle.update(cx, |_, window, _| {
                if present(window, anchor).is_some() {
                    true
                } else {
                    window.remove_window();
                    false
                }
            });
            if shown.unwrap_or(false) {
                return;
            }
        }
        cx.update(|cx| {
            if let Some(tray) = cx.try_global::<TrayGlobal>() {
                tray.0.show_fallback();
            }
        });
    })
    .detach();
}

struct Popup {
    focus: FocusHandle,
    _activation: Subscription,
    cursor: Option<usize>,
}

fn enabled(action: TrayCommand, cx: &App) -> bool {
    match action {
        TrayCommand::NewDocument
        | TrayCommand::OpenDocument
        | TrayCommand::Join
        | TrayCommand::Settings => cx
            .try_global::<MainWindow>()
            .and_then(|main| main.workspace.upgrade())
            .is_some_and(|w| w.read(cx).can_use_tray_actions()),
        _ => true,
    }
}

fn choose(action: TrayCommand, window: &mut Window, cx: &mut App) {
    window.remove_window();
    cx.defer(move |cx| tray_command(action, cx));
}

impl Popup {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => window.remove_window(),
            "up" | "down" | "tab" => {
                let reverse = event.keystroke.key == "up"
                    || (event.keystroke.key == "tab" && event.keystroke.modifiers.shift);
                let len = ITEMS.len();
                let mut next = self.cursor.unwrap_or(if reverse { 0 } else { len - 1 });
                loop {
                    next = (next + if reverse { len - 1 } else { 1 }) % len;
                    if enabled(ITEMS[next], cx) {
                        break;
                    }
                }
                self.cursor = Some(next);
                cx.notify();
            }
            "enter" | "space" => {
                if let Some(index) = self.cursor {
                    choose(ITEMS[index], window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let keys = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
        let overlay = Overlay::global(cx);
        let overlay = overlay.as_ref().map(|o| o.read(cx));
        let visible = overlay.is_some_and(|o| o.settings().visible);
        let mut menu = div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .p(px(PADDING))
            .rounded(px(7.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_raised)
            .font_family(theme::FONT_UI)
            .text_size(px(13.))
            .text_color(theme.fg);
        for (index, action) in ITEMS.into_iter().enumerate() {
            if BREAKS.contains(&index) {
                menu = menu.child(
                    div()
                        .h(px(DIVIDER))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .child(div().w_full().h(px(1.)).bg(theme.border)),
                );
            }
            let (glyph, label, shortcut) = match action {
                TrayCommand::ShowMain => (IconName::House, "Open Veil", None),
                TrayCommand::NewDocument => (IconName::FilePlusCorner, "New document", None),
                TrayCommand::OpenDocument => (IconName::FolderOpen, "Open document", None),
                TrayCommand::Join => (IconName::Link2, "Join with a link", None),
                TrayCommand::ToggleOverlay => (
                    if visible {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    },
                    overlay_label(visible),
                    overlay
                        .filter(|o| o.toggle_available())
                        .map(|_| &keys.toggle_overlay),
                ),
                TrayCommand::RestoreControls => (
                    IconName::RotateCcw,
                    "Restore controls",
                    overlay
                        .filter(|o| o.recovery_available())
                        .map(|_| &keys.recover_controls),
                ),
                TrayCommand::Settings => (IconName::Settings, "Settings", None),
                TrayCommand::Quit => (IconName::LogOut, "Quit Veil", None),
                TrayCommand::Menu(_) => unreachable!(),
            };
            let tint = match action {
                TrayCommand::ShowMain => theme.accent,
                TrayCommand::Quit => theme.danger,
                _ => theme.fg_muted,
            };
            let available = enabled(action, cx);
            menu = menu.child(
                div()
                    .id(("tray-action", index))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(px(ROW))
                    .px(px(7.))
                    .rounded(px(4.))
                    .when(!available, |d| d.opacity(0.45))
                    .when(available, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .when(self.cursor == Some(index), |d| d.bg(theme.hover))
                            .on_mouse_move(cx.listener(|p, _, _, cx| {
                                if p.cursor.take().is_some() {
                                    cx.notify();
                                }
                            }))
                            .on_click(move |_, window, cx| choose(action, window, cx))
                    })
                    .child(icon(glyph, 14., tint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(index == 0, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(label),
                    )
                    .when_some(shortcut.filter(|s| !s.is_empty()), |d, s| {
                        d.child(
                            kbd(s.clone(), &theme)
                                .px(px(4.))
                                .h(px(18.))
                                .text_size(px(10.)),
                        )
                    }),
            );
        }
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon_at(x: i32, y: i32) -> Rect {
        Rect {
            left: x - 12,
            top: y - 12,
            right: x + 12,
            bottom: y + 12,
        }
    }

    #[test]
    fn centers_above_the_icon_and_leaves_a_gap() {
        let icon = icon_at(1500, 960);
        let popup = placement(icon, 1., &[(0, 0, 1920, 1032)]).unwrap();
        assert_eq!(popup.left + popup.right, icon.left + icon.right);
        assert_eq!(popup.bottom, icon.top - 6);
        assert_eq!(
            (popup.right - popup.left, popup.bottom - popup.top),
            (232, 247)
        );
    }

    #[test]
    fn fits_the_monitor_above_or_below_the_taskbar() {
        let areas = [(-1920, 0, 1920, 1032), (0, 48, 1920, 1032)];
        let left = placement(icon_at(-60, 1060), 1.5, &areas).unwrap();
        assert!(left.right < 0 && left.bottom < 1032 && left.top > 0);
        let right = placement(icon_at(1900, 15), 1., &areas).unwrap();
        assert!(right.right < 1920 && right.top > 48 && right.bottom < 1080);
        assert!(placement(Rect::default(), 1., &[(0, 0, 100, 100)]).is_none());
    }
}
