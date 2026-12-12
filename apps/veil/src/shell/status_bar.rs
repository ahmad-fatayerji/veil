//! The status bar (`shell/StatusBar.tsx`).

use gpui::{
    div, prelude::FluentBuilder as _, px, App, ClickEvent, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::{
    theme::Theme,
    ui::{icon, IconName},
};

/// The connection shown before the note (`statusbar-connection`).
pub struct ConnectionNote {
    pub label: SharedString,
    /// People icon (sharing, connected) or a status dot.
    pub people: bool,
    /// The dot is red (disconnected) rather than amber (connecting).
    pub danger: bool,
}

impl ConnectionNote {
    pub fn people(label: SharedString) -> Self {
        Self {
            label,
            people: true,
            danger: false,
        }
    }

    pub fn dot(label: SharedString, danger: bool) -> Self {
        Self {
            label,
            people: false,
            danger,
        }
    }
}

pub fn render(
    connection: Option<ConnectionNote>,
    note: impl Into<SharedString>,
    overlay: Option<gpui::AnyElement>,
    attention: bool,
    theme: &Theme,
    on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .h(px(40.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(8.))
        .pb(px(1.))
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.bg)
        .child(
            div()
                .pl(px(8.))
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(px(12.))
                .children(connection.map(|c| {
                    let color = if c.people {
                        theme.fg
                    } else if c.danger {
                        theme.danger
                    } else {
                        theme.warning
                    };
                    div()
                        .id("statusbar-connection")
                        .debug_selector(|| "statusbar-connection".into())
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(theme.fg)
                        .child(if c.people {
                            icon(IconName::Users, 14., theme.fg).into_any_element()
                        } else {
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(color)
                                .into_any_element()
                        })
                        .child(c.label)
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.fg_muted)
                        .child(note.into()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(overlay)
                .child(
                    div()
                        .id("settings-button")
                        .debug_selector(|| "settings-button".into())
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .hover(|s| s.bg(theme.hover))
                        .tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(if attention {
                                "About & updates"
                            } else {
                                "Settings"
                            })
                            .build(window, cx)
                        })
                        .relative()
                        .child(icon(IconName::Settings, 18., theme.fg_muted))
                        .when(attention, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(2.))
                                    .top(px(2.))
                                    .rounded_full()
                                    .size(px(8.))
                                    .bg(theme.accent),
                            )
                        })
                        .on_click(on_settings),
                ),
        )
}

/// `OverlayStatus`: whether the overlay is shown, what capture exclusion
/// achieves, and the show/hide shortcut. Opens Settings → Overlay.
pub fn overlay(
    shown: bool,
    capture: &'static str,
    shortcut: Option<String>,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let problem = capture.starts_with("Capture exclusion");
    div()
        .id("statusbar-overlay")
        .debug_selector(|| "statusbar-overlay".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(8.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(theme.fg_muted)
        .hover(|s| s.bg(theme.hover))
        .tooltip(|window, cx| {
            gpui_component::tooltip::Tooltip::new("Overlay settings").build(window, cx)
        })
        .child(div().size(px(7.)).rounded_full().bg(if problem {
            theme.danger
        } else if shown {
            theme.success
        } else {
            theme.fg_muted
        }))
        .child(if shown {
            "Overlay shown"
        } else {
            "Overlay hidden"
        })
        .child("·")
        .child(
            div()
                .when(problem, |d| d.text_color(theme.danger))
                .child(capture),
        )
        .children(shortcut.map(|s| crate::ui::kbd(s, theme)))
        .on_click(on_click)
        .into_any_element()
}
