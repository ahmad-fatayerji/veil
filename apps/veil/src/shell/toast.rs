//! Transient notices and errors (`Banner` toasts in workspace.tsx).

use gpui::{div, px, App, ClickEvent, IntoElement, ParentElement, SharedString, Styled, Window};

use crate::{
    motion,
    theme::Theme,
    ui::{icon, IconButton, IconName},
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
    let (color, glyph) = match tone {
        Tone::Info => (theme.accent, IconName::Info),
        Tone::Danger => (theme.danger, IconName::CircleAlert),
    };
    let toast = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(8.))
        .pl(px(12.))
        .pr(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(color.opacity(0.3))
        .bg(theme.surface_raised.blend(color.opacity(0.1)))
        .shadow_lg()
        .text_size(px(13.))
        .child(icon(glyph, 16., color))
        .child(div().flex_1().min_w_0().child(text.clone()))
        .children(action)
        .child(
            IconButton::new(id, IconName::X)
                .small()
                .tooltip("Dismiss")
                .on_click(on_dismiss),
        );
    // Each new message rises in from the status bar.
    motion::rise_in(
        SharedString::from(format!("{id}-{text}")),
        toast,
        12.,
        std::time::Duration::ZERO,
    )
}
