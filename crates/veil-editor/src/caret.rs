//! The caret's motion (docs/superpowers/specs/2026-12-12-smooth-caret-design.md):
//! a spring that follows the laid-out caret so it glides as you type, a
//! short tail while it moves sideways, and a soft blink.
//!
//! Only the caret's paint position animates. Text, selection and layout
//! update in the frame of the key press.

use std::time::{Duration, Instant};

use gpui::{point, px, size, Bounds, Global, Pixels, SpringConfig, SpringState};

/// Whether carets glide. The app sets it from its preferences; when it is
/// absent carets glide.
pub struct SmoothCaret(pub bool);

impl Global for SmoothCaret {}

/// Critically damped (no overshoot): within 1 % of a move in about 80 ms.
const SPRING: SpringConfig = SpringConfig::new(6400., 160., 1.);

/// Settled once every axis is this close and this slow.
const EPSILON: f32 = 0.2;

/// The longest frame step. Longer gaps (an idle caret, a slow frame) advance
/// by this much, so a move after idling still starts from where it was.
const MAX_STEP: Duration = Duration::from_millis(16);

/// How far back the tail reaches, as seconds of travel at the current speed.
const TAIL_TIME: f32 = 0.028;

/// The tail never reaches further than this.
const TAIL_MAX: f32 = 24.;

/// How long the soft blink takes to fade.
pub(crate) const BLINK_FADE: Duration = Duration::from_millis(150);

/// One caret's spring along x, top and height.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    x: SpringState,
    top: SpringState,
    height: SpringState,
    at: Instant,
}

/// What to paint for one caret this frame.
pub(crate) struct CaretFrame {
    pub bar: Bounds<Pixels>,
    /// A fading tail behind the bar while it moves sideways: its bounds and
    /// whether the bar is at its right end.
    pub tail: Option<(Bounds<Pixels>, bool)>,
    /// Still moving: another frame is needed.
    pub moving: bool,
}

fn rest(position: f32) -> SpringState {
    SpringState {
        position,
        velocity: 0.,
    }
}

impl Glide {
    pub fn at(target: Bounds<Pixels>) -> Self {
        Self {
            x: rest(f32::from(target.left())),
            top: rest(f32::from(target.top())),
            height: rest(f32::from(target.size.height)),
            at: Instant::now(),
        }
    }

    fn bar(&self, width: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x.position), px(self.top.position)),
            size(width, px(self.height.position.max(1.))),
        )
    }

    /// Moves toward `target` and says what to paint. A vertical jump of more
    /// than four caret heights snaps instead.
    pub fn step(&mut self, target: Bounds<Pixels>, now: Instant) -> CaretFrame {
        let (x, top, height) = (
            f32::from(target.left()),
            f32::from(target.top()),
            f32::from(target.size.height),
        );
        if (top - self.top.position).abs() > 4. * height.max(1.) {
            *self = Self::at(target);
            return CaretFrame {
                bar: target,
                tail: None,
                moving: false,
            };
        }
        let dt = now.saturating_duration_since(self.at).min(MAX_STEP);
        let dt = dt.as_secs_f32();
        self.at = now;
        self.x = SPRING.step(self.x, x, dt);
        self.top = SPRING.step(self.top, top, dt);
        self.height = SPRING.step(self.height, height, dt);
        let settled = SPRING.is_settled(self.x, x, EPSILON)
            && SPRING.is_settled(self.top, top, EPSILON)
            && SPRING.is_settled(self.height, height, EPSILON);
        if settled {
            *self = Self {
                at: now,
                ..Self::at(target)
            };
            return CaretFrame {
                bar: target,
                tail: None,
                moving: false,
            };
        }
        let bar = self.bar(target.size.width);
        // The tail trails sideways motion only; on a line change the bar
        // itself carries the motion.
        let reach = (self.x.velocity * TAIL_TIME).clamp(-TAIL_MAX, TAIL_MAX);
        let tail = (reach.abs() >= 1. && (top - self.top.position).abs() < 1.).then(|| {
            let moving_right = reach > 0.;
            let left = if moving_right {
                bar.left() - px(reach)
            } else {
                bar.right()
            };
            (
                Bounds::new(
                    point(left, bar.top()),
                    size(px(reach.abs()), bar.size.height),
                ),
                moving_right,
            )
        });
        CaretFrame {
            bar,
            tail,
            moving: true,
        }
    }
}

/// The caret's opacity `since` its last blink toggle: fading toward lit or
/// unlit, and whether the fade is still running.
pub(crate) fn blink_alpha(lit: bool, since: Duration) -> (f32, bool) {
    let t = (since.as_secs_f32() / BLINK_FADE.as_secs_f32()).clamp(0., 1.);
    // Smoothstep: soft at both ends.
    let eased = t * t * (3. - 2. * t);
    (if lit { eased } else { 1. - eased }, t < 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(x: f32, top: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(top)), size(px(2.), px(20.)))
    }

    #[test]
    fn glides_toward_the_target_without_overshoot() {
        let start = Instant::now();
        let mut glide = Glide::at(caret(0., 0.));
        let mut last = 0.;
        for i in 1..=6 {
            let frame = glide.step(caret(10., 0.), start + MAX_STEP * i);
            let x = f32::from(frame.bar.left());
            assert!(x >= last && x <= 10., "frame {i}: {x}");
            last = x;
        }
        assert!(last > 9., "nearly there after ~100 ms: {last}");
    }

    #[test]
    fn settles_exactly_on_the_target() {
        let start = Instant::now();
        let mut glide = Glide::at(caret(0., 0.));
        let mut frame = glide.step(caret(10., 0.), start + MAX_STEP);
        for i in 2..60 {
            frame = glide.step(caret(10., 0.), start + MAX_STEP * i);
        }
        assert!(!frame.moving);
        assert_eq!(frame.bar, caret(10., 0.));
    }

    #[test]
    fn far_vertical_jumps_snap() {
        let mut glide = Glide::at(caret(0., 0.));
        let frame = glide.step(caret(40., 400.), Instant::now() + MAX_STEP);
        assert_eq!(frame.bar, caret(40., 400.));
        assert!(!frame.moving);
    }

    #[test]
    fn sideways_motion_leaves_a_tail_behind() {
        let start = Instant::now();
        let mut glide = Glide::at(caret(0., 0.));
        let frame = glide.step(caret(30., 0.), start + MAX_STEP);
        let (tail, moving_right) = frame.tail.expect("a tail while moving");
        assert!(moving_right);
        assert!(tail.right() <= frame.bar.left() + px(0.01));
        assert!(f32::from(tail.size.width) <= TAIL_MAX);
    }

    #[test]
    fn blink_fades_both_ways() {
        assert_eq!(blink_alpha(true, Duration::ZERO), (0., true));
        assert_eq!(blink_alpha(true, BLINK_FADE), (1., false));
        assert_eq!(blink_alpha(false, BLINK_FADE), (0., false));
    }
}
