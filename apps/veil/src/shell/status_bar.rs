//! The status bar (`shell/StatusBar.tsx`).

use std::time::Duration;

use gpui::{
    div, px, Animation, AnimationExt as _, App, ClickEvent, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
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
    update: Option<(SharedString, bool)>,
    theme: &Theme,
    on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_settings = std::rc::Rc::new(on_settings);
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
    // An update that wants attention says so in words, beside the gear.
    let update = update.map(|(label, problem)| {
        let open = on_settings.clone();
        let color = if problem { theme.danger } else { theme.accent };
        let fill = theme.hover_fill(1.);
        motion::rise_in(
            // Keyed on the kind of note, not its text: progress must not
            // replay the entrance on every percent.
            if problem {
                "statusbar-update-problem"
            } else {
                "statusbar-update"
            },
            div()
                .id("statusbar-update")
                .debug_selector(|| "statusbar-update".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(8.))
                .rounded(px(6.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(color)
                .cursor_pointer()
                .hover(move |s| s.bg(fill))
                .child(icon(
                    if problem {
                        IconName::CircleAlert
                    } else {
                        IconName::CircleArrowUp
                    },
                    14.,
                    color,
                ))
                // The words cross-fade as the update moves along; the note
                // itself stays put.
                .child(motion::fade_in(
                    // Keyed without digits, so progress ticks don't replay it.
                    SharedString::from(format!(
                        "statusbar-update-text-{}",
                        label
                            .chars()
                            .filter(|c| !c.is_ascii_digit())
                            .collect::<String>()
                    )),
                    div().child(label.clone()),
                ))
                .on_click(move |e, window, cx| open(e, window, cx)),
            4.,
            Duration::ZERO,
        )
    });
    let settings = IconButton::new("settings-button", IconName::Settings)
        .selector("settings-button")
        .tooltip("Settings")
        // The gear turns a little as the pointer arrives.
        .turn_on_hover(std::f32::consts::FRAC_PI_3)
        .on_click(move |e, window, cx| on_settings(e, window, cx));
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
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(update)
                .child(settings),
        )
}
