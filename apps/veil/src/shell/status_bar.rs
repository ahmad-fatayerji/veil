//! The status bar (`shell/StatusBar.tsx`).

use gpui::{div, px, IntoElement, ParentElement, SharedString, Styled};

use crate::{
    theme::Theme,
    ui::{icon, IconName},
};

pub fn render(note: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .h(px(40.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(8.))
        .pb(px(1.))
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.bg)
        .child(
            div()
                .pl(px(8.))
                .min_w_0()
                .truncate()
                .text_color(theme.fg_muted)
                .text_size(px(12.))
                .child(note.into()),
        )
        .child(
            div()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .child(icon(IconName::Settings, 18., theme.fg_muted)),
        )
}
