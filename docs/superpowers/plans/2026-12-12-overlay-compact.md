# Compact Overlay Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Redesign the overlay as a compact floating card. The header appears only
on the top strip, formatting moves to a compact bubble and the right-click menu,
and the pointer never changes while the overlay is excluded from capture.

**Architecture:** All changes are in `OverlayView` (`apps/veil/src/overlay/mod.rs`)
and the shared selection bubble (`apps/veil/src/document/toolbar.rs`). The window,
native gestures and settings file stay as they are. One window-level arrow cursor,
set during paint, enforces the pointer rule for everything drawn in the overlay
window, menus included.

**Tech Stack:** Rust, gpui-pre 0.3.16, gpui-component 0.13.0.

**Spec:** `docs/superpowers/specs/2026-12-12-overlay-compact-design.md`

## Global Constraints

- The clickable area is the drawn card: nothing is drawn outside the window, and no
  transparent margin is added. So there is no outer drop shadow; the card relies on
  a full-strength edge.
- The edge colour never multiplies by the background-opacity setting.
- With `capture_exclusion` on, the pointer is the default arrow everywhere over the
  overlay window.
- `overlay.json` format is unchanged; a saved `toolbar` value means "On selection".
- Minimum window size is 280 × 180; every state must fit it.
- Per AGENTS.md, the user tests ordinary tasks: update tests so they compile and
  describe the new behaviour, and verify with `cargo check --tests` and
  `cargo clippy` on `veil` only. Do not run test suites unless asked.
- No server impact.

## Review Focus

- A dropdown (switcher, ⋯, people) opened from the header while the pointer then
  leaves the strip: the header must stay until the menu closes.
- Hidden header: an invisible button must never take a click on the top strip at
  rest; a press there moves the overlay.
- Capture exclusion turned on and off while the overlay is open: the cursor
  override follows on the next frame.
- Click-through on: no header, no hover chrome, the dashed edge and the unlock chip
  show.
- At 280 px width the header keeps the dot, the truncated name, ⋯ and close.

---

### Task 1: Pointer stays an arrow under capture exclusion

**Files:**

- Modify: `apps/veil/src/overlay/mod.rs` (`Render for OverlayView`, `resize_handles`)

**Interfaces:**

- Produces: `fn arrow_cursor() -> impl IntoElement`, a zero-size `canvas` whose
  paint callback calls `window.set_window_cursor_style(CursorStyle::Arrow)`.
  `set_window_cursor_style` takes precedence over every hitbox cursor request,
  including gpui-component buttons, menus and tooltips in this window.

- [ ] **Step 1:** In `render`, add `.when(excluded, |d| d.child(arrow_cursor()))`
      to the surface, where `excluded = settings.capture_exclusion`.
- [ ] **Step 2:** In `resize_handles`, take `excluded: bool` and apply
      `.cursor(..)` only when `!excluded`.
- [ ] **Step 3:** `cargo check -p veil --tests`. Expected: no errors or warnings.
- [ ] **Step 4:** Commit `fix(app): overlay pointer never changes while hidden from capture`.

### Task 2: Card, top strip and on-demand header

**Files:**

- Modify: `apps/veil/src/overlay/mod.rs` (`OverlayView` fields, `header` replaced by
  `top_strip`, `render`, `body`, `editor_style`)
- Modify: `docs/overlay.md` (Verification paragraph)

**Interfaces:**

- Consumes: `arrow_cursor()` from Task 1.
- Produces: `OverlayView` fields `strip_hovered: bool`, `surface_hovered: bool`,
  `open_menus: u8`, and `fn header_visible(&self) -> bool`, which returns
  `interactive && (strip_hovered || open_menus > 0)`.
- Debug selectors: `overlay-strip`, `overlay-grip`, `overlay-header` (present only
  while visible), `overlay-more`, `overlay-close`, `overlay-unlock-chip`.

- [ ] **Step 1: Card.** Surface border is `theme.border_strong` at full alpha.
      While `surface_hovered`, spring it toward `theme.fg_muted.opacity(0.55)`
      (`motion::toward`). In click-through mode it is `.border_dashed()`. Keep the
      12 px radius and the opacity-driven fill.
- [ ] **Step 2: Top strip.** Add a 26 px, `flex_shrink_0`, `relative` strip
      as the surface's first child. It contains:
  - the grip, 34 × 4 px, rounded, `fg_muted` at 0.35 alpha, or 0.6 while
    `strip_hovered`;
  - `on_hover`, which sets `strip_hovered`, plus `Handle::Move` hover for the
    excluded hint;
  - a left mouse-down that calls `grab(Handle::Move)`.
- [ ] **Step 3: Header.** Render the header inside the strip (absolute,
      inset 0) whenever the overlay is interactive and a document is bound, with
      opacity springing between 0 and 1 on `header_visible()`. While it is not
      visible, an absolutely positioned blocker div covers the strip above the
      header and takes hover and drag, so the hidden buttons cannot be clicked.
      Contents, left to right:
  - the connection dot;
  - the name, or the switcher when there are more tabs (existing dropdown, small
    ghost button);
  - the people strip, only when the viewport is at least 300 px wide;
  - the ⋯ dropdown (`overlay-more`): "Show Markdown" or "Show rich text" (calls
    `toggle_mode`), separator, "Hide overlay";
  - close (`overlay-close`).

  Each dropdown and popover uses `on_open_change` to bump `open_menus` up or down.
  Header buttons stop mouse-down propagation, as `icon_button` does now. Use
  22 px icon buttons and 12 px text.

- [ ] **Step 4: Hints.** With exclusion on and a handle hovered, show the existing
      `Handle::hint` chip absolutely at the card's bottom-left (8 px inset), not in
      the header.
- [ ] **Step 5: Click-through chip.** When `click_through`, show a chip at the
      bottom-right (`overlay-unlock-chip`). It reads `kbd(recover)` + "to edit"
      when recovery is available, otherwise "Restore from the tray". No header.
- [ ] **Step 6: Editor inset.** In `editor_style`, set `padding.top` to `px(4.)`,
      since the strip supplies the space above the text.
- [ ] **Step 7:** Remove the old `header` function and the now-unused imports.
      Update `docs/overlay.md` to describe the strip, the header, the ⋯ menu, the
      edge and the pointer rule.
- [ ] **Step 8:** `cargo check -p veil --tests` and `cargo clippy -p veil --tests`.
      Expected: clean.
- [ ] **Step 9:** Commit `feat(app): compact overlay card with an on-demand header`.

### Task 3: Compact formatting

**Files:**

- Modify: `apps/veil/src/document/toolbar.rs` (`bubble`)
- Modify: `apps/veil/src/overlay/mod.rs` (`body`)
- Modify: `apps/veil/src/overlay/controls.rs` (Formatting choices)
- Modify: `apps/veil/tests/overlay.rs` (`overlay_formatting_follows_preference_and_selection`)

**Interfaces:**

- Produces: `bubble(..)` keeps its signature and its `selection-toolbar`
  selector. It holds the `INLINE` buttons, a separator and a ⋯ ghost dropdown
  (`selection-more`) listing `TEXT_STYLES` (checked current) then `BLOCK`
  (checked where pressed). Its x-centre is the selection centre (half of a 120 px
  width), clamped inside the window.

- [ ] **Step 1:** Update the test. With the default setting there is no
      `toolbar-Bold` before a selection. After `ctrl-a`, `selection-toolbar` and
      `selection-more` exist. With `Formatting::None`, `selection-toolbar` is
      absent after selecting.
- [ ] **Step 2:** In `body`, never render the toolbar row. Show the bubble when
      the setting is `Bubble` or `Toolbar`.
- [ ] **Step 3:** In `controls.rs`, offer `(Bubble, "On selection")` and
      `(None, "Shortcuts only")`, passing `Bubble` as the selected value when the
      saved value is `Toolbar`.
- [ ] **Step 4:** Rework `bubble` as specified.
- [ ] **Step 5:** `cargo check -p veil --tests` and `cargo clippy -p veil --tests`.
      Expected: clean.
- [ ] **Step 6:** Commit `feat(app): compact selection bubble replaces the overlay toolbar`.
