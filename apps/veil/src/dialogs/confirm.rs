//! The workspace prompt (`Dialog` with `prompt.choices` in workspace.tsx).

use gpui::{
    div, px, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};

use std::time::Duration;

use crate::{
    motion,
    theme::{self, Theme},
    ui::ButtonExt as _,
    ui::{IconButton, IconName},
    workspace::{Choice, Workspace},
};

/// A modal question with buttons; resolving it answers `reply`.
pub struct Prompt {
    pub title: String,
    pub message: String,
    pub choices: Vec<(Choice, &'static str)>,
    pub reply: Option<futures::channel::oneshot::Sender<Choice>>,
}

/// Scrim and a centred card, `.app-dialog` sized.
pub fn modal(
    title: &str,
    body: AnyElement,
    on_close: impl Fn(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) + Copy + 'static,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let scrim = div()
        .id("modal")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.scrim)
        .occlude()
        .child(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .on_click(cx.listener(move |w, _, window, cx| on_close(w, window, cx))),
        )
        .child(motion::rise_in(
            "modal-card-enter",
            div()
                .id("modal-card")
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|w, _, window, cx| w.release_field(window, cx)),
                )
                .max_h(gpui::relative(0.92))
                .overflow_y_scroll()
                .w(px(480.))
                .max_w_full()
                .rounded(px(8.))
                .bg(theme.surface_raised)
                .shadow_lg()
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .pt(px(20.))
                        .px(px(24.))
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(20.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title.to_owned()),
                        )
                        .child(
                            IconButton::new("modal-close", IconName::X)
                                .tooltip("Close")
                                .on_click(
                                    cx.listener(move |w, _, window, cx| on_close(w, window, cx)),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .pt(px(16.))
                        .px(px(24.))
                        .pb(px(24.))
                        .child(body),
                ),
            12.,
            Duration::ZERO,
        ));
    motion::fade_in("modal-enter", scrim)
}

pub fn render(prompt: &Prompt, theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement {
    let buttons = prompt.choices.iter().map(|&(choice, label)| {
        let button = Button::new(label).sized().label(label);
        let button = match choice {
            Choice::Discard | Choice::Overwrite => button.danger(),
            Choice::Save => button.primary(),
            _ => button,
        };
        button.on_click(cx.listener(move |w, _, _, cx| w.resolve_prompt(choice, cx)))
    });
    let body = div()
        .flex()
        .flex_col()
        .gap(px(20.))
        .child(
            div()
                .text_size(px(14.))
                .text_color(theme.fg_muted)
                .child(prompt.message.clone()),
        )
        .child(crate::ui::actions().children(buttons))
        .into_any_element();
    modal(
        &prompt.title,
        body,
        |w, _, cx| w.resolve_prompt(Choice::Cancel, cx),
        theme,
        cx,
    )
}
