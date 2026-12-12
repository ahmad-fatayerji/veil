use super::*;
use crate::updates::{Channel, Stage, UpdateService};

impl SettingsView {
    pub(super) fn updates(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(heading("About & updates"))
            .child(group("Updates", theme).child(self.update_controls(theme, cx)))
            .child(
                group("About Veil", theme)
                    .debug_selector(|| "about-veil".into())
                    .child(
                        card(theme)
                            .p(px(16.))
                            .flex_row()
                            .items_center()
                            .gap(px(16.))
                            .child(
                                div()
                                    .size(px(40.))
                                    .rounded(px(9.))
                                    .bg(theme.brand_tile)
                                    .border_1()
                                    .border_color(theme.brand_tile_border)
                                    .child(
                                        gpui_component::Icon::default()
                                            .path("veil.svg")
                                            .size(px(38.))
                                            .text_color(theme.brand_glyph),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Veil"))
                                    .child(muted(
                                        concat!("Version ", env!("CARGO_PKG_VERSION")),
                                        theme,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .text_color(theme.fg_muted)
                            .child("Developed by ")
                            .child(
                                div()
                                    .id("developer")
                                    .text_color(theme.accent)
                                    .underline()
                                    .cursor_pointer()
                                    .child("Ahmad Fatayerji")
                                    .on_click(|_, _, cx| cx.open_url("https://ahmadfatayerji.com")),
                            )
                            .child("."),
                    )
                    .child(
                        div().flex().flex_wrap().gap(px(8.)).children(
                            [
                                (
                                    "github.svg",
                                    "View repository on GitHub",
                                    "https://github.com/ahmad-fatayerji/veil",
                                ),
                                (
                                    "discord.svg",
                                    "Join the Veil Discord",
                                    "https://discord.gg/PHQQfyYNRE",
                                ),
                            ]
                            .map(|(asset, label, url)| {
                                Button::new(asset)
                                    .icon(
                                        gpui_component::Icon::default()
                                            .path(asset)
                                            .size(px(16.))
                                            .text_color(theme.fg),
                                    )
                                    .label(label)
                                    .on_click(move |_, _, cx| cx.open_url(url))
                            }),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn update_controls(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(service) = UpdateService::global(cx) else {
            return muted("Updates are unavailable in preview.", theme).into_any_element();
        };
        let state = service.read(cx);
        let busy = state.busy();
        let ready = state.stage == Stage::ReadyToInstall;
        let downloading = state.stage == Stage::Downloading;
        let blocked = UpdateService::blocked(cx);
        let channel = state.channel;
        let progress = state.progress;
        let candidate = state.candidate.clone();
        let completion = state.completion.clone();
        let message = state.message.clone();
        let action =
            |id: &'static str,
             label: &'static str,
             disabled: bool,
             run: fn(&mut UpdateService, &mut Context<UpdateService>)| {
                let service = service.clone();
                Button::new(id)
                    .label(label)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| service.update(cx, run))
            };
        let choices = Self::choices(
            theme,
            channel,
            &[
                (Channel::Stable, "Stable", "channel-stable"),
                (Channel::Beta, "Beta", "channel-beta"),
            ],
            |_, choice, cx| {
                if let Some(service) = UpdateService::global(cx) {
                    service.update(cx, |s, cx| s.choose(choice, cx));
                }
            },
            cx,
        );
        let channel_hint = if channel == Channel::Beta {
            "Beta updates are experimental builds for testing."
        } else {
            "Switching to stable does not downgrade a newer beta."
        };
        let check = action(
            "check-update",
            "Check for updates",
            busy || ready,
            UpdateService::refresh,
        );
        let controls = card(theme)
            .child(row(
                concat!("Veil ", env!("CARGO_PKG_VERSION")),
                Some(
                    "Updates are downloaded over HTTPS and signature-verified before installation.",
                ),
                check,
                true,
                theme,
            ))
            .child(row(
                "Update channel",
                Some(channel_hint),
                choices,
                false,
                theme,
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(controls)
            .child(muted(
                "Installation is blocked while a session is open.",
                theme,
            ))
            .when(downloading, |d| {
                d.when_some(progress, |d, fraction| {
                    d.child(
                        div()
                            .h(px(5.))
                            .rounded_full()
                            .bg(theme.surface_sunken)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(theme.accent)
                                    .w(gpui::relative(fraction)),
                            ),
                    )
                })
            })
            .when(!message.is_empty(), |d| d.child(muted(message, theme)))
            .children(
                completion
                    .as_ref()
                    .map(|result| muted(result.message.clone(), theme)),
            )
            .children(candidate.as_ref().map(|info| {
                card(theme)
                    .p(px(16.))
                    .gap(px(10.))
                    .child(format!("Veil {}", info.version))
                    .children(info.pub_date.clone().map(|date| muted(date, theme)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .when(downloading, |d| {
                                d.child(action(
                                    "cancel-update",
                                    "Cancel download",
                                    false,
                                    UpdateService::cancel,
                                ))
                            })
                            .when(ready, |d| {
                                d.child(
                                    action(
                                        "install-update",
                                        "Install update and restart",
                                        blocked.is_some(),
                                        UpdateService::install,
                                    )
                                    .primary(),
                                )
                            })
                            .when(!ready && !downloading, |d| {
                                d.child(
                                    action(
                                        "download-update",
                                        "Download update",
                                        busy,
                                        UpdateService::download,
                                    )
                                    .primary(),
                                )
                            }),
                    )
                    .children(blocked.map(|reason| muted(reason, theme)))
                    .when(!info.notes.is_empty(), |d| {
                        d.child(
                            div()
                                .id("update-notes")
                                .max_h(px(144.))
                                .overflow_y_scroll()
                                .child(muted(info.notes.clone(), theme)),
                        )
                    })
            }))
            .when(candidate.is_some() || completion.is_some(), |d| {
                d.child(action(
                    "dismiss-update",
                    "Dismiss",
                    busy,
                    UpdateService::dismiss,
                ))
            })
            .into_any_element()
    }
}
