//! The workspace prompt (`Dialog` with `prompt.choices` in workspace.tsx).

use gpui::{
    div, px, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};

use crate::{
    theme::{self, Theme},
    ui::{icon, IconName},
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
    div()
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
        .child(
            div()
                .id("modal-card")
                .occlude()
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
                            div()
                                .id("modal-close")
                                .size(px(32.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .hover(|s| s.bg(theme.hover))
                                .child(icon(IconName::X, 18., theme.fg_muted))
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
        )
}

pub fn render(prompt: &Prompt, theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement {
    let buttons = prompt.choices.iter().map(|&(choice, label)| {
        let button = Button::new(label).label(label);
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
        .gap(px(16.))
        .child(div().text_size(px(14.)).child(prompt.message.clone()))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(8.))
                .children(buttons),
        )
        .into_any_element();
    modal(
        &prompt.title,
        body,
        |w, _, cx| w.resolve_prompt(Choice::Cancel, cx),
        theme,
        cx,
    )
}
