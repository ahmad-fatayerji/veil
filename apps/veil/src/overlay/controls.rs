//! Settings → Overlay (`OverlayControls` in 1.x `overlay/Controls.tsx`).

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, SharedString, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    input::{Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
    Disableable as _,
};
use veil_platform::{
    overlay_settings::{Formatting, OverlaySettings},
    CaptureSupport,
};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Window,
    Text,
    Font,
    Width,
    Height,
}

impl Field {
    const ALL: [Self; 5] = [
        Self::Window,
        Self::Text,
        Self::Font,
        Self::Width,
        Self::Height,
    ];

    fn value(self, settings: &OverlaySettings) -> u32 {
        match self {
            Self::Window => percent(settings.opacity) as u32,
            Self::Text => percent(settings.text_opacity) as u32,
            Self::Font => settings.font_size,
            Self::Width => settings.width,
            Self::Height => settings.height,
        }
    }
}

pub struct ControlsState {
    inputs: [Entity<InputState>; Field::ALL.len()],
    editing: Option<(Field, u32)>,
    opacity: Entity<SliderState>,
    text: Entity<SliderState>,
    font: Entity<SliderState>,
    /// Text minus window opacity, in percent, captured when linking.
    gap: f32,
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
        let inputs = Field::ALL.map(|field| {
            let digits = match field {
                Field::Window | Field::Text => 3,
                Field::Font => 2,
                Field::Width | Field::Height => 4,
            };
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(field.value(&settings).to_string())
                    .validate(move |s, _| {
                        s.len() <= digits && s.bytes().all(|b| b.is_ascii_digit())
                    })
            });
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |s, input, event: &InputEvent, window, cx| {
                    let controls = s.overlay_controls_mut();
                    match event {
                        InputEvent::Focus => {
                            if let Some(overlay) = Overlay::global(cx) {
                                controls.editing =
                                    Some((field, field.value(overlay.read(cx).settings())));
                            }
                            input.update(cx, |i, cx| i.select_all(window, cx));
                        }
                        InputEvent::PressEnter { .. } => window.blur(cx),
                        InputEvent::Blur => {
                            if controls.editing.is_some_and(|(active, _)| active == field) {
                                controls.finish_edit(window, cx);
                            }
                        }
                        InputEvent::Change => return,
                    }
                    cx.notify();
                },
            ));
            input
        });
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
                s.overlay_controls().sync_inputs(&settings, window, cx);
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
            inputs,
            editing: None,
            gap: percent(settings.text_opacity) - percent(settings.opacity),
            opacity,
            text,
            font,
            retried_shortcuts: false,
            _subscriptions: subscriptions,
        }
    }

    fn sync_inputs(&self, settings: &OverlaySettings, window: &mut Window, cx: &mut App) {
        for field in Field::ALL {
            if self.editing.is_some_and(|(active, _)| active == field) {
                continue;
            }
            let input = &self.inputs[field as usize];
            let value = field.value(settings).to_string();
            if input.read(cx).value().as_ref() != value {
                input.update(cx, |i, cx| i.set_value(value, window, cx));
            }
        }
    }

    pub(crate) fn cancel_edit(&mut self, window: &mut Window, cx: &mut App) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        if let Some(overlay) = Overlay::global(cx) {
            self.sync_inputs(&overlay.read(cx).settings().clone(), window, cx);
        }
        window.blur(cx);
        true
    }

    pub(crate) fn finish_edit(&mut self, window: &mut Window, cx: &mut App) {
        let Some((field, original)) = self.editing.take() else {
            return;
        };
        let Some(overlay) = Overlay::global(cx) else {
            return;
        };
        let text = self.inputs[field as usize].read(cx).value();
        if let Some(value) = text.parse::<u32>().ok().filter(|v| *v != original) {
            match field {
                Field::Window => self.changed(Range::Opacity, value.min(100) as f32, cx),
                Field::Text => self.changed(Range::Text, value.min(100) as f32, cx),
                Field::Font => self.changed(Range::Font, value as f32, cx),
                Field::Width => overlay.update(cx, |o, cx| o.resize(Some(value), None, cx)),
                Field::Height => overlay.update(cx, |o, cx| o.resize(None, Some(value), cx)),
            }
            self.finish_drag(cx);
        }
        self.sync_inputs(&overlay.read(cx).settings().clone(), window, cx);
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

    fn number(&self, field: Field, theme: &Theme) -> AnyElement {
        let label = match field {
            Field::Window => "Window opacity, percent",
            Field::Text => "Text opacity, percent",
            Field::Font => "Font size, pixels",
            Field::Width => "Overlay width, pixels",
            Field::Height => "Overlay height, pixels",
        };
        let (width, unit) = match field {
            Field::Window | Field::Text => (28., "%"),
            Field::Font => (21., " px"),
            Field::Width | Field::Height => (36., ""),
        };
        let input = self.inputs[field as usize].clone();
        let focused = self.editing.is_some_and(|(active, _)| active == field);
        let (border, fill) = (theme.border, theme.hover_fill(1.));
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(24.))
            .px(px(4.))
            .rounded(px(5.))
            .border_1()
            .border_color(border.opacity(0.))
            .when(focused, |d| d.border_color(theme.accent).bg(fill))
            .when(!focused, |d| {
                d.hover(move |s| s.bg(fill).border_color(border))
            })
            .when(focused, |d| {
                d.on_mouse_down_out(|_, window, cx| window.blur(cx))
            })
            .cursor_text()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(if focused { theme.fg } else { theme.fg_muted })
            .child(
                Input::new(&input)
                    .aria_label(label)
                    .appearance(false)
                    .p_0()
                    .h(px(20.))
                    .w(px(width))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(if focused { theme.fg } else { theme.fg_muted })
                    .map(|i| {
                        if !unit.is_empty() {
                            i.text_right()
                        } else {
                            i.text_center()
                        }
                    }),
            )
            .when(!unit.is_empty(), |d| {
                d.child(div().child(unit).on_mouse_down(
                    gpui::MouseButton::Left,
                    move |_, window, cx| {
                        input.update(cx, |i, cx| i.focus(window, cx));
                    },
                ))
            })
            .into_any_element()
    }
}

fn range_row(
    label: &'static str,
    description: Option<String>,
    output: AnyElement,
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
                .items_center()
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .child(output),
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
    window: &mut Window,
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
    let error = o.error().cloned().or_else(|| o.warning.clone());
    let shortcut_warning = o.shortcut_warning.clone();
    let visible = settings.visible;
    let linked = settings.opacity_linked;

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

    let (glyph, action, tint) = if linked {
        (IconName::Link2, "Unlink opacities", theme.accent)
    } else {
        (IconName::Link2Off, "Link opacities", theme.fg_muted)
    };
    let link = Button::new("overlay-link")
        .custom(
            ButtonCustomVariant::new(cx)
                .color(tint.opacity(if linked { 0.8 } else { 0.4 }))
                .foreground(tint)
                .hover(tint.opacity(0.24))
                .active(tint.opacity(0.32)),
        )
        .size(px(32.))
        .rounded(px(8.))
        .icon(icon(glyph, 18., tint))
        .accessibility_label(action)
        .tooltip(action)
        .on_click(cx.listener(|s: &mut SettingsView, _, _, cx| {
            s.overlay_controls_mut().toggle_link(cx);
            cx.notify();
        }));
    let divider_color = if linked {
        theme.accent.opacity(0.55)
    } else {
        theme.border
    };
    let divider = || div().w(px(1.)).flex_1().bg(divider_color);
    let appearance = group("Appearance", theme).child(
        card(theme)
            .child(
                div()
                    .flex()
                    .items_center()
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
                            state.number(Field::Window, theme),
                            &state.opacity,
                            "overlay-opacity",
                            theme,
                        )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .self_stretch()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(divider())
                            .child(div().debug_selector(|| "overlay-link".into()).child(link))
                            .child(divider()),
                    )
                    .child(
                        div().flex_1().min_w_0().child(range_row(
                            "Text opacity",
                            Some(
                                if linked {
                                    "Linked with window"
                                } else {
                                    "Text only"
                                }
                                .into(),
                            ),
                            state.number(Field::Text, theme),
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
                        state.number(Field::Font, theme),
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
                        // A saved Toolbar choice also opens the selection menu.
                        match settings.formatting {
                            Formatting::None => Formatting::None,
                            _ => Formatting::Bubble,
                        },
                        &[
                            (Formatting::Bubble, "On selection", "format-bubble"),
                            (Formatting::None, "Shortcuts only", "format-none"),
                        ],
                        |_, choice, cx| {
                            if let Some(overlay) = Overlay::global(cx) {
                                overlay.update(cx, |o, cx| {
                                    let _ = o.update(|s| s.formatting = choice, cx);
                                });
                            }
                        },
                        window,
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
                .flex_wrap()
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
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(theme.fg_muted)
                        .flex()
                        .items_center()
                        .child(state.number(Field::Width, theme))
                        .child("×")
                        .child(state.number(Field::Height, theme))
                        .child("px"),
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
            "The control panel remains capturable. Results vary by capture tool and mode, so check a recording before relying on it.",
            theme,
        ));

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
