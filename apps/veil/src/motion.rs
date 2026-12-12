//! Veil's motion: the durations and curve of tokens.css (`--dur-fast`,
//! `--dur`, `--ease-out`), enter animations and hover transitions.
//!
//! Everything here goes through gpui's `AnimationExt`, which renders the end
//! state without scheduling frames when `App::reduce_motion` is set (see
//! [`sync_reduce_motion`]). Animations are enter-only: gpui has no unmount
//! hook, so closing stays instant.

use std::time::{Duration, Instant};

use gpui::{
    point, px, Animation, AnimationElement, AnimationExt as _, App, ElementId, Entity, IntoElement,
    Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, SpringAnimation,
    SpringConfig, Styled, Window,
};

/// `--dur-fast`.
pub const FAST: Duration = Duration::from_millis(120);
/// `--dur`.
pub const BASE: Duration = Duration::from_millis(180);

/// A critically damped spring that settles in about `FAST`: no overshoot.
const CONTROL: SpringConfig = SpringConfig::new(1000., 63.25, 1.);

/// The faster of the two edges in a morph: critically damped, like
/// [`CONTROL`].
pub const LEAD: SpringConfig = CONTROL;
/// The slower, trailing edge: it catches up a moment later, so a moving
/// selection stretches toward its target and settles back to size.
pub const TRAIL: SpringConfig = SpringConfig::new(420., 41., 1.);

/// `--ease-out`: `cubic-bezier(0.2, 0, 0, 1)`.
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.2, 0., 0., 1., t)
}

/// The y of a CSS cubic-bezier at x = `t`.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * a + 6. * u * s * (b - a) + 3. * s * s * (1. - b)
    };
    // Newton's method on x(s) = t, falling back to bisection.
    let mut s = t;
    for _ in 0..8 {
        let error = curve(x1, x2, s) - t;
        if error.abs() < 1e-5 {
            return curve(y1, y2, s);
        }
        let d = slope(x1, x2, s);
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - error / d).clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..24 {
        s = (lo + hi) / 2.;
        if curve(x1, x2, s) < t {
            lo = s;
        } else {
            hi = s;
        }
    }
    curve(y1, y2, s)
}

/// An `--ease-out` animation of `duration` that starts after `delay`.
pub fn enter(duration: Duration, delay: Duration) -> Animation {
    let total = duration + delay;
    let start = delay.as_secs_f32() / total.as_secs_f32();
    Animation::new(total).with_easing(move |t| {
        if t <= start {
            0.
        } else {
            ease_out((t - start) / (1. - start))
        }
    })
}

/// Fades `element` in once it is first rendered.
pub fn fade_in<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> AnimationElement<E> {
    element.with_animation(id, enter(BASE, Duration::ZERO), |e, t| e.opacity(t))
}

/// Fades `element` in while it rises `distance` pixels into place, after
/// `delay` (for staggered lists).
pub fn rise_in<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
    distance: f32,
    delay: Duration,
) -> AnimationElement<E> {
    element.with_animation(id, enter(BASE, delay), move |e, t| {
        e.relative().top(px(distance * (1. - t))).opacity(t)
    })
}

/// Fades `element` in while it slides `distance` pixels in from the right
/// (negative: from the left).
pub fn slide_in_x<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
    distance: f32,
) -> AnimationElement<E> {
    element.with_animation(id, enter(BASE, Duration::ZERO), move |e, t| {
        e.relative().left(px(distance * (1. - t))).opacity(t)
    })
}

/// Whether an element is hovered, kept across frames under `key`.
#[derive(Clone)]
pub struct Hover(Entity<bool>);

impl Hover {
    /// The hover state of the element keyed `key` (unique within the view).
    pub fn of(key: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        Self(window.use_keyed_state(key, cx, |_, _| false))
    }

    pub fn hovered(&self, cx: &App) -> bool {
        *self.0.read(cx)
    }

    /// The listener to pass to `on_hover`.
    pub fn listener(&self) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let state = self.0.clone();
        move |hovered, _, cx| {
            let hovered = *hovered;
            state.update(cx, |s, cx| {
                if *s != hovered {
                    *s = hovered;
                    cx.notify();
                }
            });
        }
    }

    /// A spring from 0 (rest) to 1 (hovered), for `with_spring`.
    pub fn spring(&self, cx: &App) -> SpringAnimation<f32> {
        toward(self.hovered(cx))
    }
}

/// A quick, non-overshooting spring toward 1 when `on`, else 0. Use it for
/// colour transitions between two states (hover, selected, pressed).
pub fn toward(on: bool) -> SpringAnimation<f32> {
    SpringAnimation::new(CONTROL).to(if on { 1. } else { 0. })
}

/// How quickly a wheel scroll catches up: the gap to the target shrinks by
/// e each `SCROLL_TAU`, so a notch is all but done in about 150 ms.
const SCROLL_TAU: f32 = 0.05;

/// A vertical scroller that glides to where mouse-wheel notches send it
/// instead of jumping a notch at a time. Anything finer passes straight
/// through to gpui: pixel deltas from precision touchpads and touchscreens,
/// and the fractions of a line that other touchpads and free-spinning wheels
/// send on Windows, which are already smooth.
///
/// Track [`SmoothScroll::handle`] on the scroller, call [`SmoothScroll::wheel`]
/// from `on_scroll` on its content (a child, so it runs before the
/// scroller's own handler) and [`SmoothScroll::step`] at the top of `render`.
#[derive(Default)]
pub struct SmoothScroll {
    handle: ScrollHandle,
    glide: Option<ScrollGlide>,
}

struct ScrollGlide {
    target: Pixels,
    /// The offset the glide last set, to notice the scroller moving under it.
    drawn: Pixels,
    last: Instant,
}

impl SmoothScroll {
    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    /// Back to the top, at once.
    pub fn reset(&mut self) {
        self.glide = None;
        self.handle.set_offset(Point::default());
    }

    /// Takes a wheel notch: returns true when it is handled here, so the
    /// caller stops it reaching the scroller.
    pub fn wheel(&mut self, event: &ScrollEvent, window: &Window, cx: &App) -> bool {
        let notch = match event.delta {
            ScrollDelta::Lines(lines) => lines.y.abs() >= 1.,
            ScrollDelta::Pixels(_) => false,
        };
        if cx.reduce_motion() || !notch || event.source == ScrollSource::Touch {
            self.glide = None;
            return false;
        }
        let delta = event.delta.pixel_delta(window.line_height()).y;
        let current = self.handle.offset().y;
        // Notches in quick succession add up; anything else that moved the
        // scroller since (a drag, a key) starts afresh from where it is.
        let from = match &self.glide {
            Some(glide) if glide.drawn == current => glide.target,
            _ => current,
        };
        let target = (from + delta).clamp(-self.handle.max_offset().y, px(0.));
        if target == current {
            self.glide = None;
            return false;
        }
        self.glide = Some(ScrollGlide {
            target,
            drawn: current,
            last: Instant::now(),
        });
        true
    }

    /// Moves one frame toward the target and asks for another until there.
    pub fn step(&mut self, window: &Window) {
        let Some(glide) = &mut self.glide else {
            return;
        };
        let offset = self.handle.offset();
        if offset.y != glide.drawn {
            self.glide = None;
            return;
        }
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(glide.last).as_secs_f32();
        glide.last = now;
        let gap = glide.target - offset.y;
        let next = if gap.abs() < px(0.5) {
            glide.target
        } else {
            offset.y + gap * (1. - (-elapsed / SCROLL_TAU).exp())
        };
        self.handle.set_offset(point(offset.x, next));
        glide.drawn = next;
        if next == glide.target {
            self.glide = None;
        } else {
            window.request_animation_frame();
        }
    }
}

/// Turns animation off when Windows has "Animation effects" off.
pub fn sync_reduce_motion(cx: &mut App) {
    cx.set_reduce_motion(!veil_platform::animations_enabled());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_matches_the_css_curve() {
        assert_eq!(ease_out(0.), 0.);
        assert!((ease_out(1.) - 1.).abs() < 1e-4);
        // cubic-bezier(0.2, 0, 0, 1) is steep early: past 0.8 by the midpoint.
        assert!(ease_out(0.5) > 0.8);
        let mut last = 0.;
        for i in 1..=20 {
            let v = ease_out(i as f32 / 20.);
            assert!(v >= last, "monotonic at {i}");
            last = v;
        }
    }
}
