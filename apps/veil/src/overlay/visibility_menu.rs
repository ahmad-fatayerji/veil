//! The overlay's right-click menu (`useVisibilityMenu`): one item that
//! hides the overlay. It is drawn inside the overlay window, so it shares
//! the window's capture exclusion.

use gpui::{
    anchored, deferred, div, prelude::*, px, AnyElement, Context, Entity, KeyDownEvent,
    MouseButton, Pixels, Point,
};

use super::{Overlay, OverlayView};
use crate::{
    theme::Theme,
    ui::{icon, IconName},
};

pub(super) fn render(
    at: Point<Pixels>,
    overlay: &Entity<Overlay>,
    theme: &Theme,
    focus: &gpui::FocusHandle,
    cx: &mut Context<OverlayView>,
) -> AnyElement {
    let overlay = overlay.clone();
    deferred(
        anchored().position(at).snap_to_window().child(
            div()
                .id("overlay-visibility-menu")
                .debug_selector(|| "overlay-visibility-menu".into())
                .min_w(px(160.))
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface_raised)
                .shadow_md()
                .track_focus(focus)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "escape" | "tab") {
                        this.close_menu(cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("overlay-hide")
                        .debug_selector(|| "overlay-hide".into())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .text_color(theme.fg)
                        .hover(|d| d.bg(theme.hover))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close_menu(cx);
                            overlay.update(cx, |o, cx| o.set_visible(false, cx));
                        }))
                        .child(icon(IconName::EyeOff, 16., theme.fg))
                        .child("Hide overlay"),
                ),
        ),
    )
    .with_priority(1)
    .into_any_element()
}
