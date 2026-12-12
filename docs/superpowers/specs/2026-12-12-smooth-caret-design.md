# Smooth caret

## Why

Typing should feel satisfying. The user asked for the Monkeytype effect (the
caret glides to each new position instead of jumping), made nicer. It must
never feel like the caret lags behind typing.

## What it does

- **Spring glide.** The caret's x, top and height follow the laid-out caret
  with a critically damped spring (no overshoot, about 80 ms to settle).
  Velocity carries across keystrokes, so fast typing is one continuous motion
  rather than a restart per key.
- **Soft trail.** While the caret moves sideways, a short fading tail
  stretches behind it, proportional to its speed (at most 24 px), and
  vanishes as it arrives.
- **Soft blink.** The caret fades in and out (150 ms) instead of switching.
  It stays solid while you type or move.
- **Line changes glide**; the height morphs between heading and body lines.
- **Far jumps snap**: a move of more than four caret heights vertically
  (clicks in another paragraph, Ctrl+End, Page Down), a drag selection, the
  first paint after focus, and a document switch.
- **Collaborators' carets glide** the same way (no trail, no blink), and
  their name labels move with them.
- **Off switch:** Settings > General > Appearance > "Smooth cursor", on by
  default, stored as `smoothCaret` in the app preferences. With it off, or
  with reduced motion, the caret is today's: instant, hard blink.

## Constraints

- No effect on typing latency: text, selection and layout update in the same
  frame as the key; only the caret's paint position animates.
- Frames are requested only while a caret moves or fades. An idle, settled
  caret costs nothing beyond today's blink timer.
- Pure UI change: no server or protocol impact.

## Approaches

1. A fixed-duration ease restarted on each move: simple, but stutters when
   typing fast because every key restarts the curve.
2. **Chosen:** a velocity-preserving spring advanced at paint time in the
   editor element, like the search highlight glide.
3. A full Neovide-style smear trail: flashy, distracting for prose; only the
   short tail is kept.

## Left to the builder

Spring constants, the tail's opacity and exact easing curves.
