use std::time::{Duration, SystemTime};

use gpui::{relative, SpringAnimation, SpringConfig};
use gpui_component::spinner::Spinner;

use super::*;
use crate::{
    screens::start::brand_tile,
    ui::ButtonExt as _,
    ui::{callout, chip, link, Disclosure, IconButton, Tone},
    updates::{
        notes::{self, Kind},
        Channel, Stage, UpdateInfo, UpdateService,
    },
};

/// `2026-10-23T13:40:15Z` → `October 23, 2026`.
fn release_date(rfc3339: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let date = rfc3339.get(..10)?;
    let mut parts = date.split('-').map(|p| p.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let name = MONTHS.get(month.checked_sub(1)? as usize)?;
    Some(format!("{name} {day}, {year}"))
}

/// How long ago `then` was, in words.
fn ago(then: SystemTime) -> String {
    let seconds = SystemTime::now()
        .duration_since(then)
        .unwrap_or_default()
        .as_secs();
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.)
}

impl SettingsView {
    pub(super) fn updates(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(heading("About & updates"))
            .child(group("Updates", theme).child(self.update_controls(theme, window, cx)))
            .child(
                group("About Veil", theme)
                    .debug_selector(|| "about-veil".into())
                    .child(
                        card(theme)
                            .p(px(16.))
                            .flex_row()
                            .items_center()
                            .gap(px(16.))
                            .child(brand_tile(40., theme))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Veil"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_x(px(4.))
                                            .text_size(px(13.))
                                            .text_color(theme.fg_muted)
                                            .child(concat!(
                                                "Version ",
                                                env!("VEIL_APP_VERSION"),
                                                " · Developed by"
                                            ))
                                            .child(link(
                                                "developer",
                                                "Ahmad Fatayerji",
                                                theme,
                                                |_, _, cx| {
                                                    cx.open_url("https://ahmadfatayerji.com")
                                                },
                                            )),
                                    ),
                            ),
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
                                    .sized()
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

    fn update_controls(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(service) = UpdateService::global(cx) else {
            return muted("Updates are unavailable in preview.", theme).into_any_element();
        };
        let state = service.read(cx);
        let stage = state.stage;
        let busy = state.busy();
        let ready = stage == Stage::ReadyToInstall;
        let channel = state.channel;
        let offer = state.stable_offer.clone();
        let returning = state.returning;
        let waiting = channel == Channel::Stable && UpdateService::prerelease() && !returning;
        let candidate = state.candidate.clone();
        let completion = state.completion.clone();
        let message = state.message.clone();
        let checked_at = state.checked_at;
        let progress = state.progress;
        let bytes = state.bytes;
        let blocked = UpdateService::blocked(cx);
        let action =
            |id: &'static str,
             label: &'static str,
             disabled: bool,
             run: fn(&mut UpdateService, &mut Context<UpdateService>)| {
                let service = service.clone();
                Button::new(id)
                    .sized()
                    .label(label)
                    .off(disabled, theme)
                    .on_click(move |_, _, cx| service.update(cx, run))
            };

        // What the updater is doing, in one line.
        let version = candidate.as_ref().map(|c| c.version.to_string());
        let (glyph, text, tone): (AnyElement, String, Tone) = match stage {
            Stage::Checking => (
                Spinner::new()
                    .small()
                    .color(theme.fg_muted)
                    .into_any_element(),
                "Checking for updates…".into(),
                Tone::Neutral,
            ),
            Stage::Launching => (
                Spinner::new()
                    .small()
                    .color(theme.accent)
                    .into_any_element(),
                "Starting the installer…".into(),
                Tone::Accent,
            ),
            Stage::Failed => (
                icon(IconName::CircleAlert, 14., theme.danger).into_any_element(),
                if message.is_empty() {
                    "The update check failed.".into()
                } else {
                    message.clone()
                },
                Tone::Danger,
            ),
            Stage::Downloading => (
                icon(IconName::Download, 14., theme.accent).into_any_element(),
                format!("Downloading Veil {}…", version.clone().unwrap_or_default()),
                Tone::Accent,
            ),
            Stage::ReadyToInstall if !state.install_error.is_empty() => (
                icon(IconName::CircleAlert, 14., theme.danger).into_any_element(),
                state.install_error.clone(),
                Tone::Danger,
            ),
            Stage::ReadyToInstall => (
                icon(IconName::CircleCheck, 14., theme.success).into_any_element(),
                format!(
                    "Veil {} is ready to install",
                    version.clone().unwrap_or_default()
                ),
                Tone::Success,
            ),
            Stage::Available => (
                icon(IconName::CircleArrowUp, 14., theme.accent).into_any_element(),
                format!("Veil {} is available", version.clone().unwrap_or_default()),
                Tone::Accent,
            ),
            Stage::Idle if waiting && offer.is_none() => (
                icon(IconName::Info, 14., theme.fg_muted).into_any_element(),
                "Waiting for a newer stable release".into(),
                Tone::Neutral,
            ),
            Stage::Idle => match checked_at {
                Some(at) => (
                    icon(IconName::CircleCheck, 14., theme.success).into_any_element(),
                    format!("You’re up to date · Checked {}", ago(at)),
                    Tone::Success,
                ),
                None => (
                    icon(IconName::Info, 14., theme.fg_muted).into_any_element(),
                    if message.is_empty() {
                        "Veil checks for updates every 6 hours.".into()
                    } else {
                        message.clone()
                    },
                    Tone::Neutral,
                ),
            },
        };
        let status = div()
            .id(SharedString::from(format!("update-status-{text}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(13.))
            .text_color(if tone == Tone::Danger {
                theme.danger
            } else {
                theme.fg_muted
            })
            .child(glyph)
            .child(div().min_w_0().child(text));
        let check = Button::new("check-update")
            .sized()
            .icon(icon(IconName::RefreshCw, 14., theme.fg))
            .loading(stage == Stage::Checking)
            .label(if stage == Stage::Failed && candidate.is_none() {
                "Try again"
            } else {
                "Check for updates"
            })
            .off(busy || ready || returning || offer.is_some(), theme)
            .on_click({
                let service = service.clone();
                move |_, _, cx| service.update(cx, UpdateService::refresh)
            });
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
            window,
            cx,
        );
        let channel_hint = if channel == Channel::Beta {
            "Beta updates are experimental builds for testing."
        } else {
            "Stable releases are recommended for everyday use."
        };
        let summary = card(theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .p(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(concat!("Veil ", env!("VEIL_APP_VERSION"))),
                                    )
                                    .child(chip(
                                        if channel == Channel::Beta {
                                            "Beta"
                                        } else {
                                            "Stable"
                                        },
                                        theme,
                                    )),
                            )
                            .child(status),
                    )
                    .child(div().flex_none().child(check)),
            )
            .child(row(
                "Update channel",
                Some(channel_hint),
                choices,
                false,
                theme,
            ));

        let mut column = div().flex().flex_col().gap(px(12.)).child(summary);

        if let Some(info) = offer {
            let warning = format!(
                "You're running Veil {}. Stable {} is older and may lack beta features. Veil will back up settings and recovery data before installation.",
                env!("VEIL_APP_VERSION"), info.version
            );
            let switch = action(
                "switch-stable",
                "Switch to Stable",
                busy,
                UpdateService::switch_now,
            );
            let wait = action(
                "wait-stable",
                "Wait for next stable release",
                busy,
                UpdateService::wait_for_stable,
            );
            let cancel = action("cancel-switch", "Cancel", busy, UpdateService::dismiss);
            let prompt = card(theme)
                .p(px(16.))
                .gap(px(10.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Switch to Stable?"),
                )
                .child(muted(warning, theme))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(switch.primary())
                        .child(wait)
                        .child(cancel.ghost()),
                );
            return column.child(prompt).into_any_element();
        }
        if waiting && candidate.is_none() && !busy {
            column = column.child(
                div().flex().child(
                    Button::new("return-stable")
                        .sized()
                        .label("Review stable release")
                        .on_click({
                            let service = service.clone();
                            move |_, _, cx| {
                                service.update(cx, |s, cx| s.choose(Channel::Stable, cx))
                            }
                        }),
                ),
            );
        }

        if let Some(result) = completion.as_ref().filter(|_| candidate.is_none()) {
            let tone = if result.success {
                Tone::Success
            } else {
                Tone::Danger
            };
            column = column.child(motion::rise_in(
                "update-completion",
                callout(
                    tone,
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(div().flex_1().child(result.message.clone()))
                        .child(
                            IconButton::new("dismiss-update", IconName::X)
                                .small()
                                .tooltip("Dismiss")
                                .disabled(busy)
                                .on_click({
                                    let service = service.clone();
                                    move |_, _, cx| service.update(cx, UpdateService::dismiss)
                                }),
                        ),
                    theme,
                ),
                -6.,
                Duration::ZERO,
            ));
        }

        if let Some(info) = candidate {
            let downloading = stage == Stage::Downloading;
            let mut actions = div().flex().flex_col().gap(px(10.));
            if downloading {
                let fraction = progress.unwrap_or(0.);
                let detail = match bytes {
                    (done, Some(total)) if total > 0 => format!(
                        "{}% · {} of {}",
                        (fraction * 100.).round() as u32,
                        megabytes(done),
                        megabytes(total)
                    ),
                    (done, _) => format!("{} downloaded", megabytes(done)),
                };
                let accent = theme.accent;
                actions = actions.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .h(px(6.))
                                .w_full()
                                .rounded_full()
                                .bg(theme.surface_sunken)
                                .child(
                                    div().h_full().rounded_full().bg(accent).with_spring(
                                        "update-progress",
                                        SpringAnimation::new(SpringConfig::new(170., 26., 1.))
                                            .to(fraction),
                                        |d, v: f32| d.w(relative(v.clamp(0., 1.))),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme.fg_muted)
                                        .child(detail),
                                )
                                .child(
                                    action("cancel-update", "Cancel", false, UpdateService::cancel)
                                        .ghost()
                                        .small(),
                                ),
                        ),
                );
            } else if ready {
                actions = actions
                    .child(Self::hint(
                        IconName::CircleCheck,
                        theme.fg_muted,
                        "Downloaded and signature-verified. Veil restarts to finish installing.",
                        theme,
                    ))
                    .child(
                        div().flex().child(
                            action(
                                "install-update",
                                if returning {
                                    "Install stable and restart"
                                } else {
                                    "Install and restart"
                                },
                                blocked.is_some(),
                                UpdateService::install,
                            )
                            .primary(),
                        ),
                    );
            } else {
                if stage == Stage::Failed && !message.is_empty() {
                    actions = actions.child(callout(Tone::Danger, message.clone(), theme));
                }
                actions = actions.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            action(
                                "download-update",
                                if stage == Stage::Failed {
                                    "Try again"
                                } else {
                                    "Download update"
                                },
                                busy,
                                UpdateService::download,
                            )
                            .primary()
                            .icon(icon(
                                IconName::Download,
                                14.,
                                theme.on_accent,
                            )),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.fg_muted)
                                .child("Signature-verified before it can be installed."),
                        ),
                );
            }
            if let Some(reason) =
                blocked.filter(|_| matches!(stage, Stage::Available | Stage::ReadyToInstall))
            {
                actions = actions.child(Self::hint(IconName::Info, theme.fg_muted, reason, theme));
            }
            column = column.child(motion::rise_in(
                "update-candidate",
                self.candidate_card(&info, actions, busy, &service, theme, window, cx),
                -8.,
                Duration::ZERO,
            ));
        }
        column.into_any_element()
    }

    /// A quiet line under the actions: a small icon and muted text.
    fn hint(
        glyph: IconName,
        color: Hsla,
        text: impl Into<SharedString>,
        theme: &Theme,
    ) -> gpui::Div {
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(theme.fg_muted)
            .child(div().pt(px(2.)).child(icon(glyph, 14., color)))
            .child(div().flex_1().min_w_0().child(text.into()))
    }

    #[allow(clippy::too_many_arguments)]
    fn candidate_card(
        &self,
        info: &UpdateInfo,
        actions: gpui::Div,
        busy: bool,
        service: &Entity<UpdateService>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let service = service.clone();
        card(theme)
            .p(px(16.))
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    // The new release wears the app's own icon, as a store listing would.
                    .child(brand_tile(36., theme).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("Veil {}", info.version)),
                            )
                            .children(
                                info.pub_date
                                    .as_deref()
                                    .and_then(release_date)
                                    .map(|date| muted(format!("Released {date}"), theme)),
                            ),
                    )
                    .child(
                        IconButton::new("dismiss-update", IconName::X)
                            .small()
                            .tooltip("Not now")
                            .disabled(busy)
                            .on_click(move |_, _, cx| service.update(cx, UpdateService::dismiss)),
                    ),
            )
            .child(actions)
            .children(self.release_notes(&info.notes, theme, window, cx))
    }

    /// The changelog: new features and fixes first, the rest folded away.
    fn release_notes(
        &self,
        text: &str,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let parsed = notes::parse(text);
        if parsed.is_empty() {
            return None;
        }
        let other_open = window.use_keyed_state("notes-other-open", cx, |_, _| false);
        let show_other = *other_open.read(cx);
        let item_row = |index: usize, item: &notes::Item, bullet: Hsla| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .py(px(3.))
                .text_size(px(13.))
                .line_height(px(20.))
                .child(
                    div()
                        .flex_none()
                        .mt(px(7.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(bullet),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(6.))
                        .gap_y(px(2.))
                        // Bound the text itself so long subjects wrap before the metadata.
                        .child(
                            div()
                                .min_w_0()
                                .max_w_full()
                                .whitespace_normal()
                                .child(item.text.clone()),
                        )
                        .children(item.scope.clone().map(|scope| {
                            chip(scope, theme)
                                .flex_col()
                                .items_stretch()
                                .max_w_full()
                                .h_auto()
                                .min_h(px(18.))
                                .line_height(px(16.))
                                .whitespace_normal()
                        }))
                        .children(item.pr.map(|number| {
                            link(
                                SharedString::from(format!("pr-{index}-{number}")),
                                format!("#{number}"),
                                theme,
                                move |_, _, cx| cx.open_url(&notes::pull_request_url(number)),
                            )
                            .text_size(px(12.))
                        })),
                )
        };
        let mut body = div().flex().flex_col().gap(px(14.)).children(
            parsed
                .intro
                .iter()
                .map(|line| muted(line.clone(), theme).into_any_element()),
        );
        let mut index = 0;
        for section in &parsed.sections {
            let color = theme.fg_muted;
            let rows: Vec<_> = section
                .items
                .iter()
                .map(|item| {
                    index += 1;
                    item_row(index, item, color.opacity(0.5)).into_any_element()
                })
                .collect();
            if section.kind == Kind::Other {
                let toggle = other_open.clone();
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            Disclosure::new(
                                "notes-other",
                                format!("{} ({})", section.kind.title(), section.items.len()),
                                show_other,
                            )
                            .on_toggle(move |_, _, cx| {
                                toggle.update(cx, |open, cx| {
                                    *open = !*open;
                                    cx.notify();
                                })
                            }),
                        )
                        .when(show_other, |d| {
                            d.child(motion::rise_in(
                                "notes-other-body",
                                div().flex().flex_col().pl(px(4.)).children(rows),
                                -4.,
                                Duration::ZERO,
                            ))
                        }),
                );
            } else {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .whitespace_normal()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color)
                                .child(section.kind.title().to_owned()),
                        )
                        .child(div().flex().flex_col().pl(px(4.)).children(rows)),
                );
            }
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .pt(px(14.))
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("What’s new"),
                )
                // Settings owns scrolling, including over expanded release notes.
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_release_dates_in_words() {
        assert_eq!(
            release_date("2026-10-23T13:40:15.493Z").as_deref(),
            Some("October 23, 2026")
        );
        assert_eq!(release_date("2026-13-01T00:00:00Z"), None);
        assert_eq!(release_date("soon"), None);
    }

    #[test]
    fn sizes_and_ages_read_naturally() {
        assert_eq!(megabytes(28_416_000), "27.1 MB");
        assert_eq!(ago(SystemTime::now()), "just now");
        assert_eq!(
            ago(SystemTime::now() - Duration::from_secs(5 * 60 + 3)),
            "5 min ago"
        );
    }
}
