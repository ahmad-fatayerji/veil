//! The Share dialog (`dialogs/ShareDialog.tsx`), the join progress dialog
//! and the capacity dialog (AutomaticApp.tsx).

use gpui::{
    div, prelude::FluentBuilder, px, AnimationExt as _, Context, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::Input,
    Disableable,
};
use veil_net::JoinMode;

use super::Capacity;
use crate::{
    dialogs::confirm::modal,
    theme::Theme,
    ui::ButtonExt as _,
    ui::{icon, IconName},
    workspace::{Tab, Workspace},
};

fn field(
    label: &'static str,
    hint: Option<&'static str>,
    input: impl IntoElement,
    theme: &Theme,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(label),
        )
        .child(input)
        .children(hint.map(|hint| {
            div()
                .text_color(theme.fg_muted)
                .text_size(px(12.))
                .child(hint)
        }))
}

fn actions() -> gpui::Div {
    div().flex().flex_wrap().justify_end().gap(px(8.))
}

fn join_mode_control(
    tab: &Tab,
    mode: JoinMode,
    busy: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = tab.id;
    let options = [
        (JoinMode::Auto, "Anyone with the link", "join-mode-auto"),
        (
            JoinMode::Approval,
            "Only people I approve",
            "join-mode-approval",
        ),
    ];
    div()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(6.))
        .bg(theme.surface_sunken)
        .children(options.into_iter().map(|(choice, label, selector)| {
            let selected = choice == mode;
            let raised = theme.surface_raised;
            div()
                .id(selector)
                .debug_selector(move || selector.into())
                .flex_1()
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_size(px(13.))
                .when(selected, |d| {
                    d.font_weight(gpui::FontWeight::MEDIUM).shadow_sm()
                })
                .when(!selected, |d| {
                    d.text_color(theme.fg_muted)
                        .hover(|s| s.text_color(theme.fg))
                })
                .child(label)
                .when(!busy, |d| {
                    d.on_click(
                        cx.listener(move |w, _, window, cx| {
                            w.set_join_mode(id, choice, window, cx)
                        }),
                    )
                })
                .with_spring(
                    SharedString::from(format!("{selector}-thumb")),
                    crate::motion::toward(selected),
                    move |d, v: f32| d.bg(raised.opacity(v)),
                )
        }))
}

pub fn render(
    tab: &Tab,
    workspace: &Workspace,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = tab.id;
    let setup = workspace.share.setup.as_ref();
    let busy = workspace.share_busy() || setup.is_some_and(|s| s.read(cx).busy());
    let missing_server = setup.is_some_and(|s| s.read(cx).target_server(cx).is_empty());
    let session = tab.session.as_ref();
    let body = match session {
        None => {
            let name_empty = workspace.share.name.read(cx).value().trim().is_empty();
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(div().text_size(px(14.)).child(
                    "Invite people you trust. Everyone who joins can read and edit this document.",
                ))
                .child(field(
                    "Your name",
                    Some("Shown to people who join."),
                    Input::new(&workspace.share.name).disabled(busy),
                    theme,
                ).debug_selector(|| "share-setup-name".into()))
                .children(setup.map(|view| field("Where to host",
                    Some("You can change this anytime in Settings."), view.clone(), theme)))
                .when(setup.is_none(), |d| d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(13.))
                        .child("Hosted on")
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(workspace.share.hosting_summary.clone()),
                        )
                        .child(
                            div()
                                .id("change-hosting")
                                .ml(px(4.))
                                .text_color(theme.accent)
                                .hover(|s| s.underline())
                                .child("Change")
                                .when(!busy, |d| {
                                    d.on_click(cx.listener(|w, _, window, cx| {
                                        w.change_hosting(window, cx)
                                    }))
                                }),
                        ),
                ))
                .child(
                    actions()
                        .child(
                            Button::new("share-cancel").sized()
                                .label("Cancel")
                                .on_click(cx.listener(|w, _, window, cx| {
                                    w.close_share_dialog(window, cx)
                                })),
                        )
                        .child(
                            Button::new("share-start").sized()
                                .primary()
                                .label("Create invite link")
                                .loading(busy)
                                .off(name_empty || missing_server || busy, theme)
                                .on_click(cx.listener(|w, _, window, cx| {
                                    w.submit_share_name(window, cx)
                                })),
                        ),
                )
        }
        Some(session) => match session.link.clone() {
            Some(_) => {
                let mode = session.join_mode;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(field(
                        "Invite link",
                        Some("Works until sharing stops or this host session ends. Guests need Veil installed."),
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("invite-link")
                                    .debug_selector(|| "invite-link".into())
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&workspace.share.invite).readonly(true)),
                            )
                            .child(
                                Button::new("share-copy").sized()
                                    .primary()
                                    .icon(icon(IconName::Copy, 16., theme.on_accent))
                                    .label("Copy")
                                    .tooltip("Copy link")
                                    .off(busy, theme)
                                    .on_click(cx.listener(move |w, _, _, cx| {
                                        w.copy_invite(id, true, cx)
                                    })),
                            ),
                        theme,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child("Who can join"),
                            )
                            .child(join_mode_control(tab, mode, busy, theme, cx))
                            .child(
                                div()
                                    .text_color(theme.fg_muted)
                                    .text_size(px(12.))
                                    .child(format!(
                                        "{} Changing this keeps the link and current guests.",
                                        match mode {
                                            JoinMode::Auto => "People join and edit right away.",
                                            JoinMode::Approval =>
                                                "You’ll see a request above the document for each guest.",
                                        }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                Button::new("share-reset")
                                    .ghost()
                                    .compact()
                                    .icon(icon(IconName::RefreshCw, 14., theme.fg))
                                    .label("Reset link")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.reset_link(id, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("share-stop")
                                    .ghost()
                                    .compact()
                                    .text_color(theme.danger)
                                    .label("Stop sharing")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.stop_sharing(id, window, cx)
                                    })),
                            ),
                    )
            }
            None => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .py(px(8.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.accent.opacity(0.25))
                        .bg(theme.accent_soft)
                        .text_size(px(13.))
                        .child(
                            "Sharing is off. New people can’t join; current collaborators stay connected.",
                        ),
                )
                .child(
                    actions()
                        .child(
                            Button::new("share-close").sized()
                                .label("Close")
                                .on_click(cx.listener(|w, _, window, cx| {
                                    w.close_share_dialog(window, cx)
                                })),
                        )
                        .child(
                            Button::new("share-enable").sized()
                                .primary()
                                .label("Turn sharing back on")
                                .loading(busy)
                                .on_click(cx.listener(move |w, _, window, cx| {
                                    w.turn_sharing_on(id, window, cx)
                                })),
                        ),
                ),
        },
    };
    let body = body
        .children(
            workspace
                .notice()
                .map(|message| div().text_size(px(13.)).child(message.to_owned())),
        )
        .children(workspace.share_error().map(|error| {
            div()
                .text_color(theme.danger)
                .text_size(px(13.))
                .child(SharedString::from(error.to_owned()))
        }))
        .into_any_element();
    modal(
        "Share document",
        body,
        |w, window, cx| w.close_share_dialog(window, cx),
        theme,
        cx,
    )
}

/// "Joining session", while a join waits for the host.
pub fn joining(theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement {
    let body = div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(div().text_size(px(14.)).child("Connecting to host..."))
        .child(
            div()
                .text_color(theme.fg_muted)
                .text_size(px(13.))
                .child("Keep the host's Veil app open while connecting."),
        )
        .child(
            actions().child(
                Button::new("cancel-join")
                    .sized()
                    .label("Cancel join")
                    .on_click(cx.listener(|w, _, _, cx| w.cancel_join(cx))),
            ),
        )
        .into_any_element();
    modal(
        "Joining session",
        body,
        |w, _, cx| w.cancel_join(cx),
        theme,
        cx,
    )
}

/// The capacity dialog: try again, or configure your own server.
pub fn capacity(
    capacity: Capacity,
    saved_public: bool,
    busy: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let title = match capacity {
        Capacity::Limit => "You've reached the free limit",
        Capacity::Full if saved_public => "Our public servers are full right now",
        Capacity::Full => "This server is full right now",
    };
    let message = match capacity {
        Capacity::Limit => "Too many recent attempts or active sessions on this network. Wait a minute before trying again. To end a session, close its hosted tab. Stopping sharing only disables the invite link.",
        Capacity::Full => "The server can't host another shared document right now. Try again in a few minutes, or configure your own server so sharing doesn't depend on shared capacity.",
    };
    let body = div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(div().text_size(px(14.)).child(message))
        .child(
            actions()
                .child(
                    Button::new("capacity-cancel")
                        .sized()
                        .label("Cancel")
                        .on_click(cx.listener(|w, _, window, cx| {
                            w.resolve_capacity(false, false, window, cx)
                        })),
                )
                .child(
                    Button::new("capacity-retry")
                        .sized()
                        .label("Try again")
                        .off(busy, theme)
                        .on_click(cx.listener(|w, _, window, cx| {
                            w.resolve_capacity(true, false, window, cx)
                        })),
                )
                .child(
                    Button::new("capacity-own")
                        .sized()
                        .primary()
                        .label("Configure your own server")
                        .on_click(cx.listener(|w, _, window, cx| {
                            w.resolve_capacity(false, true, window, cx)
                        })),
                ),
        )
        .into_any_element();
    modal(
        title,
        body,
        |w, window, cx| w.resolve_capacity(false, false, window, cx),
        theme,
        cx,
    )
}
