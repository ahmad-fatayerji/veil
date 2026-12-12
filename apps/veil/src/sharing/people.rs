//! People: the title bar trigger, the panel, and join requests
//! (`PeopleButton`, `PeoplePanel`, `JoinRequests`; packages/ui/src/components/people.tsx).

use gpui_component::tooltip::ManagedTooltipExt as _;
use std::time::Duration;

use gpui::{
    div, prelude::FluentBuilder, px, Animation, AnimationExt as _, Context, Hsla,
    InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
    Disableable,
};
use veil_net::{Activity, JoinMode, Participant, PendingGuest};

use crate::{
    motion::{self, Hover},
    theme::{self, Theme},
    ui::ButtonExt as _,
    ui::{callout, dot, icon, Disclosure, IconButton, IconName, Tone},
    workspace::{Connection, Tab, Workspace},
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

/// The people to show: the session's participants, or at least this
/// participant while the first presence update is on its way.
fn people(tab: &Tab, cx: &gpui::App) -> Vec<Participant> {
    if !tab.participants.is_empty() {
        return tab.participants.clone();
    }
    let Some(session) = tab.session.as_ref() else {
        return Vec::new();
    };
    let name = crate::workspace::display_name(cx);
    vec![Participant {
        peer_id: tab.doc.peer_id(),
        name: if name.trim().is_empty() {
            "You".into()
        } else {
            name
        },
        color: session.color.clone(),
        activity: session.activity,
        cursor: None,
        is_host: session.hosted,
    }]
}

/// The title bar trigger: avatar stack, count and waiting badge.
pub fn button(
    tab: &Tab,
    open: bool,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let people = people(tab, cx);
    let waiting = tab
        .session
        .as_ref()
        .filter(|s| s.hosted)
        .map_or(0, |s| s.pending.len());
    let extra = people.len().saturating_sub(3);
    let tip = if open { "Hide people" } else { "Show people" };
    let hover = Hover::of("people-trigger", window, cx);
    // The title bar is `surface_sunken`; stacked avatars are separated by a
    // ring of whatever is behind them, so the ring follows the hover fill.
    let bar = theme.surface_sunken;
    let lit = open || hover.hovered(cx);
    let stacked = people.len() > 1;
    let ring = move |index: usize, theme: &Theme| {
        let theme = theme.clone();
        move |d: gpui::Div| {
            d.ml(px(if index == 0 { 0. } else { -6. }))
                .border_2()
                .with_spring(("people-ring", index), motion::toward(lit), move |d, t| {
                    d.border_color(bar.blend(theme.hover_fill(t)))
                })
                .into_any_element()
        }
    };
    let avatars = people.iter().take(3).enumerate().map(|(index, p)| {
        let face = avatar(p, true, theme);
        if stacked {
            ring(index, theme)(face)
        } else {
            face.into_any_element()
        }
    });
    let theme_for_spring = theme.clone();
    div()
        .id("people-trigger")
        .debug_selector(|| "people-trigger".into())
        .relative()
        .h(px(32.))
        .flex()
        .items_center()
        .gap(px(6.))
        .p(px(4.))
        .when(stacked, |d| d.pr(px(10.)))
        .rounded_full()
        .managed_tooltip_with_hover(None, None, hover.listener(), move |window, cx| {
            Tooltip::new(tip).build(window, cx)
        })
        .child(
            div()
                .flex()
                .items_center()
                .children(avatars)
                .when(extra > 0, |d| {
                    d.child(ring(3, theme)(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.surface)
                            .text_color(theme.fg_muted)
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(format!("+{extra}")),
                    ))
                }),
        )
        .when(stacked, |d| {
            d.child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.fg_muted)
                    .child(people.len().to_string()),
            )
        })
        .when(waiting > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(-3.))
                    .right(px(-3.))
                    .min_w(px(18.))
                    .h(px(18.))
                    .px(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(bar)
                    .bg(theme.accent)
                    .text_color(theme.on_accent)
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(waiting.to_string())
                    .with_animation(
                        ("waiting-badge", waiting),
                        motion::enter(motion::BASE, Duration::ZERO),
                        |d, t| d.opacity(t),
                    ),
            )
        })
        .on_click(cx.listener(move |w, _, _, cx| w.toggle_people(!open, cx)))
        .with_spring("people-trigger", motion::toward(lit), move |d, t| {
            d.bg(theme_for_spring.hover_fill(t))
        })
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
        let banner = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(8.))
            .px(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.accent.opacity(0.25))
            .bg(theme.accent_soft)
            .shadow_sm()
            .text_size(px(13.))
            .child(
                div()
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.accent.opacity(0.16))
                    .child(icon(IconName::UserPlus, 14., theme.accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap_x(px(4.))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(SharedString::from(name.clone())),
                            )
                            .child("wants to join"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.fg_muted)
                            .child("Names are chosen by guests and aren’t verified."),
                    ),
            )
            .child(
                Button::new(("decline-guest", index))
                    .ghost()
                    .slim()
                    .label("Decline")
                    .disabled(busy)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.reject(id, decline.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(("approve-guest", index))
                    .primary()
                    .slim()
                    .label("Approve")
                    .off(busy, theme)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.approve(id, guest_id.clone(), window, cx)
                    })),
            );
        motion::rise_in(
            SharedString::from(format!("request-{name}-{index}")),
            banner,
            -8.,
            Duration::ZERO,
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

/// Presence before the activity text: active (success), typing (a pulsing
/// accent) or away (muted).
fn presence(person: &Participant, theme: &Theme) -> gpui::AnyElement {
    match person.activity {
        Activity::Away => dot(theme.fg_muted.opacity(0.6), 6.).into_any_element(),
        Activity::Typing => {
            let accent = theme.accent;
            dot(accent, 6.)
                .with_animation(
                    ("typing", person.peer_id),
                    Animation::new(Duration::from_millis(1200))
                        .repeat()
                        .with_easing(gpui::pulsating_between(0.35, 1.)),
                    move |d, t| d.bg(accent.opacity(t)),
                )
                .into_any_element()
        }
        Activity::Document | Activity::Selecting => dot(theme.success, 6.).into_any_element(),
    }
}

fn status(connection: Connection, hosted: bool) -> (&'static str, Tone) {
    match connection {
        Connection::Local => ("Sharing is paused", Tone::Neutral),
        Connection::Sharing => ("Waiting for people to join", Tone::Accent),
        Connection::Connected if hosted => ("People are connected", Tone::Success),
        Connection::Connected => ("Connected to the host", Tone::Success),
        Connection::Connecting => ("Connecting…", Tone::Warning),
        Connection::Disconnected => ("Disconnected", Tone::Danger),
    }
}

fn detail(label: &'static str, value: impl IntoElement, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(div().text_color(theme.fg_muted).child(label))
        .child(value)
}

/// Whether the invite was just copied: the Copy glyph shows a check for a
/// moment.
fn copied_state(window: &mut Window, cx: &mut gpui::App) -> gpui::Entity<bool> {
    window.use_keyed_state("people-copied", cx, |_, _| false)
}

/// `PeoplePanel`: the session, the invite, everyone in the document and the
/// connection.
/// A small label above a panel section.
fn section_label(text: impl Into<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.fg_muted)
        .child(text.into())
}

/// `PeoplePanel`: where the session stands, how people get in, who is here
/// and the connection.
pub fn panel(
    tab: &Tab,
    workspace: &Workspace,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = tab.id;
    let busy = workspace.share_busy();
    let local = tab.doc.peer_id();
    let session = tab.session.as_ref();
    let hosted = session.is_some_and(|s| s.hosted);
    let link = session.and_then(|s| s.link.clone());
    let waiting = session.filter(|s| s.hosted).map_or(0, |s| s.pending.len());
    let details_open = workspace.share.details_open;
    let connection = workspace.connection(id);
    let (status_label, tone) = status(connection, hosted);
    let people = people(tab, cx);
    let others = people.iter().filter(|p| p.peer_id != local).count();

    // ── The session: role, live status, and the facts that matter. ──────
    let color = tone.color(theme);
    let marker = dot(color, 6.);
    let marker = if tone == Tone::Warning {
        marker
            .with_animation(
                "status-pulse",
                Animation::new(Duration::from_millis(1200))
                    .repeat()
                    .with_easing(gpui::pulsating_between(0.35, 1.)),
                |d, t| d.opacity(t),
            )
            .into_any_element()
    } else {
        marker.into_any_element()
    };
    let fact = |label: &'static str, value: SharedString, theme: &Theme| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .text_size(px(12.))
            .child(div().flex_none().text_color(theme.fg_muted).child(label))
            .child(div().min_w_0().truncate().child(value))
    };
    let host_name = people
        .iter()
        .find(|p| p.is_host)
        .map(|p| SharedString::from(p.name.clone()));
    let mut facts = div().flex().flex_col().gap(px(8.));
    if hosted {
        facts = facts.child(fact(
            "Server",
            workspace.share.hosting_summary.clone(),
            theme,
        ));
        if let Some(session) = session.filter(|s| s.link.is_some()) {
            facts = facts.child(fact(
                "Who can join",
                match session.join_mode {
                    JoinMode::Auto => "Anyone with the link",
                    JoinMode::Approval => "People you approve",
                }
                .into(),
                theme,
            ));
        }
        if waiting > 0 {
            facts = facts.child(fact("Waiting to join", format!("{waiting}").into(), theme));
        }
    } else if let Some(name) = host_name {
        facts = facts.child(fact("Host", name, theme));
    }
    let actions = hosted.then(|| {
        let paused = link.is_none();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(theme.border)
            .child(
                Button::new("people-options")
                    .slim()
                    .when(paused, |b| b.primary())
                    .icon(icon(
                        if paused {
                            IconName::Link2
                        } else {
                            IconName::Settings
                        },
                        14.,
                        if paused { theme.on_accent } else { theme.fg },
                    ))
                    .label(if paused { "Share again" } else { "Options" })
                    .off(busy, theme)
                    .on_click(cx.listener(move |w, _, window, cx| w.request_share(id, window, cx))),
            )
            .when(!paused, |d| {
                d.child(
                    Button::new("people-stop")
                        .ghost()
                        .slim()
                        .text_color(theme.danger)
                        .icon(icon(IconName::Link2Off, 14., theme.danger))
                        .label("Stop sharing")
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |w, _, window, cx| w.stop_sharing(id, window, cx)),
                        ),
                )
            })
    });
    let summary = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme.surface.blend(color.opacity(0.14)))
                        .child(icon(
                            if hosted {
                                IconName::Radio
                            } else {
                                IconName::Users
                            },
                            18.,
                            if tone == Tone::Neutral {
                                theme.fg_muted
                            } else {
                                color
                            },
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(if hosted {
                                    "You’re hosting"
                                } else {
                                    "You joined as a guest"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(theme.fg_muted)
                                .child(marker)
                                .child(div().min_w_0().truncate().child(status_label)),
                        ),
                ),
        )
        .child(facts)
        .children(actions);

    // ── The invite. ───────────────────────────────────────────────────────
    let invite = hosted.then_some(()).and(link.clone()).map(|link| {
        let copied = copied_state(window, cx);
        let done = *copied.read(cx);
        let handle = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_label("Invite link", theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(36.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface_sunken)
                    .text_size(px(12.))
                    .child(icon(IconName::Link2, 14., theme.fg_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::FONT_MONO)
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(link)),
                    )
                    .child(
                        IconButton::new(
                            "people-copy",
                            if done {
                                IconName::Check
                            } else {
                                IconName::Copy
                            },
                        )
                        .small()
                        .when(done, |b| b.color(theme.success))
                        .tooltip(if done { "Copied" } else { "Copy invite link" })
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let _ = handle.update(cx, |w, cx| w.copy_invite(id, true, cx));
                            copied.update(cx, |copied, cx| {
                                *copied = true;
                                cx.notify();
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(1500))
                                        .await;
                                    let _ = this.update(cx, |copied, cx| {
                                        *copied = false;
                                        cx.notify();
                                    });
                                })
                                .detach();
                            });
                        }),
                    ),
            )
    });

    // ── Everyone here. ────────────────────────────────────────────────────
    let rows = people.iter().enumerate().map(|(index, person)| {
        let you = person.peer_id == local;
        // Presence reports can lag on your own entry; your role is certain.
        let host = if you { hosted } else { person.is_host };
        let away = !you && person.activity == Activity::Away;
        let line: gpui::AnyElement = if you {
            div()
                .child(if host { "Host" } else { "Guest" })
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(presence(person, theme))
                .child(if host {
                    SharedString::from(format!("Host · {}", activity_label(person.activity)))
                } else {
                    SharedString::from(activity_label(person.activity))
                })
                .into_any_element()
        };
        let row = div()
            .id(("person", person.peer_id))
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(6.))
            .px(px(8.))
            .mx(px(-8.))
            .rounded(px(6.))
            .hover(|s| s.bg(theme.hover_fill(1.)))
            .child(avatar(person, false, theme).when(away, |d| d.opacity(0.55)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(6.))
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(person.name.clone())),
                            )
                            .when(you, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .text_color(theme.fg_muted)
                                        .child("You"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .text_size(px(12.))
                            .child(line),
                    ),
            );
        motion::rise_in(
            ("person-enter", person.peer_id),
            row,
            6.,
            Duration::from_millis(30 * index.min(6) as u64),
        )
    });
    // Alone in a shared document: say what happens next.
    let empty = (others == 0).then(|| {
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .mt(px(4.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .text_size(px(12.))
            .text_color(theme.fg_muted)
            .child(
                div()
                    .pt(px(1.))
                    .child(icon(IconName::UserPlus, 14., theme.fg_muted)),
            )
            .child(div().flex_1().child(if hosted {
                "No one else is here yet. People appear as they open your invite link."
            } else {
                "No one else is here yet."
            }))
    });
    let everyone = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(section_label(format!("In this document · {}", people.len()), theme).mb(px(4.)))
        .children(rows)
        .children(empty);

    // ── The connection, folded away. ──────────────────────────────────────
    let service_online = session.is_some_and(|s| s.service_online);
    let reconnectable = hosted || connection != Connection::Connected;
    let details = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .text_size(px(13.))
        .child(
            Disclosure::new("connection-details", "Connection", details_open).on_toggle(
                cx.listener(move |w, _, _, cx| {
                    w.share.details_open = !details_open;
                    cx.notify();
                }),
            ),
        )
        .when(details_open, |d| {
            d.child(motion::rise_in(
                "connection-body",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(theme.surface_sunken)
                    .child(detail(
                        "Sharing service",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(dot(
                                if service_online {
                                    theme.success
                                } else {
                                    theme.danger
                                },
                                6.,
                            ))
                            .child(if service_online {
                                "Available"
                            } else {
                                "Unavailable"
                            }),
                        theme,
                    ))
                    .child(detail("Route", div().child("Direct, relay if needed"), theme))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.fg_muted)
                            .child(
                                "Direct connections are tried first. A relay is used automatically when a direct path isn’t possible.",
                            ),
                    )
                    .when(reconnectable, |d| {
                        d.child(
                            div().child(
                                Button::new("reconnect")
                                    .slim()
                                    .icon(icon(IconName::RefreshCw, 14., theme.fg))
                                    .label("Reconnect")
                                    .off(busy, theme)
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.reconnect(id, window, cx)
                                    })),
                            ),
                        )
                    }),
                -4.,
                Duration::ZERO,
            ))
        });

    let body = div()
        .id("people-panel")
        .debug_selector(|| "people-panel".into())
        .w(px(300.))
        .flex_shrink_0()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(20.))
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
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("People"),
                )
                .child(
                    IconButton::new("people-close", IconName::X)
                        .small()
                        .tooltip("Hide people")
                        .on_click(cx.listener(|w, _, _, cx| w.toggle_people(false, cx))),
                ),
        )
        .child(summary)
        .children(invite)
        .child(everyone)
        .when(connection == Connection::Disconnected && !hosted, |d| {
            d.child(callout(
                Tone::Danger,
                "You’re disconnected from the host. Your copy stays open.",
                theme,
            ))
        })
        .child(details);
    motion::slide_in_x("people-panel-enter", body, 24.)
}
