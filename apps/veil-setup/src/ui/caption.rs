//! The window's own title strip: a drag area, then minimize and close. On
//! Windows these are non-client hit-test areas, so the system runs them, as
//! in `apps/veil/src/shell/window_controls.rs`.

use gpui::{div, px, InteractiveElement, IntoElement, ParentElement, Styled, WindowControlArea};
use veil_theme::Theme;

/// Segoe Fluent Icons, the font Windows 11 draws its own caption buttons with.
const GLYPHS: &str = "Segoe Fluent Icons";

pub fn caption(theme: &Theme) -> impl IntoElement {
    let button = |id: &'static str, glyph: &'static str, area: WindowControlArea, close: bool| {
        let (hover_bg, hover_fg) = if close {
            (theme.caption_close, gpui::white())
        } else {
            (theme.hover, theme.fg)
        };
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family(GLYPHS)
            .text_size(px(10.))
            .text_color(theme.fg_muted)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .window_control_area(area)
            .child(glyph)
    };
    div()
        .flex()
        .flex_none()
        .h(px(32.))
        .w_full()
        .child(
            div()
                .id("drag")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(button(
            "minimize",
            "\u{E921}",
            WindowControlArea::Min,
            false,
        ))
        .child(button("close", "\u{E8BB}", WindowControlArea::Close, true))
}
