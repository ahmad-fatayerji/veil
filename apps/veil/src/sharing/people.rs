//! People: the title bar trigger, the panel, and join requests
//! (`PeopleButton`, `PeoplePanel`, `JoinRequests`; packages/ui/src/components/people.tsx).

use gpui::{
    div, prelude::FluentBuilder, px, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
    Disableable, Sizable,
};
use veil_net::{Activity, Participant, PendingGuest};

use crate::{
    theme::{self, Theme},
    ui::{icon, IconName},
    workspace::{Tab, Workspace},
};

/// `activityLabels`.
pub fn activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Typing => "Typing…",
        Activity::Selecting => "Selecting text",
        Activity::Document => "In document",
        Activity::Away => "Away from document",
    }
}

/// `initial`.
pub fn initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
}

fn person_color(person: &Participant) -> Hsla {
    theme::hex(&person.color).unwrap_or(gpui::hsla(0.6, 0.16, 0.47, 1.))
}

/// `.avatar`: 28px (24px small), the person's colour mixed into the surface.
pub fn avatar(person: &Participant, small: bool, theme: &Theme) -> gpui::Div {
    let color = person_color(person);
    let size = if small { 24. } else { 28. };
    div()
        .flex_shrink_0()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.surface.blend(color.opacity(0.22)))
        .text_color(theme.fg.blend(color.opacity(0.7)))
        .text_size(px(if small { 11. } else { 12. }))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(initial(&person.name))
}

/// The title bar trigger: avatar stack, count and waiting badge.
pub fn button(
    tab: &Tab,
    open: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let people = &tab.participants;
    let waiting = tab
        .session
        .as_ref()
        .filter(|s| s.hosted)
        .map_or(0, |s| s.pending.len());
    let shown = people.iter().take(3);
    let extra = people.len().saturating_sub(3);
    let tip = if open { "Hide people" } else { "Show people" };
    div()
        .id("people-trigger")
        .debug_selector(|| "people-trigger".into())
        .relative()
        .h(px(32.))
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(2.))
        .pr(px(8.))
        .rounded_full()
        .hover(|s| s.bg(theme.hover))
        .when(open, |d| d.bg(theme.hover))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .child(
            div()
                .flex()
                .items_center()
                .pl(px(6.))
                .children(shown.map(|p| {
                    avatar(p, true, theme)
                        .ml(px(-6.))
                        .border_2()
                        .border_color(theme.surface_sunken)
                }))
                .when(extra > 0, |d| {
                    d.child(
                        div()
                            .ml(px(-6.))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.surface_sunken)
                            .text_color(theme.fg_muted)
                            .text_size(px(11.))
                            .child(format!("+{extra}")),
                    )
                }),
        )
        .child(div().text_size(px(13.)).child(people.len().to_string()))
        .when(waiting > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .right(px(-2.))
                    .min_w(px(16.))
                    .h(px(16.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.accent)
                    .text_color(theme.on_accent)
                    .text_size(px(11.))
                    .child(waiting.to_string()),
            )
        })
        .on_click(cx.listener(move |w, _, _, cx| w.toggle_people(!open, cx)))
}

/// `JoinRequests`: one banner per waiting guest (host only).
pub fn requests(
    tab: &Tab,
    busy: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> Option<impl IntoElement> {
    let session = tab.session.as_ref().filter(|s| s.hosted)?;
    if session.pending.is_empty() {
        return None;
    }
    let id = tab.id;
    let banners = session.pending.iter().enumerate().map(|(index, guest)| {
        let PendingGuest {
            id: guest_id, name, ..
        } = guest.clone();
        let decline = guest_id.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(8.))
            .px(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.accent.opacity(0.25))
            .bg(theme.accent_soft)
            .text_size(px(13.))
            .child(icon(IconName::UserPlus, 16., theme.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(SharedString::from(name)),
                    )
                    .child("wants to join.")
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .child("Names are chosen by guests and aren’t verified."),
                    ),
            )
            .child(
                Button::new(("decline-guest", index))
                    .ghost()
                    .small()
                    .label("Decline")
                    .disabled(busy)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.reject(id, decline.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(("approve-guest", index))
                    .primary()
                    .small()
                    .label("Approve")
                    .disabled(busy)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.approve(id, guest_id.clone(), window, cx)
                    })),
            )
    });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(48.))
            .pt(px(16.))
            .children(banners),
    )
}

/// `PeoplePanel`, with the host's invite row and Connection details.
pub fn panel(
    tab: &Tab,
    workspace: &Workspace,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = tab.id;
    let busy = workspace.share_busy();
    let local = tab.doc.peer_id();
    let session = tab.session.as_ref();
    let hosted = session.is_some_and(|s| s.hosted);
    let link = session.and_then(|s| s.link.clone());
    let details_open = workspace.share.details_open;
    let invite = hosted.then(|| {
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .p(px(8.))
            .rounded(px(6.))
            .bg(theme.surface_sunken)
            .text_size(px(13.));
        match link.clone() {
            Some(link) => row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(link)),
                )
                .child(
                    Button::new("people-copy")
                        .small()
                        .label("Copy")
                        .tooltip("Copy invite link")
                        .disabled(busy)
                        .on_click(cx.listener(move |w, _, _, cx| w.copy_invite(id, false, cx))),
                ),
            None => row
                .child(
                    div()
                        .flex_1()
                        .text_color(theme.fg_muted)
                        .child("Invite people to edit with you."),
                )
                .child(
                    Button::new("people-share")
                        .small()
                        .label("Share…")
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |w, _, window, cx| w.request_share(id, window, cx)),
                        ),
                ),
        }
    });
    let people = tab.participants.iter().map(|person| {
        let you = person.peer_id == local && person.name != "You";
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(avatar(person, false, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(
                                div()
                                    .truncate()
                                    .child(SharedString::from(person.name.clone())),
                            )
                            .when(you, |d| {
                                d.child(
                                    div()
                                        .text_color(theme.fg_muted)
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .child("(you)"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .text_size(px(12.))
                            .child(activity_label(person.activity)),
                    ),
            )
    });
    let service_online = session.is_some_and(|s| s.service_online);
    let details = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .text_size(px(13.))
        .child(
            div()
                .id("connection-details")
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(theme.fg_muted)
                .child(icon(
                    if details_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    14.,
                    theme.fg_muted,
                ))
                .child("Connection details")
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.share.details_open = !details_open;
                    cx.notify();
                })),
        )
        .when(details_open, |d| match session {
            Some(_) => d
                .child(SharedString::from(format!(
                    "Sharing service: {}",
                    if service_online {
                        "available"
                    } else {
                        "unavailable"
                    }
                )))
                .child(
                    div().text_color(theme.fg_muted).child(
                        "Direct connections are tried first. A relay is used automatically when needed.",
                    ),
                )
                .child(
                    div().child(
                        Button::new("reconnect")
                            .small()
                            .label("Reconnect")
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |w, _, window, cx| w.reconnect(id, window, cx)),
                            ),
                    ),
                ),
            None => d.child("This document is only on this device. Share it to invite others."),
        });
    div()
        .id("people-panel")
        .debug_selector(|| "people-panel".into())
        .w(px(300.))
        .flex_shrink_0()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(16.))
        .p(px(16.))
        .border_l_1()
        .border_color(theme.border)
        .bg(theme.bg)
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("People")
                        .child(
                            div()
                                .text_color(theme.fg_muted)
                                .font_weight(gpui::FontWeight::NORMAL)
                                .child(tab.participants.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .id("people-close")
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|s| s.bg(theme.hover))
                        .tooltip(|window, cx| Tooltip::new("Hide people").build(window, cx))
                        .child(icon(IconName::X, 16., theme.fg_muted))
                        .on_click(cx.listener(|w, _, _, cx| w.toggle_people(false, cx))),
                ),
        )
        .children(invite)
        .child(div().flex().flex_col().gap(px(12.)).children(people))
        .child(details)
}
