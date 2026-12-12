//! Small shared pieces: icons, keyboard hints.

use gpui::{div, px, Div, Hsla, IntoElement, ParentElement, SharedString, Styled};
use gpui_component::Icon;
pub use gpui_kit_assets::IconName;

use crate::theme::Theme;

pub fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

/// `.kbd`: a keyboard shortcut hint.
pub fn kbd(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_sunken)
        .text_color(theme.fg_muted)
        .text_size(px(11.))
        .child(text.into())
}

pub fn separator(theme: &Theme, height: f32) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .w(px(1.))
        .h(px(height))
        .mx(px(6.))
        .bg(theme.border)
}
