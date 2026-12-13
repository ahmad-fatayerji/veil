//! The smooth caret in text fields (the document title, names, links,
//! search): gpui-component inputs hand their caret to [`CaretPainter`], which
//! moves and pulses it like the editor's caret.

use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{fill, point, px, size, App, Bounds, ContentMask, EntityId, Pixels};
use gpui_component::input::{CaretPaint, CaretPainter};
use veil_editor::FieldCaret;

/// Follows the "Smooth cursor" preference, with the editor's
/// [`veil_editor::SmoothCaret`].
pub fn apply(smooth: bool, cx: &mut App) {
    cx.set_global(veil_editor::SmoothCaret(smooth));
    if smooth {
        if !cx.has_global::<CaretPainter>() {
            cx.set_global(painter());
        }
    } else if cx.has_global::<CaretPainter>() {
        cx.remove_global::<CaretPainter>();
    }
}

fn painter() -> CaretPainter {
    // Only a focused field shows a caret, so one slot is enough: another
    // field taking focus starts afresh where its own caret is.
    let slot: RefCell<Option<(EntityId, FieldCaret)>> = RefCell::new(None);
    CaretPainter(Rc::new(move |paint: &CaretPaint, window, cx| {
        let mut slot = slot.borrow_mut();
        let Some((caret, field)) = paint.caret else {
            // The next focus starts where the caret is, not where it was.
            if slot
                .as_ref()
                .is_some_and(|(input, _)| *input == paint.input)
            {
                *slot = None;
            }
            return;
        };
        let now = Instant::now();
        // Relative to the field, so a field that moves carries its caret.
        let target = Bounds::new(
            point(caret.left() - field.left(), caret.top() - field.top()),
            caret.size,
        );
        let title = cx
            .try_global::<crate::app::MainWindow>()
            .and_then(|main| main.workspace.upgrade())
            .is_some_and(|workspace| {
                workspace
                    .read(cx)
                    .selected()
                    .is_some_and(|tab| tab.title_input.entity_id() == paint.input)
            });
        let target = if title {
            veil_editor::document_caret(target, px(crate::screens::document::TITLE_FONT_SIZE))
        } else {
            target
        };
        let motion = match &mut *slot {
            Some((input, motion)) if *input == paint.input => motion,
            other => &mut other.insert((paint.input, FieldCaret::at(target, now))).1,
        };
        let (bar, alpha, _) = motion.step(target, now);
        let bar = Bounds::new(
            point(field.left() + bar.left(), field.top() + bar.top()),
            bar.size,
        );
        window.with_content_mask(Some(ContentMask { bounds: field }), |window| {
            if title {
                veil_editor::paint_document_caret(
                    window,
                    bar,
                    cx.global::<crate::theme::Theme>().fg,
                    alpha,
                );
            } else {
                window.paint_quad(fill(
                    snap(bar, window.scale_factor()),
                    paint.color.opacity(alpha),
                ));
            }
        });
        // Moving or pulsing, the caret changes every frame while it shows.
        window.request_animation_frame();
    }))
}

/// Whole device pixels across, as the built-in caret is drawn.
fn snap(bar: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let x = (bar.origin.x * scale).round() / scale;
    let width = (bar.size.width * scale).round().max(px(1.)) / scale;
    Bounds::new(point(x, bar.origin.y), size(width, bar.size.height))
}
