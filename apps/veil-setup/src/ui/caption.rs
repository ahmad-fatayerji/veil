//! The window's own title strip: a drag area, then minimize and close. On
//! Windows these are non-client hit-test areas, so the system runs them. The
//! buttons and their 10×10 strokes match `apps/veil/src/shell/window_controls.rs`.

use gpui::{
    canvas, div, point, px, Bounds, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, StatefulInteractiveElement, Styled, WindowControlArea,
};
use veil_theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Glyph {
    Minimize,
    Close,
}

pub fn caption(theme: &Theme) -> impl IntoElement {
    let button = |glyph: Glyph| {
        let (id, area) = match glyph {
            Glyph::Minimize => ("Minimize", WindowControlArea::Min),
            Glyph::Close => ("Close window", WindowControlArea::Close),
        };
        let (hover_bg, hover_fg) = if glyph == Glyph::Close {
            (theme.caption_close, gpui::white())
        } else {
            (theme.hover, theme.fg)
        };
        let pressed = if glyph == Glyph::Close {
            hover_bg
        } else {
            theme.pressed
        };
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.fg)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .active(move |s| s.bg(pressed))
            .window_control_area(area)
            .child(icon(glyph, theme.fg))
    };
    div()
        .flex()
        .flex_none()
        .h(px(40.))
        .w_full()
        .child(
            div()
                .id("drag")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(button(Glyph::Minimize))
        .child(button(Glyph::Close))
}

/// The 10×10 strokes of the app's caption buttons.
fn icon(glyph: Glyph, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let o = bounds.origin;
            let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
            let mut path = PathBuilder::stroke(px(1.));
            match glyph {
                Glyph::Minimize => {
                    path.move_to(at(0., 5.5));
                    path.line_to(at(10., 5.5));
                }
                Glyph::Close => {
                    path.move_to(at(0., 0.));
                    path.line_to(at(10., 10.));
                    path.move_to(at(10., 0.));
                    path.line_to(at(0., 10.));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(10.))
}
