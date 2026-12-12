# Compact overlay design

## Why

The overlay was hard to use. Clicks that looked as if they were outside it landed
inside it. The root cause is that the edge fades out with the background-opacity
setting while the whole window still catches clicks. Its chrome (a permanent
34 px header plus an optional toolbar row) was heavy, covered text, and did not
suit the very small sizes it is often used at. The owner chose design A, a
floating card, in its compact form, after comparing mockups.

## Goals

- What you see is what you can click. The card's edge and shadow stay visible at
  any background opacity, including 0.
- Nothing covers the text while you read or type. The pointer over the text
  shows no chrome.
- Works at the minimum size (280 × 180).
- Looks calm and polished: a rounded card, a soft shadow and slim controls.
- Gives viewers of a capture no clue that a hidden overlay is there: with
  capture exclusion on, the mouse pointer never changes shape over it.

## Non-goals

- No change to the main window's toolbar, editor or settings layout.
- No change to window mechanics: the frameless pop-up, capture exclusion, the
  native move/resize gesture and the click-through window styles stay as they
  are.
- No server, protocol or settings-file format change.

## Anti-goals

- Controls that pop outside the visible card. They would make the window bigger
  than what is drawn, which brings the click problem back.
- Chrome that appears whenever the pointer is over the overlay.

## Approaches

- **Rework `OverlayView` in place (chosen).** It is the only sensible path: the
  overlay is already a GPUI view, and every change is in how it draws and
  responds to hover.
- **Separate chrome window, or a window region fitted to the drawn card.**
  Rejected: either adds a second capture-excluded surface or native region code
  for no visible gain over drawing an always-visible edge.
- Designs B (text only, pop-out pill) and C (mini app window) were rejected in
  review. B's pill needs space outside the card. C is too heavy for small sizes.

## Design

1. **Card.** The surface stays the full window, rounded at 12 px, with a 1 px
   light edge and a soft shadow drawn at full strength whatever the background
   opacity. Only the fill follows the opacity slider. While the pointer is over
   the overlay the edge brightens slightly.
2. **Top strip.** A thin strip above the text (about 26 px; the editor's top
   inset moves into it) holds a small centred grab bar at rest. Dragging the
   strip moves the overlay.
3. **Header on the top strip only.** When the pointer enters the top strip, a slim
   header fades and slides in within that strip, so it never covers text. It
   holds the connection dot, the document name (the switcher dropdown when
   several documents are open), the people strip (shared sessions only), a ⋯
   menu and close. It leaves when the pointer leaves the strip, and stays while
   one of its menus is open. Dragging an empty part of the header moves the
   overlay.
4. **The ⋯ menu** holds Show Markdown / Show rich text and Hide overlay, with
   room for later options.
5. **Narrow widths.** Below roughly 300 px the people strip is dropped, and the
   name truncates before the dot, ⋯ or close are lost.
6. **Pointer over the text.** No chrome appears. The resize grip shows in the
   bottom-right corner; every edge stays resizable through the existing handles.
7. **Formatting.** The overlay has no toolbar row. Formatting comes from:
   - a compact selection bubble (bold, italic, strikethrough, inline code, then
     a ⋯ dropdown with text styles and the block commands), about 120 px wide;
   - the existing right-click menu.
8. **The Formatting setting** offers "On selection" and "Shortcuts only". A saved
   `toolbar` value stays in `overlay.json`, so the file format is unchanged, but
   it is treated and shown as "On selection".
9. **Click-through.** No header can appear. The edge is drawn dashed, and a small
   chip in the bottom-right corner shows the recover shortcut ("Ctrl+Alt+V to
   edit"), or "Restore from the tray" when no shortcut is registered.
10. **The pointer never changes while the overlay is hidden from capture.** The
    overlay is invisible in a capture, but the mouse pointer is not. A pointer
    that turns into a resize arrow, a hand or a text I-beam over empty-looking
    screen would tell viewers a hidden window is there. So whenever capture
    exclusion is on, the pointer stays the default arrow everywhere over the
    overlay: the resize edges and corner, the top strip and header, every button
    (including gpui-component buttons, which set a hand cursor by default), the
    document switcher, the people strip, menus and the selection bubble opened
    in the overlay, and the editor text. Today the resize edges and library
    buttons break this rule; the redesign fixes them. All feedback is visual and
    stays inside the excluded window: hover highlights, the grip and edge
    brightening, and the existing Move / Resize hint labels when a handle is
    hovered (the builder picks where they show, inside the card). With
    exclusion off, normal cursors are allowed. Moving and resizing through the
    native gesture must not change the pointer either while excluded; verify
    this on Windows and record the result.
11. **Errors and warnings** stay as they are now: a line at the bottom of the
    card.

## Left to the builder

- Exact sizes, colours and timings within the app theme (use the existing
  `motion` helpers and theme tokens; light theme must work too).
- How the top-strip hover is detected, and how the header's appearance is
  animated.
- Updating `docs/overlay.md` and the overlay tests that reference the old
  header, the toolbar mode and `overlay-header`.

## Server impact

None. The change is UI only.

## Revisions after the first test

- The grab bar is removed: its purpose was not clear. The header shows whenever
  the pointer is over the card; it still lives in the top strip, so it never
  covers text.
- The overlay and the main editor share one caret and selection while both show
  rich text.
- Settings sliders use the accent colour.
