use super::*;
use crate::updates::{Channel, Stage, UpdateService};

impl SettingsView {
    pub(super) fn updates(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(service) = UpdateService::global(cx) else {
            return muted("Updates are unavailable in preview.", theme).into_any_element();
        };
        let state = service.read(cx);
        let busy = state.busy();
        let ready = state.stage == Stage::ReadyToInstall;
        let downloading = state.stage == Stage::Downloading;
        let blocked = UpdateService::blocked(cx);
        let channel = state.channel;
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
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(heading("App updates"))
            .child(muted(format!("Veil {}", env!("CARGO_PKG_VERSION")), theme))
            .child(
                card(theme)
                    .child(row(
                        "Update channel",
                        Some(if channel == Channel::Beta {
                            "Beta updates are experimental builds for testing."
                        } else {
                            "Receive stable releases."
                        }),
                        choices,
                        true,
                        theme,
                    ))
                    .child(row(
                        "Check for updates",
                        Some("Veil checks automatically every six hours."),
                        action(
                            "check-update",
                            "Check now",
                            busy || ready,
                            UpdateService::refresh,
                        ),
                        false,
                        theme,
                    )),
            )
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
                                    "Cancel",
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
                    .child(muted(info.notes.clone(), theme))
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
