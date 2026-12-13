//! The editor's scroll position, shared with a scrollbar outside it.
//!
//! The editor scrolls itself (it lays out only the lines around the
//! viewport), so a scrollbar cannot use a gpui scroll handle. Each prepaint
//! publishes where the viewport is here; a scrollbar reads it and asks for a
//! new top, which the next prepaint applies.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::{px, App, Bounds, Pixels, ScrollDelta, ScrollEvent, ScrollSource, Window};

#[derive(Default)]
struct State {
    bounds: Cell<Bounds<Pixels>>,
    top: Cell<Pixels>,
    content: Cell<Pixels>,
    requested: Cell<Option<Pixels>>,
    /// The content height when a thumb drag began: line heights still being
    /// measured must not move the thumb under the pointer.
    dragging: Cell<Option<Pixels>>,
}

/// A handle on an [`crate::Editor`]'s scroll position, from
/// [`crate::Editor::scroll`].
#[derive(Clone, Default)]
pub struct EditorScroll(Rc<State>);

impl EditorScroll {
    /// The editor's bounds at its last prepaint.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.bounds.get()
    }

    /// The top of the viewport in the document, including any requested top
    /// not yet applied.
    pub fn top(&self) -> Pixels {
        self.0.requested.get().unwrap_or(self.0.top.get())
    }

    /// The document's height with its padding. Lines not yet shaped count at
    /// an estimate, so this settles as you scroll.
    pub fn content_height(&self) -> Pixels {
        self.0.dragging.get().unwrap_or(self.0.content.get())
    }

    /// Scrolls the viewport's top to `top` at the next paint (clamped there).
    /// The caller notifies the view that renders the editor.
    pub fn request_top(&self, top: Pixels) {
        self.0.requested.set(Some(top));
    }

    pub fn start_drag(&self) {
        self.0.dragging.set(Some(self.0.content.get()));
    }

    pub fn end_drag(&self) {
        self.0.dragging.set(None);
    }

    pub(crate) fn take_request(&self) -> Option<Pixels> {
        self.0.requested.take()
    }

    pub(crate) fn publish(&self, bounds: Bounds<Pixels>, top: Pixels, content: Pixels) {
        self.0.bounds.set(bounds);
        self.0.top.set(top);
        self.0.content.set(content);
    }
}

/// How quickly a wheel scroll catches up: the gap to the target shrinks by
/// e each `SCROLL_TAU`, so a notch is all but done in about 150 ms.
const SCROLL_TAU: f32 = 0.05;

/// Mouse-wheel easing shared by settings and the virtualized document.
/// Positions are measured down from the top of the content.
#[derive(Default)]
pub struct WheelGlide {
    glide: Option<ScrollGlide>,
}

struct ScrollGlide {
    target: Pixels,
    /// The offset the glide last set, to notice the scroller moving under it.
    drawn: Pixels,
    last: Instant,
}

impl WheelGlide {
    pub fn cancel(&mut self) {
        self.glide = None;
    }

    /// Returns false for direct input, which the caller handles immediately.
    pub fn wheel(
        &mut self,
        event: &ScrollEvent,
        line_height: Pixels,
        current: Pixels,
        max_top: Pixels,
        cx: &App,
    ) -> bool {
        let notch = match event.delta {
            ScrollDelta::Lines(lines) => lines.y.abs() >= 1.,
            ScrollDelta::Pixels(_) => false,
        };
        if cx.reduce_motion() || !notch || event.source == ScrollSource::Touch {
            self.glide = None;
            return false;
        }
        let delta = event.delta.pixel_delta(line_height).y;
        // Notches in quick succession add up; anything else that moved the
        // scroller since (a drag, a key) starts afresh from where it is.
        let (from, last) = match &self.glide {
            Some(glide) if glide.drawn == current => (glide.target, glide.last),
            _ => (current, Instant::now()),
        };
        let target = (from - delta).clamp(px(0.), max_top.max(px(0.)));
        if target == current {
            return self.glide.take().is_some();
        }
        self.glide = Some(ScrollGlide {
            target,
            drawn: current,
            last,
        });
        true
    }

    /// Advance before layout. A jump from another input ends the animation.
    pub fn step(&mut self, current: Pixels, window: &Window) -> Option<Pixels> {
        let glide = self.glide.as_mut()?;
        if current != glide.drawn {
            self.cancel();
            return None;
        }
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(glide.last).as_secs_f32();
        glide.last = now;
        let gap = glide.target - current;
        let next = if gap.abs() < px(0.5) {
            glide.target
        } else {
            current + gap * (1. - (-elapsed / SCROLL_TAU).exp())
        };
        glide.drawn = next;
        if next == glide.target {
            self.glide = None;
        } else {
            window.request_animation_frame();
        }
        Some(next)
    }
}
