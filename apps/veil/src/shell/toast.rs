//! Transient notices and errors (`Banner` toasts in workspace.tsx).

use gpui::{
    div, px, App, ClickEvent, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window,
};

use crate::{
    theme::Theme,
    ui::{icon, IconName},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Danger,
}

pub fn render(
    id: &'static str,
    text: SharedString,
    tone: Tone,
    theme: &Theme,
    action: Option<gpui::AnyElement>,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, border) = match tone {
        Tone::Info => (theme.accent_soft, theme.accent.opacity(0.25)),
        Tone::Danger => (
            theme.surface.blend(theme.danger.opacity(0.08)),
            theme.danger.opacity(0.3),
        ),
    };
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(8.))
        .px(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .shadow_md()
        .text_size(px(13.))
        .child(div().flex_1().child(text))
        .children(action)
        .child(
            div()
                .id(id)
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(theme.hover))
                .child(icon(IconName::X, 14., theme.fg_muted))
                .on_click(on_dismiss),
        )
}
