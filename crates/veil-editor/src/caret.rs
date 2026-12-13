//! The caret's motion (docs/superpowers/specs/2026-12-12-smooth-caret-design.md),
//! modelled on Monkeytype's smooth caret: every move is a 100 ms tween with a
//! gentle ease in and out (anime.js `inOut(1.25)`), restarted from where the
//! caret is drawn whenever it gets a new target. While you type the caret
//! stays lit; once you stop it pulses softly (`caretFlashSmooth`: opacity
//! 0 → 1 → 0 over a second, CSS `ease` on each half).
//!
//! Only the caret's paint position animates. Text, selection and layout
//! update in the frame of the key press.

use std::time::{Duration, Instant};

use gpui::{fill, point, px, size, Bounds, Global, Hsla, Pixels, Window};

/// Keep the title and body caret centred on their respective lines. Only
/// the painted bar changes, leaving hit testing and IME geometry untouched.
pub fn document_caret(line: Bounds<Pixels>, font_size: Pixels) -> Bounds<Pixels> {
    let height = (font_size * 1.2).min(line.size.height);
    let top = line.top() + (line.size.height - height) / 2.;
    Bounds::new(point(line.left(), top), size(px(2.), height))
}

/// Preserve fractional positions throughout a glide, including at high DPI.
pub fn paint_document_caret(window: &mut Window, bar: Bounds<Pixels>, color: Hsla, alpha: f32) {
    if alpha > 0. {
        window.paint_quad(fill(bar, color.opacity(alpha)).corner_radii(bar.size.width / 2.));
    }
}

/// Whether carets glide. The app sets it from its preferences; when it is
/// absent carets glide.
pub struct SmoothCaret(pub bool);

impl Global for SmoothCaret {}

/// One move (Monkeytype's default "medium" speed).
const MOVE: Duration = Duration::from_millis(100);

/// The caret stays lit this long after the last key or move.
pub(crate) const HOLD: Duration = Duration::from_millis(500);

/// One full pulse: dark, lit, dark.
const PULSE: Duration = Duration::from_millis(1000);

/// One caret's tween.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    started: Instant,
}

/// What to paint for one caret this frame.
pub(crate) struct CaretFrame {
    pub bar: Bounds<Pixels>,
    /// Still moving: another frame is needed.
    pub moving: bool,
}

/// anime.js `inOut(1.25)`: a power curve, soft at both ends.
fn in_out(t: f32) -> f32 {
    const POWER: f32 = 1.25;
    if t < 0.5 {
        (2. * t).powf(POWER) / 2.
    } else {
        1. - (2. - 2. * t).powf(POWER) / 2.
    }
}

fn lerp(a: Pixels, b: Pixels, t: f32) -> Pixels {
    a + (b - a) * t
}

impl Glide {
    pub fn at(target: Bounds<Pixels>) -> Self {
        Self {
            from: target,
            to: target,
            started: Instant::now(),
        }
    }

    /// Where the caret is drawn at `now`.
    fn position(&self, now: Instant) -> (Bounds<Pixels>, bool) {
        let t = now.saturating_duration_since(self.started).as_secs_f32() / MOVE.as_secs_f32();
        if self.from == self.to || t >= 1. {
            return (self.to, false);
        }
        let e = in_out(t.max(0.));
        let bar = Bounds::new(
            point(
                lerp(self.from.left(), self.to.left(), e),
                lerp(self.from.top(), self.to.top(), e),
            ),
            size(
                lerp(self.from.size.width, self.to.size.width, e),
                lerp(self.from.size.height, self.to.size.height, e),
            ),
        );
        (bar, true)
    }

    /// Heads for `target` and says what to paint. A new target restarts the
    /// tween from where the caret is drawn now. A vertical jump of more than
    /// four caret heights (a click far away, Ctrl+End) snaps instead.
    pub fn step(&mut self, target: Bounds<Pixels>, now: Instant) -> CaretFrame {
        if target != self.to {
            let (here, _) = self.position(now);
            let far = (target.top() - here.top()).abs() > target.size.height * 4.;
            *self = if far {
                Self {
                    from: target,
                    to: target,
                    started: now,
                }
            } else {
                Self {
                    from: here,
                    to: target,
                    started: now,
                }
            };
        }
        let (bar, moving) = self.position(now);
        CaretFrame { bar, moving }
    }
}

/// The caret of a text field outside the editor (a title, a name, a link),
/// moving and pulsing like the editor's own. Positions are relative to the
/// field, so a field that moves (a scrolled list) carries its caret along.
#[derive(Clone, Copy, Debug)]
pub struct FieldCaret {
    glide: Glide,
    target: Bounds<Pixels>,
    moved: Instant,
}

impl FieldCaret {
    /// A caret resting at `target`, lit.
    pub fn at(target: Bounds<Pixels>, now: Instant) -> Self {
        Self {
            glide: Glide::at(target),
            target,
            moved: now,
        }
    }

    /// Heads for `target` and returns the bar to paint, its opacity, and
    /// whether it is still moving. Once it rests it pulses, which also needs
    /// every frame, so callers keep asking for frames while it shows.
    pub fn step(&mut self, target: Bounds<Pixels>, now: Instant) -> (Bounds<Pixels>, f32, bool) {
        if target != self.target {
            self.target = target;
            self.moved = now;
        }
        let frame = self.glide.step(target, now);
        let alpha = pulse_alpha(now.saturating_duration_since(self.moved));
        (frame.bar, alpha, frame.moving)
    }
}

/// CSS `ease`, `cubic-bezier(0.25, 0.1, 0.25, 1)`.
fn css_ease(x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    const X1: f32 = 0.25;
    const Y1: f32 = 0.1;
    const X2: f32 = 0.25;
    const Y2: f32 = 1.;
    let bezier = |p1: f32, p2: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * p1 + 3. * u * s * s * p2 + s * s * s
    };
    // Solve x(s) = x by bisection: monotonic, and 20 steps is far below a
    // pixel of opacity.
    let (mut low, mut high) = (0f32, 1f32);
    for _ in 0..20 {
        let mid = (low + high) / 2.;
        if bezier(X1, X2, mid) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    bezier(Y1, Y2, (low + high) / 2.)
}

/// The caret's opacity `idle` after the last key or move: lit while you
/// type, then a soft pulse that starts lit and fades out first.
pub(crate) fn pulse_alpha(idle: Duration) -> f32 {
    let Some(since) = idle.checked_sub(HOLD) else {
        return 1.;
    };
    // Start halfway through `caretFlashSmooth`, where it is lit.
    let phase = (since.as_secs_f32() / PULSE.as_secs_f32() + 0.5).fract();
    if phase < 0.5 {
        css_ease(phase * 2.)
    } else {
        1. - css_ease((phase - 0.5) * 2.)
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    fn caret(x: f32, top: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(top)), size(px(2.), px(20.)))
    }

    #[test]
    fn title_matches_body_motion_through_rapid_edits() {
        let start = Instant::now();
        let target = |x| {
            document_caret(
                Bounds::new(point(px(x), px(0.)), size(px(1.), px(35.))),
                px(28.),
            )
        };
        let initial = target(0.);
        assert_eq!(initial.size.width, px(2.));
        assert_eq!(initial.center().y, px(17.5));
        let mut title = FieldCaret::at(initial, start);
        let mut body = Glide::at(initial);
        for (ms, x) in [(0, 9.5), (30, 17.25), (55, 9.5), (155, 9.5)] {
            let now = start + Duration::from_millis(ms);
            let (bar, alpha, moving) = title.step(target(x), now);
            let frame = body.step(target(x), now);
            assert_eq!(bar, frame.bar);
            assert_eq!(moving, frame.moving);
            assert_eq!(alpha, 1.);
        }
        assert_eq!(title.step(target(9.5), start + MOVE * 2).0.left(), px(9.5));
    }

    #[test]
    fn eases_in_and_out_over_a_tenth_of_a_second() {
        let start = Instant::now();
        let mut glide = Glide::at(caret(0., 0.));
        glide.step(caret(10., 0.), start);
        let at = |ms| f32::from(glide.position(start + Duration::from_millis(ms)).0.left());
        assert!(at(10) < 1.5, "soft start: {}", at(10));
        assert!((at(50) - 5.).abs() < 0.01, "halfway at 50 ms: {}", at(50));
        assert!(at(90) > 8.5, "soft landing: {}", at(90));
        assert_eq!(glide.position(start + MOVE).0, caret(10., 0.));
    }

    #[test]
    fn a_new_target_restarts_from_where_it_is() {
        let start = Instant::now();
        let mut glide = Glide::at(caret(0., 0.));
        glide.step(caret(10., 0.), start);
        let mid = start + Duration::from_millis(50);
        let frame = glide.step(caret(20., 0.), mid);
        assert!((f32::from(frame.bar.left()) - 5.).abs() < 0.01);
        assert!(frame.moving);
    }

    #[test]
    fn far_vertical_jumps_snap() {
        let mut glide = Glide::at(caret(0., 0.));
        let frame = glide.step(caret(40., 400.), Instant::now());
        assert_eq!(frame.bar, caret(40., 400.));
        assert!(!frame.moving);
    }

    #[test]
    fn lit_while_typing_then_pulses_from_lit() {
        assert_eq!(pulse_alpha(Duration::ZERO), 1.);
        assert_eq!(pulse_alpha(HOLD), 1.);
        let dark = pulse_alpha(HOLD + PULSE / 2);
        assert!(dark < 0.01, "dark half a pulse later: {dark}");
        let lit = pulse_alpha(HOLD + PULSE);
        assert!(lit > 0.99, "lit a pulse later: {lit}");
    }
}
