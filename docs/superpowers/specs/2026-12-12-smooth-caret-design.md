# Smooth caret

## Why

Typing should feel satisfying. The user asked for the Monkeytype effect (the
caret glides to each new position instead of jumping), made nicer. It must
never feel like the caret lags behind typing.

## What it does

Revised after the first try ("not quite it"): it now copies Monkeytype's
caret (`frontend/src/ts/components/pages/test/caret.ts`, `caret.scss`,
`animations.scss`) instead of a spring with a trail.

- **Tween per move.** Each new caret position starts a 100 ms tween
  (Monkeytype's default "medium") eased with anime.js `inOut(1.25)`: a soft
  start and a soft landing. A move during a tween restarts it from where the
  caret is drawn. x, top and height move together, so line changes glide.
- **No blink while typing.** The caret stays lit while you type or move it,
  and for 500 ms after.
- **Soft pulse when idle.** Then it pulses like `caretFlashSmooth` (opacity
  0 → 1 → 0 over 1 s, CSS `ease` on each half), starting lit.
- **Rounded bar, 1.2 times the font size tall** and centred on its line, like
  Monkeytype's caret (the full line height was too tall).
- **Far jumps snap**: a move of more than four caret heights vertically
  (clicks in another paragraph, Ctrl+End, Page Down), a drag selection, the
  first paint after focus, and a document switch.
- **Collaborators' carets glide** the same way (no pulse), and their name
  labels move with them.
- **Off switch:** Settings > General > Appearance > "Smooth cursor", on by
  default, stored as `smoothCaret` in the app preferences. With it off, or
  with reduced motion, the caret is today's: instant, hard blink.

## Constraints

- No effect on typing latency: text, selection and layout update in the same
  frame as the key; only the caret's paint position animates.
- Frames are requested only while a caret moves or pulses. The pulse, like
  Monkeytype's CSS animation, repaints every frame while an idle caret is
  focused; with the switch off the caret blinks on a timer as before.
- Pure UI change: no server or protocol impact.

## Approaches

1. A fixed-duration ease restarted on each move: simple, but stutters when
   typing fast because every key restarts the curve.
2. A velocity-preserving spring with a short trail: built first, rejected
   by the user as not the Monkeytype feel.
3. **Chosen:** Monkeytype's own tween, easing and pulse, advanced at paint
   time in the editor element.
4. A full Neovide-style smear trail: flashy, distracting for prose.

## Left to the builder

The hold before pulsing (Monkeytype resumes on mouse move; an editor resumes after 500 ms idle).
