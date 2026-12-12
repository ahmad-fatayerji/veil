//! The status bar (`shell/StatusBar.tsx`).

use std::time::Duration;

use gpui::{
    div, px, Animation, AnimationExt as _, App, ClickEvent, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Window,
};

use crate::{
    motion,
    theme::Theme,
    ui::{dot, icon, IconButton, IconName},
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
    attention: bool,
    theme: &Theme,
    on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let connection = connection.map(|c| {
        let marker = if c.people {
            icon(IconName::Users, 14., theme.fg_muted).into_any_element()
        } else {
            let color = if c.danger {
                theme.danger
            } else {
                theme.warning
            };
            let marker = dot(color, 7.);
            if c.danger {
                marker.into_any_element()
            } else {
                // Connecting: a slow pulse.
                marker
                    .with_animation(
                        "connecting-pulse",
                        Animation::new(Duration::from_millis(1200))
                            .repeat()
                            .with_easing(gpui::pulsating_between(0.35, 1.)),
                        |d, t| d.opacity(t),
                    )
                    .into_any_element()
            }
        };
        motion::fade_in(
            SharedString::from(format!("statusbar-connection-{}", c.label)),
            div()
                .id("statusbar-connection")
                .debug_selector(|| "statusbar-connection".into())
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(theme.fg)
                .child(marker)
                .child(c.label),
        )
    });
    let settings = IconButton::new("settings-button", IconName::Settings)
        .selector("settings-button")
        .tooltip(if attention {
            "About & updates"
        } else {
            "Settings"
        })
        .on_click(on_settings);
    let settings = if attention {
        // `.attention-dot`, ringed in the bar colour; it pops in once.
        settings.child(
            div()
                .absolute()
                .right(px(4.))
                .top(px(4.))
                .size(px(10.))
                .rounded_full()
                .border_2()
                .border_color(theme.bg)
                .bg(theme.accent)
                .with_animation(
                    "attention-pop",
                    motion::enter(motion::BASE, Duration::ZERO),
                    |d, t| d.opacity(t),
                ),
        )
    } else {
        settings
    };
    div()
        .flex_shrink_0()
        .h(px(36.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(8.))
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
                .children(connection)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.fg_muted)
                        .child(note.into()),
                ),
        )
        .child(settings)
}
