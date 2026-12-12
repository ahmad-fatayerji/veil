//! Minimize, maximize/restore and close, as `shell/WindowControls.tsx`.
//! On Windows the buttons are non-client hit-test areas, so the system runs
//! them and shows Snap Layouts on the maximize button.

use gpui::{
    canvas, div, point, px, size, App, Bounds, Hsla, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, Pixels, RenderOnce, StatefulInteractiveElement, Styled, Window,
    WindowControlArea,
};

use crate::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Glyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(IntoElement, Default)]
pub struct WindowControls;

impl RenderOnce for WindowControls {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let maximized = window.is_maximized();
        div()
            .flex()
            .flex_shrink_0()
            .h_full()
            .child(button(Glyph::Minimize, cx))
            .child(button(
                if maximized {
                    Glyph::Restore
                } else {
                    Glyph::Maximize
                },
                cx,
            ))
            .child(button(Glyph::Close, cx))
    }
}

fn button(glyph: Glyph, cx: &App) -> impl IntoElement {
    let theme = cx.global::<Theme>();
    let (name, area) = match glyph {
        Glyph::Minimize => ("Minimize", WindowControlArea::Min),
        Glyph::Maximize => ("Maximize", WindowControlArea::Max),
        Glyph::Restore => ("Restore", WindowControlArea::Max),
        Glyph::Close => ("Close window", WindowControlArea::Close),
    };
    let (fg, pressed) = (theme.fg, theme.pressed);
    let (hover_bg, hover_fg) = if glyph == Glyph::Close {
        (theme.caption_close, gpui::white())
    } else {
        (theme.hover, fg)
    };
    let button = div()
        .id(name)
        .w(px(46.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .active(move |s| {
            s.bg(if glyph == Glyph::Close {
                hover_bg
            } else {
                pressed
            })
        })
        .window_control_area(area)
        .child(icon(glyph, fg));
    #[cfg(not(windows))]
    let button = button.on_click(move |_, window, cx| match glyph {
        Glyph::Minimize => window.minimize_window(),
        Glyph::Maximize | Glyph::Restore => window.zoom_window(),
        Glyph::Close => {
            crate::lifecycle::should_close(window, cx);
        }
    });
    button
}

/// The 10×10 strokes of the 1.x SVGs.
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
                Glyph::Maximize => rect(&mut path, at(0.5, 0.5), 9.),
                Glyph::Restore => {
                    path.move_to(at(2.5, 2.5));
                    path.line_to(at(2.5, 0.5));
                    path.line_to(at(9.5, 0.5));
                    path.line_to(at(9.5, 7.5));
                    path.line_to(at(7.5, 7.5));
                    rect(&mut path, at(0.5, 2.5), 7.);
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

fn rect(path: &mut PathBuilder, origin: gpui::Point<Pixels>, side: f32) {
    let s = size(px(side), px(side));
    path.move_to(origin);
    path.line_to(point(origin.x + s.width, origin.y));
    path.line_to(point(origin.x + s.width, origin.y + s.height));
    path.line_to(point(origin.x, origin.y + s.height));
    path.close();
}
