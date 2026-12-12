//! Settings → Overlay (`OverlayControls` in 1.x `overlay/Controls.tsx`).

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, SharedString, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
    Disableable as _,
};
use veil_platform::{overlay_settings::Formatting, CaptureSupport};

use super::Overlay;
use crate::{
    settings::{card, group, muted, row, SettingsView},
    theme::Theme,
    ui::ButtonExt as _,
    ui::{icon, IconName},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Range {
    Opacity,
    Text,
    Font,
}

pub struct ControlsState {
    opacity: Entity<SliderState>,
    text: Entity<SliderState>,
    font: Entity<SliderState>,
    /// Text minus window opacity, in percent, captured when linking.
    gap: f32,
    capture_open: bool,
    retried_shortcuts: bool,
    _subscriptions: Vec<Subscription>,
}

fn percent(value: f64) -> f32 {
    (value * 100.).round() as f32
}

impl ControlsState {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let settings = Overlay::global(cx).map(|o| o.read(cx).settings().clone());
        let settings = settings.unwrap_or_default();
        let slider = |min: f32, max: f32, step: f32, value: f32, cx: &mut Context<SettingsView>| {
            cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(step)
                    .default_value(value)
            })
        };
        let opacity = slider(0., 100., 1., percent(settings.opacity), cx);
        let text = slider(0., 100., 1., percent(settings.text_opacity), cx);
        let font = slider(12., 48., 2., settings.font_size as f32, cx);
        let mut subscriptions = Vec::new();
        for (state, range) in [
            (&opacity, Range::Opacity),
            (&text, Range::Text),
            (&font, Range::Font),
        ] {
            subscriptions.push(cx.subscribe_in(
                state,
                window,
                move |s: &mut SettingsView, _, event: &SliderEvent, _, cx| {
                    let controls = s.overlay_controls_mut();
                    match event {
                        SliderEvent::Change(value) => controls.changed(range, value.start(), cx),
                        SliderEvent::Release(_) => controls.finish_drag(cx),
                    }
                },
            ));
        }
        if let Some(overlay) = Overlay::global(cx) {
            // Keep the sliders on the saved values (Reset, rejected values).
            subscriptions.push(cx.observe_in(&overlay, window, |s, overlay, window, cx| {
                let settings = overlay.read(cx).settings().clone();
                s.overlay_controls_mut().show(
                    percent(settings.opacity),
                    percent(settings.text_opacity),
                    settings.font_size as f32,
                    window,
                    cx,
                );
                cx.notify();
            }));
        }
        Self {
            gap: percent(settings.text_opacity) - percent(settings.opacity),
            opacity,
            text,
            font,
            capture_open: false,
            retried_shortcuts: false,
            _subscriptions: subscriptions,
        }
    }

    fn show(&self, opacity: f32, text: f32, font: f32, window: &mut Window, cx: &mut App) {
        for (state, value) in [
            (&self.opacity, opacity),
            (&self.text, text),
            (&self.font, font),
        ] {
            if state.read(cx).value().start() != value {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
    }

    fn changed(&self, range: Range, value: f32, cx: &mut App) {
        let Some(overlay) = Overlay::global(cx) else {
            return;
        };
        overlay.update(cx, |o, cx| {
            let mut next = o.settings().clone();
            let opacity = |v: f32| f64::from(v.round().clamp(0., 100.)) / 100.;
            match range {
                Range::Font => next.font_size = value.round().clamp(12., 48.) as u32,
                Range::Opacity => {
                    next.opacity = opacity(value);
                    if next.opacity_linked {
                        next.text_opacity = opacity(value + self.gap);
                    }
                }
                Range::Text => {
                    next.text_opacity = opacity(value);
                    if next.opacity_linked {
                        next.opacity = opacity(value - self.gap);
                    }
                }
            }
            if &next != o.settings() {
                o.preview = Some(next);
                cx.notify();
            }
        });
    }

    // A drag can also end by leaving the page before mouse-up.
    pub(crate) fn finish_drag(&self, cx: &mut App) {
        let Some(overlay) = Overlay::global(cx) else {
            return;
        };
        overlay.update(cx, |o, cx| {
            let Some(preview) = o.preview.take() else {
                return;
            };
            let mut next = o.settings.clone();
            next.opacity = preview.opacity;
            next.text_opacity = preview.text_opacity;
            next.font_size = preview.font_size;
            if next != o.settings {
                let _ = o.update(|s| *s = next, cx);
            }
        });
    }

    fn toggle_link(&mut self, cx: &mut App) {
        let Some(overlay) = Overlay::global(cx) else {
            return;
        };
        let s = overlay.read(cx).settings().clone();
        self.gap = percent(s.text_opacity) - percent(s.opacity);
        let _ = overlay.update(cx, |o, cx| {
            o.update(|s| s.opacity_linked = !s.opacity_linked, cx)
        });
    }
}

fn range_row(
    label: &'static str,
    description: Option<String>,
    output: String,
    slider: &Entity<SliderState>,
    id: &'static str,
    theme: &Theme,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .px(px(16.))
        .pt(px(12.))
        .pb(px(16.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.fg_muted)
                        .child(output),
                ),
        )
        .children(description.map(|d| muted(d, theme)))
        .child(
            div()
                .debug_selector(move || id.into())
                .child(Slider::new(slider).accessibility_label(label)),
        )
}

pub fn render(
    view: &SettingsView,
    theme: &Theme,
    _window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let Some(overlay) = Overlay::global(cx) else {
        return muted("The overlay is unavailable.", theme).into_any_element();
    };
    let state = view.overlay_controls();
    let o = overlay.read(cx);
    let settings = o.settings().clone();
    let capture = o.capture().clone();
    let recovery = o.recovery_available();
    let unsupported = o.capture_support() == CaptureSupport::Unsupported;
    let capture_test = o.capture_test();
    let error = o.error().cloned().or_else(|| o.warning.clone());
    let shortcut_warning = o.shortcut_warning.clone();
    let visible = settings.visible;
    let linked = settings.opacity_linked;
    let pct = |v: f64| format!("{}%", percent(v) as i32);

    let ov = overlay.clone();
    let heading = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Desktop overlay"),
                )
                .child(muted("Your document in a window above other apps.", theme)),
        )
        .child(
            div().debug_selector(|| "overlay-visibility".into()).child(
                Button::new("overlay-visibility")
                    .sized()
                    .icon(icon(
                        if visible {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                        16.,
                        theme.fg,
                    ))
                    .label(if visible {
                        "Hide overlay"
                    } else {
                        "Show overlay"
                    })
                    .on_click(move |_, _, cx| ov.update(cx, |o, cx| o.toggle_visible(cx))),
            ),
        );

    let link = cx.listener(|s: &mut SettingsView, _, _, cx| {
        s.overlay_controls_mut().toggle_link(cx);
        cx.notify();
    });
    let appearance = group("Appearance", theme).child(
        card(theme)
            .child(
                div()
                    .flex()
                    .items_end()
                    .child(
                        div().flex_1().min_w_0().child(range_row(
                            "Window opacity",
                            Some(
                                if linked {
                                    "Linked with text"
                                } else {
                                    "Background only"
                                }
                                .into(),
                            ),
                            pct(settings.opacity),
                            &state.opacity,
                            "overlay-opacity",
                            theme,
                        )),
                    )
                    .child(
                        div().pb(px(12.)).child(
                            Button::new("overlay-link")
                                .ghost()
                                .icon(icon(
                                    if linked {
                                        IconName::Link2
                                    } else {
                                        IconName::Unlink2
                                    },
                                    14.,
                                    if linked { theme.accent } else { theme.fg_muted },
                                ))
                                .tooltip(if linked {
                                    "Unlink opacities"
                                } else {
                                    "Link opacities"
                                })
                                .on_click(link),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .border_l_1()
                            .border_color(if linked {
                                theme.accent.opacity(0.55)
                            } else {
                                theme.border
                            })
                            .child(range_row(
                                "Text opacity",
                                Some(
                                    if linked {
                                        "Linked with window"
                                    } else {
                                        "Text only"
                                    }
                                    .into(),
                                ),
                                pct(settings.text_opacity),
                                &state.text,
                                "overlay-text-opacity",
                                theme,
                            )),
                    ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(range_row(
                        "Font size",
                        None,
                        format!("{} px", settings.font_size),
                        &state.font,
                        "overlay-font-size",
                        theme,
                    )),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.border)
                    .py(px(12.))
                    .px(px(16.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child("Formatting controls"),
                    )
                    .child(muted("Shortcuts and Markdown typing always work.", theme))
                    .child(SettingsView::choices(
                        theme,
                        settings.formatting,
                        &[
                            (Formatting::Bubble, "On selection", "format-bubble"),
                            (Formatting::Toolbar, "Toolbar", "format-toolbar"),
                            (Formatting::None, "Shortcuts only", "format-none"),
                        ],
                        |_, choice, cx| {
                            if let Some(overlay) = Overlay::global(cx) {
                                overlay.update(cx, |o, cx| {
                                    let _ = o.update(|s| s.formatting = choice, cx);
                                });
                            }
                        },
                        cx,
                    )),
            ),
    );

    let (top, through) = (overlay.clone(), overlay.clone());
    let behavior = group("Window behavior", theme)
        .child(
            card(theme)
                .child(row(
                    "Always on top",
                    Some("Keep the overlay above other windows."),
                    Switch::new("overlay-on-top")
                        .checked(settings.always_on_top)
                        .on_click(move |on: &bool, _, cx| {
                            let on = *on;
                            let _ = top.update(cx, |o, cx| o.update(|s| s.always_on_top = on, cx));
                        }),
                    true,
                    theme,
                ))
                .child(row(
                    "Click-through",
                    Some("Send clicks to the window underneath. Turn off to edit."),
                    div()
                        .debug_selector(|| "overlay-click-through".into())
                        .child(
                            Switch::new("overlay-click-through")
                                .checked(settings.click_through)
                                .disabled(!recovery && !settings.click_through)
                                .on_click(move |on: &bool, _, cx| {
                                    let on = *on;
                                    let _ = through
                                        .update(cx, |o, cx| o.update(|s| s.click_through = on, cx));
                                }),
                        ),
                    false,
                    theme,
                ))
                .when(!recovery, |d| {
                    d.child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(theme.border)
                            .child(muted(
                                "Recovery shortcut unavailable. Click-through is disabled.",
                                theme,
                            )),
                    )
                }),
        )
        .child({
            let (restore, reset) = (overlay.clone(), overlay.clone());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    Button::new("overlay-restore")
                        .sized()
                        .label("Restore interaction")
                        .on_click(move |_, _, cx| {
                            restore.update(cx, |o, cx| o.restore_controls(cx));
                        }),
                )
                .child(
                    Button::new("overlay-reset")
                        .sized()
                        .ghost()
                        .icon(icon(IconName::RotateCcw, 14., theme.fg))
                        .label("Reset position & size")
                        .on_click(move |_, _, cx| reset.update(cx, |o, cx| o.reset_position(cx))),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.fg_muted)
                        .child(format!("{} × {} px", settings.width, settings.height)),
                )
        })
        .child(muted(
            "Drag the overlay header to move it, or an edge to resize.",
            theme,
        ));

    let exclusion = overlay.clone();
    let capture_section = group("Screen capture", theme)
        .child(
            card(theme)
                .child(row(
                    "Capture exclusion",
                    Some("Exclude the overlay from compatible captures."),
                    div().debug_selector(|| "overlay-capture".into()).child(
                        Switch::new("overlay-capture")
                            .checked(settings.capture_exclusion)
                            .disabled(unsupported && !settings.capture_exclusion)
                            .on_click(move |on: &bool, _, cx| {
                                let on = *on;
                                let _ = exclusion
                                    .update(cx, |o, cx| o.update(|s| s.capture_exclusion = on, cx));
                            }),
                    ),
                    true,
                    theme,
                ))
                .child(
                    div()
                        .debug_selector(|| "overlay-capture-status".into())
                        .px(px(16.))
                        .py(px(12.))
                        .border_t_1()
                        .border_color(theme.border)
                        .child(muted(capture.message.clone(), theme)),
                ),
        )
        .child(muted(
            "The control panel remains capturable. Results vary by tool and mode; test before sharing.",
            theme,
        ))
        .child(
            div()
                .id("capture-disclosure")
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .child("Capture compatibility test")
                .child(icon(
                    if state.capture_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    16.,
                    theme.fg_muted,
                ))
                .on_click(cx.listener(|s: &mut SettingsView, _, _, cx| {
                    let c = s.overlay_controls_mut();
                    c.capture_open = !c.capture_open;
                    cx.notify();
                })),
        )
        .when(state.capture_open, |d| {
            let (test, check, reapply) = (overlay.clone(), overlay.clone(), overlay.clone());
            let steps = [
                "Show the test card. It temporarily replaces the overlay document on this device.",
                "With exclusion off, record or share the screen containing the overlay. Confirm the card appears in the recorded output or on another device.",
                "Enable exclusion and repeat with the same tool and mode. Compare the actual output, not just your desktop or the native status.",
                "Record your Windows build, tool version, capture mode and result: excluded, visible, blank/black or not tested. Repeat after changing tools or modes.",
            ];
            d.child(
                card(theme)
                    .p(px(16.))
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Check your capture mode"),
                    )
                    .children(steps.iter().enumerate().map(|(i, step)| {
                        div()
                            .flex()
                            .gap(px(8.))
                            .text_size(px(13.))
                            .child(format!("{}.", i + 1))
                            .child(div().flex_1().child(*step))
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                Button::new("capture-test").sized()
                                    .label(if capture_test {
                                        "Return to document"
                                    } else {
                                        "Show test card"
                                    })
                                    .on_click(move |_, _, cx| {
                                        test.update(cx, |o, cx| o.set_capture_test(!capture_test, cx))
                                    }),
                            )
                            .child(
                                Button::new("capture-check").sized()
                                    .ghost()
                                    .label("Recheck native setting")
                                    .on_click(move |_, _, cx| {
                                        check.update(cx, |o, cx| o.recheck_capture(false, cx))
                                    }),
                            )
                            .when(
                                settings.capture_exclusion || capture.status == "error",
                                |d| {
                                    d.child(
                                        Button::new("capture-reapply").sized()
                                            .ghost()
                                            .label("Reapply setting")
                                            .on_click(move |_, _, cx| {
                                                reapply
                                                    .update(cx, |o, cx| o.recheck_capture(true, cx))
                                            }),
                                    )
                                },
                            ),
                    )
                    .child(muted(
                        "A confirmed native setting does not certify OBS, Teams, Discord or every capture method. A visible or black card means this mode did not exclude it as expected.",
                        theme,
                    )),
            )
        });

    div()
        .flex()
        .flex_col()
        .gap(px(24.))
        .child(heading)
        .children(error.map(|e: SharedString| {
            div()
                .debug_selector(|| "overlay-error".into())
                .text_size(px(13.))
                .text_color(theme.danger)
                .child(e)
        }))
        .children(shortcut_warning.map(|message| {
            card(theme)
                .px(px(16.))
                .py(px(12.))
                .gap(px(8.))
                .child(div().text_size(px(13.)).text_color(theme.warning).child(message))
                .child(
                    div().flex().items_center().gap(px(12.))
                        .child(div().flex_1().min_w_0().child(muted(
                            if state.retried_shortcuts {
                                "Still unavailable. Quit other copies of Veil or change your keybinds."
                            } else {
                                "Quit any other copies of Veil, then retry."
                            }, theme)))
                        .child(Button::new("retry-shortcuts").sized().label("Retry").on_click(
                            cx.listener(|view: &mut SettingsView, _, _, cx| {
                                view.overlay_controls_mut().retried_shortcuts = true;
                                crate::shortcuts::retry_missing(cx);
                                cx.notify();
                            })
                        )),
                )
        }))
        .child(appearance)
        .child(behavior)
        .child(capture_section)
        .into_any_element()
}
