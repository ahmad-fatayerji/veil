//! People: the title bar trigger, the panel, and join requests
//! (`PeopleButton`, `PeoplePanel`, `JoinRequests`; packages/ui/src/components/people.tsx).

use gpui_component::tooltip::ManagedTooltipExt as _;
use std::{collections::HashMap, time::Duration};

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
use veil_net::{Activity, JoinMode, LinkStats, Participant, PathKind, PendingGuest};

use crate::{
    motion::{self, Hover},
    theme::{self, Theme},
    ui::ButtonExt as _,
    ui::{callout, chip, dot, icon, Disclosure, IconButton, IconName, Tone},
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
        .bg(theme.surface.blend(color.opacity(0.26)))
        .text_color(theme.fg.blend(color.opacity(0.4)))
        .text_size(px(if small { 12. } else { 13. }))
        .line_height(px(16.))
        .text_center()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(div().w_full().child(initial(&person.name)))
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
        markdown: None,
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
        .rounded(px(7.))
        .cursor_pointer()
        .managed_tooltip_with_hover(None, None, hover.listener(), move |window, cx| {
            Tooltip::new(tip).build(window, cx)
        })
        .child(div().flex().items_center().children(avatars))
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

type Readings = HashMap<u64, LinkStats>;

struct Network {
    readings: Readings,
    _poll: gpui::Task<()>,
}

// Keyed state is dropped with the panel, cancelling the polling loop.
fn network(tab: &Tab, window: &mut Window, cx: &mut gpui::App) -> Option<gpui::Entity<Network>> {
    let control = tab.session.as_ref()?.control.clone();
    Some(window.use_keyed_state(
        ("people-network", tab.doc.peer_id()),
        cx,
        |_, cx: &mut Context<Network>| {
            let poll = cx.spawn(async move |this, cx| loop {
                let readings = control.connection_stats().await;
                if this
                    .update(cx, |state, cx| {
                        if state.readings != readings {
                            state.readings = readings;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            });
            Network {
                readings: Readings::new(),
                _poll: poll,
            }
        },
    ))
}

fn route(path: PathKind) -> (&'static str, &'static str) {
    match path {
        PathKind::Direct | PathKind::Stun => (
            "Direct",
            "Your devices send changes straight to each other.",
        ),
        PathKind::Relay => (
            "Relayed",
            "A relay server forwards encrypted changes between your devices.",
        ),
        PathKind::Unknown => ("Checking", "No route measurement is available yet."),
    }
}

fn route_summary(readings: &Readings, peers: &[u64]) -> (&'static str, &'static str) {
    let links = peers.len();
    if links == 0 {
        return ("No peers", "The route appears when someone connects.");
    }
    if readings.len() != links
        || peers
            .iter()
            .any(|id| readings.get(id).is_none_or(|r| r.path == PathKind::Unknown))
    {
        return route(PathKind::Unknown);
    }
    let relays = readings
        .values()
        .filter(|r| r.path == PathKind::Relay)
        .count();
    if relays == 0 {
        route(PathKind::Direct)
    } else if relays == links {
        route(PathKind::Relay)
    } else {
        (
            "Mixed",
            "Some guests connect directly. Others use a relay. See each person's row.",
        )
    }
}

fn quality(
    person: &Participant,
    hosted: bool,
    reading: Option<&LinkStats>,
    theme: &Theme,
) -> impl IntoElement {
    let (path, explanation) = if !hosted && !person.is_host {
        (
            "Via host",
            "The host forwards edits between guests. Only the host can measure this guest's ping.",
        )
    } else {
        route(reading.map_or(PathKind::Unknown, |r| r.path))
    };
    let ping = reading.and_then(|r| r.ping_ms);
    let (level, word, color) = match ping {
        Some(0..=99) => (3, "Good", theme.success),
        Some(100..=199) => (2, "Fair", theme.warning),
        Some(_) => (1, "High delay", theme.danger),
        None => (0, "", theme.fg_muted),
    };
    let tip = if ping.is_some() {
        format!("{word} ping. Lower means less delay. {explanation}")
    } else if hosted || person.is_host {
        format!("{explanation} Ping isn't available yet.")
    } else {
        explanation.to_owned()
    };
    div()
        .id(("peer-quality", person.peer_id))
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .text_size(px(11.))
        .text_color(theme.fg_muted)
        .gap(px(2.))
        .when_some(ping, |d, ms| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(2.))
                            .children((1..=3).map(|i| {
                                div()
                                    .w(px(3.))
                                    .h(px(2. + i as f32 * 3.))
                                    .rounded(px(1.))
                                    .bg(if i <= level { color } else { theme.border })
                            })),
                    )
                    .child(format!("{ms} ms")),
            )
        })
        .child(path)
        .managed_tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

fn participant_row(
    person: &Participant,
    you: bool,
    hosted: bool,
    reading: Option<&LinkStats>,
    theme: &Theme,
) -> gpui::Div {
    let host = if you { hosted } else { person.is_host };
    let away = !you && person.activity == Activity::Away;
    let name = person.name.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(9.))
        .child(avatar(person, false, theme).when(away, |d| d.opacity(0.55)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id(("person", person.peer_id))
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(name.clone())
                                .managed_tooltip(move |window, cx| {
                                    Tooltip::new(name.clone()).build(window, cx)
                                }),
                        )
                        .when(host, |d| d.child(chip("Host", theme)))
                        .when(you && person.name != "You", |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(theme.fg_muted)
                                    .child("(you)"),
                            )
                        }),
                )
                .when(!you, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(theme.fg_muted)
                            .child(presence(person, theme))
                            .child(activity_label(person.activity)),
                    )
                }),
        )
        .when(!you, |d| d.child(quality(person, hosted, reading, theme)))
}

/// The invite action stays available while a long participant list scrolls.
fn invite_controls(
    tab: &Tab,
    busy: bool,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<gpui::Div> {
    let session = tab.session.as_ref().filter(|s| s.hosted)?;
    let id = tab.id;
    let paused = session.link.is_none();
    let options =
        cx.listener(move |w: &mut Workspace, _, window, cx| w.request_share(id, window, cx));
    let controls = div().flex().flex_col().gap(px(9.));
    if paused {
        return Some(
            controls
                .child(
                    Button::new("people-options")
                        .on_click(options)
                        .off(busy, theme)
                        .primary()
                        .sized()
                        .w_full()
                        .icon(icon(IconName::Link2, 16., theme.on_accent))
                        .label("Share again"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.fg_muted)
                        .child("Invites are paused."),
                ),
        );
    }
    let copied = window.use_keyed_state(("people-copied", tab.doc.peer_id()), cx, |_, _| false);
    let done = *copied.read(cx);
    let copy = Button::new("people-copy")
        .primary()
        .sized()
        .flex_1()
        .icon(icon(
            if done {
                IconName::Check
            } else {
                IconName::Link2
            },
            16.,
            theme.on_accent,
        ))
        .label(if done {
            "Link copied"
        } else {
            "Copy invite link"
        })
        .off(busy, theme)
        .on_click(cx.listener(move |w, _, _, cx| {
            w.copy_invite(id, true, cx);
            copied.update(cx, |copied, cx| {
                if *copied {
                    return;
                }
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
        }));
    let (glyph, access) = match session.join_mode {
        JoinMode::Auto => (IconName::Globe, "Anyone with the link can join"),
        JoinMode::Approval => (IconName::ShieldCheck, "You approve each request"),
    };
    Some(
        controls
            .child(
                div().flex().items_center().gap(px(8.)).child(copy).child(
                    IconButton::new("people-options", IconName::Settings)
                        .turn_on_hover(std::f32::consts::FRAC_PI_3)
                        .disabled(busy)
                        .on_click(options)
                        .tooltip("Sharing options"),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(12.))
                    .text_color(theme.fg_muted)
                    .child(icon(glyph, 14., theme.fg_muted))
                    .child(access),
            )
            .when(!session.pending.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.accent)
                        .child(format!("{} waiting for approval", session.pending.len())),
                )
            }),
    )
}

fn detail(
    label: &'static str,
    value: impl Into<SharedString>,
    tip: &'static str,
    theme: &Theme,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(div().flex_none().text_color(theme.fg_muted).child(label))
        .child(div().min_w_0().truncate().child(value.into()))
        .id(SharedString::from(format!("session-{label}")))
        .managed_tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
}

/// Connection information and less frequent actions live below the roster.
fn session_footer(
    tab: &Tab,
    route: (&'static str, &'static str),
    workspace: &Workspace,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let id = tab.id;
    let session = tab.session.as_ref();
    let hosted = session.is_some_and(|s| s.hosted);
    let active_link = session.is_some_and(|s| s.hosted && s.link.is_some());
    let online = session.is_some_and(|s| s.service_online);
    let connection = workspace.connection(id);
    let (label, color) = match connection {
        Connection::Local => ("Paused", theme.fg_muted),
        Connection::Sharing if !online => ("Service offline", theme.warning),
        Connection::Sharing => ("Sharing", theme.accent),
        Connection::Connected => ("Connected", theme.success),
        Connection::Connecting => ("Connecting", theme.warning),
        Connection::Disconnected => ("Disconnected", theme.danger),
    };
    let open = workspace.share.details_open;
    let busy = workspace.share_busy();
    let reconnect = hosted || connection != Connection::Connected;
    let urgent = connection == Connection::Disconnected || (active_link && !online);
    let status = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(theme.fg_muted)
        .child(dot(color, 6.))
        .child(label);
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .border_t_1()
        .border_color(theme.border)
        .px(px(16.))
        .py(px(12.))
        .bg(theme.bg)
        .child(
            Disclosure::new("connection-details", "Session details", open)
                .trailing(status)
                .on_toggle(cx.listener(move |w, _, _, cx| {
                    w.share.details_open = !open;
                    cx.notify();
                })),
        )
        .when(open, |d| {
            let facts = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(px(12.))
                .child(detail(
                    "Your role",
                    if hosted { "Host" } else { "Guest" },
                    "The host manages invites. Guests can edit the document.", theme,
                ))
                .when(hosted && !workspace.share.hosting_summary.is_empty(), |d| {
                    d.child(detail(
                        "Server",
                        workspace.share.hosting_summary.clone(),
                        "The server helps people join the session.", theme,
                    ))
                })
                .child(detail(
                    "Sharing service",
                    if online { "Available" } else { "Unavailable" },
                    "The service helps people connect. Existing connections can keep working if it goes offline.", theme,
                ))
                .child(detail("Route", route.0, route.1, theme));
            d.child(motion::rise_in(
                "connection-body",
                facts,
                -4.,
                Duration::ZERO,
            ))
        })
        .when(
            urgent && active_link && connection == Connection::Connected,
            |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.warning)
                        .child("Sharing service unavailable"),
                )
            },
        )
        .when(urgent || (open && reconnect), |d| {
            d.child(
                div()
                    .flex()
                    .justify_between().items_center().mt(px(4.)).pt(px(8.)).border_t_1().border_color(theme.border)
                    .child(
                        Button::new("reconnect")
                            .ghost().slim().h(px(26.)).px(px(6.)).text_size(px(12.))
                            .tooltip("Try connecting again after a network change")
                            .icon(icon(IconName::RefreshCw, 14., theme.fg))
                            .label("Reconnect")
                            .off(busy, theme)
                            .on_click(
                                cx.listener(move |w, _, window, cx| w.reconnect(id, window, cx)),
                            ),
                    )
                    .when(open && active_link, |d| {
                        d.child(
                            Button::new("people-stop")
                                .ghost()
                                .slim()
                                .h(px(26.)).px(px(6.)).text_size(px(12.)).text_color(theme.danger)
                                .label("Stop sharing")
                                .tooltip("Stop new joins and keep current collaborators connected")
                                .disabled(busy)
                                .on_click(cx.listener(move |w, _, window, cx| {
                                    w.stop_sharing(id, window, cx)
                                })),
                        )
                    }),
            )
        })
}

pub fn panel(
    tab: &Tab,
    workspace: &Workspace,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let local = tab.doc.peer_id();
    let hosted = tab.session.as_ref().is_some_and(|s| s.hosted);
    let people = people(tab, cx);
    let peers: Vec<_> = people
        .iter()
        .filter(|p| p.peer_id != local && (hosted || p.is_host))
        .map(|p| p.peer_id)
        .collect();
    let network = (!peers.is_empty())
        .then(|| network(tab, window, cx))
        .flatten();
    let heading = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("People"),
        )
        .child(chip(people.len().to_string(), theme).rounded_full())
        .child(div().flex_1())
        .child(
            IconButton::new("people-close", IconName::X)
                .small()
                .tooltip("Hide people")
                .on_click(cx.listener(|w, _, _, cx| w.toggle_people(false, cx))),
        );
    let header = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(16.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(theme.border)
        .child(heading)
        .children(invite_controls(
            tab,
            workspace.share_busy(),
            theme,
            window,
            cx,
        ));
    let empty = Readings::new();
    let readings = network
        .as_ref()
        .map_or(&empty, |state| &state.read(cx).readings);
    let route = route_summary(readings, &peers);
    let rows = people.iter().enumerate().map(|(index, person)| {
        let you = person.peer_id == local;
        motion::rise_in(
            ("person-enter", person.peer_id),
            participant_row(person, you, hosted, readings.get(&person.peer_id), theme),
            6.,
            Duration::from_millis(30 * index.min(6) as u64),
        )
    });
    let roster = div()
        .id("people-roster")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(16.))
        .py(px(8.))
        .when(
            workspace.connection(tab.id) == Connection::Disconnected && !hosted,
            |d| {
                d.child(callout(
                    Tone::Danger,
                    div()
                        .whitespace_normal()
                        .child("Disconnected from the host. Your copy stays open."),
                    theme,
                ))
            },
        )
        .children(rows);
    let body = div()
        .id("people-panel")
        .debug_selector(|| "people-panel".into())
        .w(px(300.))
        .flex_shrink_0()
        .h_full()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(theme.border)
        .bg(theme.bg)
        .child(header)
        .child(roster)
        .child(session_footer(tab, route, workspace, theme, cx).flex_shrink_0());
    motion::slide_in_x("people-panel-enter", body, 24.)
}
