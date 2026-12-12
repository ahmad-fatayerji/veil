//! Settings → Keybinds (`dialogs/KeybindSettings.tsx`).

use gpui::{
    div, prelude::FluentBuilder, px, AnyElement, Context, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    Disableable,
};

use super::{card, heading, muted, row, SettingsView};
use crate::{
    app::AppDirs,
    keybinds::{shortcut_from_keystroke, KeybindAction, Keybinds},
    theme::Theme,
    ui::kbd,
    ui::ButtonExt as _,
};
use gpui_component::tooltip::ManagedTooltipExt as _;

/// Recording state for the Keybinds section.
pub struct KeybindState {
    /// The action listening for a new shortcut.
    pub(crate) recording: Option<KeybindAction>,
    pub(crate) focus: FocusHandle,
    pub(crate) status: SharedString,
    pub(crate) error: Option<SharedString>,
}

impl KeybindState {
    pub(crate) fn new(cx: &mut Context<SettingsView>) -> Self {
        Self {
            recording: None,
            focus: cx.focus_handle(),
            status: SharedString::default(),
            error: None,
        }
    }
}

impl SettingsView {
    pub fn recording(&self) -> Option<KeybindAction> {
        self.keys.recording
    }

    pub fn keybind_error(&self) -> Option<&str> {
        self.keys.error.as_deref()
    }

    pub fn keybind_status(&self) -> &str {
        &self.keys.status
    }

    /// Starts (or stops) listening for `action`'s new shortcut.
    pub fn record(&mut self, action: KeybindAction, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.recording = (self.keys.recording != Some(action)).then_some(action);
        self.keys.error = None;
        self.keys.status = SharedString::default();
        if self.keys.recording.is_some() {
            window.focus(&self.keys.focus, cx);
        }
        cx.notify();
    }

    /// Saves to `overlay.json` and applies at once (no restart).
    fn save_keybinds(&mut self, next: Keybinds, cx: &mut Context<Self>) {
        self.keys.recording = None;
        self.keys.error = None;
        self.keys.status = SharedString::default();
        let dir = cx.global::<AppDirs>().config.clone();
        // Global shortcuts move first: a taken one leaves everything as it was.
        if let Err(error) = crate::shortcuts::rebind(&next, cx) {
            self.keys.error = Some(error);
            cx.notify();
            return;
        }
        match next.save(&dir) {
            Ok(()) => {
                cx.set_global(next);
                self.keys.status = "Keybinds saved.".into();
                cx.refresh_windows();
            }
            Err(error) => self.keys.error = Some(error.into()),
        }
        cx.notify();
    }

    pub fn reset_keybind(&mut self, action: KeybindAction, cx: &mut Context<Self>) {
        let mut next = cx.global::<Keybinds>().clone();
        next.set(action, Keybinds::default().get(action).to_owned());
        self.save_keybinds(next, cx);
    }

    pub fn reset_all_keybinds(&mut self, cx: &mut Context<Self>) {
        self.save_keybinds(Keybinds::default(), cx);
    }

    /// The recording key handler (`onKeyDown` on the rebind button).
    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.keys.recording else {
            return;
        };
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "tab" => {
                self.keys.recording = None;
                cx.notify();
                return;
            }
            "escape" => {
                self.keys.recording = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => {}
        }
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        let Some(shortcut) = shortcut_from_keystroke(keystroke) else {
            self.keys.error = Some(crate::keybinds::INVALID.into());
            cx.notify();
            return;
        };
        let bindings = cx.global::<Keybinds>().clone();
        if let Some(conflict) = bindings.conflict(action, &shortcut) {
            self.keys.error =
                Some(format!("{shortcut} is already assigned to {}.", conflict.label()).into());
            cx.notify();
            return;
        }
        let mut next = bindings;
        next.set(action, shortcut);
        self.save_keybinds(next, cx);
    }

    pub(super) fn keybinds(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let bindings = cx.global::<Keybinds>().clone();
        let defaults = Keybinds::default();
        let rows = KeybindAction::ALL
            .into_iter()
            .enumerate()
            .map(|(index, action)| {
                let recording = self.keys.recording == Some(action);
                let current = bindings.get(action).to_owned();
                let label = action.label();
                let rebind = div()
                    .id(("rebind", index))
                    .debug_selector(move || format!("rebind-{index}"))
                    .min_w(px(132.))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if recording {
                        theme.accent
                    } else {
                        theme.border_strong
                    })
                    .bg(theme.surface)
                    .hover(|s| s.bg(theme.hover))
                    .text_size(px(13.))
                    .child(if recording {
                        div().child("Press shortcut...").into_any_element()
                    } else {
                        kbd(current.clone(), theme).into_any_element()
                    })
                    .managed_tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(format!("Rebind {label}: {current}"))
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |s, _, window, cx| s.record(action, window, cx)));
                let reset = Button::new(("reset-keybind", index))
                    .sized()
                    .ghost()
                    .label("Reset")
                    .tooltip(format!("Reset {label}"))
                    .disabled(bindings.get(action) == defaults.get(action))
                    .on_click(cx.listener(move |s, _, _, cx| s.reset_keybind(action, cx)));
                row(
                    action.label(),
                    Some(action.description()),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(rebind)
                        .child(reset),
                    index == 0,
                    theme,
                )
            });
        let status: SharedString = if self.keys.recording.is_some() {
            "Listening for a shortcut. Escape cancels.".into()
        } else {
            self.keys.status.clone()
        };
        div()
            .id("keybind-settings")
            .track_focus(&self.keys.focus)
            .capture_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(heading("Keybinds"))
            .child(muted(
                "Choose a shortcut, then press Ctrl or Alt, optionally with Shift, plus a letter, number, or F1-F12. Press Escape to cancel.",
                theme,
            ))
            .child(card(theme).children(rows))
            .child(
                div().child(
                    Button::new("reset-all-keybinds").sized()
                        .label("Reset all keybinds")
                        .on_click(cx.listener(|s, _, _, cx| s.reset_all_keybinds(cx))),
                ),
            )
            .children(self.keys.error.clone().map(|error| {
                div()
                    .py(px(8.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.danger.opacity(0.3))
                    .bg(theme.surface.blend(theme.danger.opacity(0.08)))
                    .text_size(px(13.))
                    .child(error)
            }))
            .when(!status.is_empty(), |d| d.child(muted(status, theme)))
            .into_any_element()
    }
}
