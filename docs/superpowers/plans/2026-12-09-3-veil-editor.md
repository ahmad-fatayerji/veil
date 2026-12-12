# Plan 3 — veil-editor (GPUI Rich-Text and Markdown Editor)

> **For coding agents (Codex):** Work task by task in order and tick each `- [ ]` step as you go. This plan explicitly authorizes running the tests and commands it lists, overriding the "skip local tests" default in `AGENTS.md`. All other `AGENTS.md` rules apply (own worktree as a sibling of `Veil`, branch from `origin/develop`, Conventional Commits, PR into `develop` with a server-impact assessment). Use the names in the **Interfaces** blocks exactly; later plans depend on them.

**Goal:** A reusable GPUI view that edits a `VeilDoc` as true rich text (no visible Markdown syntax) or as Markdown source, with IME, selection, clipboard, undo, formatting commands, input shortcuts and named remote cursors.

**Architecture:** `Editor` is a GPUI entity that holds an `Arc<VeilDoc>`, a local selection (stored as veil-doc cursors — `cursor_at`/`resolve_cursor` — so remote edits don't move it), a mode, a style and remote cursors. A custom `EditorElement` lays out `VeilDoc::snapshot()` blocks with GPUI's text system and paints text, decorations, selections and carets. Every edit goes through `veil-doc` operations; the editor never mutates text itself. Markdown mode edits a source string and pushes it through `veil_doc::apply_markdown`.

**Tech Stack:** `gpui` (use the exact gpui revision that the chosen `gpui-component` release depends on, so plan 4 can add `gpui-component` without a second gpui), `veil-doc`, `veil-net` (only for the `Activity` type), `similar`.

**Spec:** `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` — _Editor_, _Known limitation_; delivery step 3. Behavioural reference for shortcuts and formatting: `packages/editor/src/index.tsx`, `packages/editor/src/markdown-format.ts`, `packages/editor/src/cursor.ts`, `packages/ui/src/styles/document.css`.

**Depends on:** plans 1 + 1b (veil-doc on Loro), plan 2 (`veil_net::Activity` only).

**Performance (binding, from the spec's _Performance requirement_):** never call `VeilDoc::snapshot()` per frame or per keystroke. Keep a per-line layout cache filled from `VeilDoc::blocks(range)` and invalidated by `observe_changes` (`ChangedLines`); keep block heights in a sum tree (running totals) and lay out / paint only the blocks intersecting the viewport (+ one screen of overscan). The Markdown view keeps its source as per-block fragments with a block→source-range map; a local source edit re-parses only the affected paragraph group (the whole list / quote / fence containing it) and applies just that range; a remote change re-serializes only the changed groups. Add `crates/veil-editor/tests/perf.rs` (ignored by default, run in CI in release): on a 100 000-line doc, keystroke→painted frame ≤ 16 ms and scrolling a page ≤ 8 ms in both modes, and 10 000 vs 100 000 lines differ by < 3×.

## Global Constraints

- Crate `crates/veil-editor`; no networking, no file IO, no Windows APIs.
- All positions passed to `veil-doc` are UTF-8 byte offsets on char boundaries; IME (`EntityInputHandler`) ranges arrive in UTF-16 and must be converted.
- Shortcuts (rich and Markdown mode alike): Ctrl+B bold, Ctrl+I italic, Ctrl+E inline code, Ctrl+Shift+X strike, Ctrl+Shift+8 bullet, Ctrl+Shift+7 ordered, Ctrl+Shift+9 task, Ctrl+Shift+B quote, Ctrl+Alt+C code block, Ctrl+Alt+0..3 paragraph/heading 1–3, Tab / Shift+Tab indent/outdent in lists, Ctrl+Z undo, Ctrl+Y and Ctrl+Shift+Z redo, Ctrl+A select all, Ctrl+C/X/V clipboard.
- Shortcuts follow the active keyboard layout per the spec's _Keyboard layouts for shortcuts_ (issue #91): AZERTY Ctrl+Z undoes, Russian Ctrl+Z (`я`) undoes, number-row shortcuts stay physical, AltGr text is not a shortcut. This crate owns the shared mapping that plan 4 reuses: `pub mod shortcut_key` with `pub fn shortcut_letter(typed: Option<&str>, virtual_letter: Option<char>, ctrl: bool, alt: bool) -> Option<char>`. It is a port of `packages/editor/src/shortcut-key.ts`: `typed` is the character the key produces, and `virtual_letter` is the layout's Latin letter for that key (Windows `VK_A`–`VK_Z`).
- Rich-mode input rules at the start of a paragraph after typing the space: `# `/`## `/`### ` → heading, `- `/`* `/`+ ` → bullet, `1. ` → ordered, `[ ] `/`- [ ] `/`[x] ` → task, `> ` → quote; ` ``` ` + Enter → code block; `---` + Enter → rule. The typed marker characters are removed (one undo step restores them).
- No toolbar in this crate; it exposes commands and the active format for plan 4's toolbar. The overlay (plan 5) uses the same view with overlay styling.
- Never log text content.

## Review Focus

1. **Japanese/Chinese IME composition** in the middle of a bold word → composed text inserted once with the bold mark, marked range underlined while composing. Test in Task 5.
2. **Remote collaborator types before my caret** → my caret stays after the same character, selection is not lost. Test in Task 3.
3. **Pasting multi-line plain text or Markdown** into the middle of a list item → lines become separate blocks; no `\n` reaches `VeilDoc::insert`. Test in Task 6.
4. **Clicking a task checkbox** → toggles only that item, caret does not move, works for remote-owned lines too. Test in Task 4.
5. **Very long document (5 000 lines)** → typing stays responsive: layout only reshapes changed blocks. Test (timing guard) in Task 2.

---

## File Structure

```
crates/veil-editor/src/
  lib.rs           re-exports
  editor.rs        Editor entity: doc, selection, mode, style, remote cursors, events
  selection.rs     Selection (anchor/head), sticky-index mapping, motion helpers
  layout.rs        BlockLayout cache: shaped/wrapped lines per block, hit-testing, caret geometry
  element.rs       EditorElement: request_layout / prepaint / paint
  input.rs         EntityInputHandler (IME), UTF-16 <-> UTF-8 conversion
  actions.rs       gpui actions + default key bindings
  commands.rs      Command enum -> veil-doc ops; input rules
  clipboard.rs     copy (plain + Markdown), paste
  source.rs        Markdown-mode buffer and sync with apply_markdown
  style.rs         EditorStyle
crates/veil-editor/examples/demo.rs   one window, two editors on two synced docs (manual testing)
crates/veil-editor/tests/            gpui::test based tests
```

---

### Task 1: Crate, style, editor entity, demo window

**Interfaces — Produces:**

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum EditorMode { Rich, Markdown }
#[derive(Clone, Debug)] pub struct EditorStyle {
    pub font_family: SharedString, pub mono_family: SharedString, pub font_size: Pixels, pub line_height: f32,
    pub text: Hsla, pub muted: Hsla, pub accent: Hsla, pub selection: Hsla, pub code_background: Hsla,
    pub quote_bar: Hsla, pub heading_scale: [f32; 3], pub text_opacity: f32, pub padding: Edges<Pixels>,
}
impl EditorStyle { pub fn document(dark: bool, accent: Hsla) -> Self; pub fn overlay(font_size: Pixels, text_opacity: f32, accent: Hsla) -> Self; }
pub struct RemoteCursor { pub peer_id: u64, pub name: String, pub color: Hsla, pub anchor: Vec<u8>, pub head: Vec<u8> }
pub enum EditorEvent { Edited, SelectionChanged, Activity(veil_net::Activity), Focused, Blurred }
pub struct Editor { /* … */ }
impl EventEmitter<EditorEvent> for Editor {}
impl Focusable for Editor {}
impl Editor {
    pub fn new(doc: Arc<VeilDoc>, style: EditorStyle, window: &mut Window, cx: &mut Context<Self>) -> Self; // subscribes to doc updates → cx.notify()
    pub fn doc(&self) -> &Arc<VeilDoc>;
    pub fn mode(&self) -> EditorMode;  pub fn set_mode(&mut self, m: EditorMode, cx: &mut Context<Self>);
    pub fn set_style(&mut self, s: EditorStyle, cx: &mut Context<Self>);
    pub fn set_remote_cursors(&mut self, c: Vec<RemoteCursor>, cx: &mut Context<Self>);
    pub fn local_cursor(&self) -> Option<(Vec<u8>, Vec<u8>)>; // encoded sticky indexes for presence
}
```

Values for `document()`/`overlay()` come from `packages/ui/src/styles/document.css` and `tokens.css` (body size, line-height, heading sizes, code background, quote bar); state each value in a comment with its CSS source line.

- [ ] **Step 1:** `cargo run -p veil-editor --example demo` must open a window rendering the doc text as plain paragraphs (render-only `EditorElement` stub). Write a `#[gpui::test]` `new_editor_renders_empty_doc` that constructs an `Editor` in a `VisualTestContext` and asserts `mode() == Rich`.
- [ ] **Step 2:** Run `cargo test -p veil-editor` → FAIL. **Step 3:** Implement. **Step 4:** PASS; demo opens.
- [ ] **Step 5:** Commit `feat(editor): editor entity and demo window`.

### Task 2: Block layout and painting

**Interfaces — Produces (crate-internal, used by later tasks):**

```rust
pub(crate) struct BlockLayout { pub block: veil_doc::Block, pub origin_y: Pixels, pub height: Pixels, pub lines: Vec<WrappedLine>, pub marker: Marker }
pub(crate) enum Marker { None, Bullet(u8 /*indent*/), Number(u32), Checkbox(bool), QuoteBar, Rule }
pub(crate) struct DocumentLayout { pub blocks: Vec<BlockLayout>, pub width: Pixels }
impl DocumentLayout {
    pub fn offset_for_point(&self, p: Point<Pixels>) -> usize;      // byte offset in body
    pub fn caret_bounds(&self, offset: usize) -> Bounds<Pixels>;
    pub fn selection_rects(&self, r: Range<usize>) -> Vec<Bounds<Pixels>>;
    pub fn checkbox_at(&self, p: Point<Pixels>) -> Option<usize /*line start offset*/>;
}
```

Rendering: paragraphs and headings (scaled font, bold), list markers with indent (24 px per level), ordered numbering per run (same rule as the Markdown writer), checkbox square (checked = accent fill + check, struck-through muted text), quote bar + indentation, code block (mono font, background, no wrapping of leading spaces), rule (1 px line), inline runs with bold/italic/strike/code (mono + background). Hard break `U+2028` breaks the line. Cache shaped lines per block keyed by `(block text, attrs, width, style)`; only reshape changed blocks.

- [ ] **Step 1:** Tests: `hit_test_round_trip` (for each char boundary in a 3-block doc, `offset_for_point(caret_bounds(o).center()) == o`), `checkbox_hit`, `ordered_numbering_restarts_after_paragraph`, `relayout_reuses_unchanged_blocks` (counter of shaped blocks increments by 1 after typing in one of 5 000 blocks).
- [ ] **Steps 2–4:** FAIL → implement → PASS. Visually check all block kinds in the demo (load the plan-1 round-trip Markdown sample on start).
- [ ] **Step 5:** Commit `feat(editor): rich block layout and painting`.

### Task 3: Selection, caret, keyboard motion, mouse

**Interfaces — Produces:**

```rust
pub struct Selection { pub anchor: usize, pub head: usize }  impl Selection { pub fn range(&self) -> Range<usize>; pub fn is_caret(&self) -> bool; }
impl Editor { pub fn selection(&self) -> Selection; pub fn select(&mut self, s: Selection, cx: &mut Context<Self>); }
```

Selection is stored as veil-doc cursor pairs (`cursor_at(_, true)`) and resolved after every doc update. Motions: char (grapheme clusters via `unicode-segmentation`), word (Ctrl+arrows), line start/end (Home/End, visual line), up/down keeping goal x, document start/end (Ctrl+Home/End), PageUp/Down, with Shift extending. Mouse: click, drag, Shift+click, double-click word, triple-click block. Caret blinks; hidden while unfocused. Emits `SelectionChanged` and `Activity::Selecting` when a non-empty selection is made.

- [ ] **Step 1:** Tests: `arrows_move_by_grapheme` (text `"e\u{301}👍🏽x"`), `ctrl_arrow_moves_by_word`, `shift_extends`, `up_down_keeps_goal_column`, `remote_insert_before_caret_keeps_position` (second doc inserts "abc" at 0 and syncs; caret still after the same character), `double_click_selects_word`.
- [ ] **Steps 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(editor): selection and navigation`.

### Task 4: Typing, editing keys, commands, input rules, undo

**Interfaces — Produces:**

```rust
pub enum Command { ToggleMark(Mark), SetBlock(BlockKind), ToggleQuote, Indent, Outdent, InsertRule, Undo, Redo }
pub struct ActiveFormat { pub marks: Marks, pub block: BlockAttrs }
impl Editor {
    pub fn run(&mut self, c: Command, window: &mut Window, cx: &mut Context<Self>);
    pub fn active_format(&self) -> ActiveFormat;
}
```

Key handling: printable input inserts with "pending marks" (marks at caret, toggled by Ctrl+B etc. on a caret), replacing the selection; Enter → `split_block`; Shift+Enter → insert `HARD_BREAK`; Backspace at line start → `join_backward`, otherwise delete grapheme/selection; Delete; Ctrl+Backspace/Delete by word; Tab/Shift+Tab → indent in lists. Clicking a checkbox → `toggle_task` without moving the caret. Input rules per Global Constraints. Emit `Edited` and `Activity::Typing` on each edit.

- [ ] **Step 1:** Tests (drive with `cx.simulate_keystrokes` / `simulate_input`): `typing_with_pending_bold`, `enter_in_list_continues_list`, `enter_on_empty_item_exits`, `backspace_at_heading_start_makes_paragraph`, `shift_enter_hard_break`, `input_rule_heading` (type `## Hi` → Heading(2) "Hi"), `input_rule_undo_restores_marker`, `checkbox_click_toggles_without_moving_caret`, `ctrl_z_undoes_only_local`, every shortcut in Global Constraints maps to the right `Command` (table-driven). Plus `shortcut_letter` table tests ported from `packages/editor/src/shortcut-key.test.ts` and `markdown-format.test.ts`:
  - AZERTY: `z`/VK_Z → Z, `w`/VK_W → W, `,` → none.
  - QWERTZ: `y` → Y. Dvorak: `b` → B, so bold.
  - Russian: `я`/VK_Z → Z, `и`/VK_B → B, so bold.
  - Greek: `ς`/VK_W → W.
  - Polish AltGr: `ą` with Ctrl+Alt → none.
  - Number row: Shift+8 producing `*` or `8` → bullet; Ctrl+Alt+2 producing `é` → heading 2.
  - Manual: undo and bold with Windows switched to AZERTY and to Russian, without restarting.
- [ ] **Steps 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(editor): editing, formatting commands and input rules`.

### Task 5: IME

Implement `EntityInputHandler` for `Editor` (text_for_range, selected_text_range, marked_text_range, unmark_text, replace_text_in_range, replace_and_mark_text_in_range, bounds_for_range, character_index_for_point). Marked text is inserted into the doc (so collaborators see composition as typing) and replaced on commit; it carries the pending marks. Underline marked range.

- [ ] **Step 1:** Tests: `ime_composition_commits_once` (mark "に", replace-and-mark "にほ", commit "日本" → doc contains "日本" once), `ime_inherits_bold`, `utf16_ranges_convert` (emoji before the composition).
- [ ] **Steps 2–4:** FAIL → implement → PASS. Manually verify Microsoft Japanese IME in the demo; record the result in the PR.
- [ ] **Step 5:** Commit `feat(editor): IME support`.

### Task 6: Clipboard

Copy/cut write plain text (Markdown of the selected blocks via `veil_doc` writer on a sub-snapshot) and a private format `application/x-veil-fragment` (JSON of `Vec<Block>`) when GPUI's clipboard supports metadata; paste prefers the private format, otherwise parses the text as Markdown (`load_markdown` into a scratch doc) and inserts its blocks: the first block's text merges into the current line, the rest become new blocks. Paste inside a code block inserts raw text lines as code lines.

- [ ] **Step 1:** Tests: `copy_paste_round_trips_formatting`, `paste_multiline_into_list_item` (Review Focus 3), `paste_markdown_creates_blocks`, `paste_in_code_block_is_literal`.
- [ ] **Steps 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(editor): clipboard`.

### Task 7: Markdown source mode

`EditorMode::Markdown` shows `save_markdown(doc)` text in mono font with plain-text editing (same motions, IME, clipboard as plain text). Each local edit calls `apply_markdown(doc, &source)` (one undo step per typing burst, matching the 500 ms capture). Remote updates re-serialize the doc; the caret is mapped through a `similar` char diff from old to new source. Formatting commands use the `formatMarkdown` behaviour from `packages/editor/src/markdown-format.ts` (port it as `fn format_markdown(text, start, end, cmd, level) -> MarkdownEdit` with its tests from `markdown-format.test.ts`). The source keeps the user's exact spelling until a remote edit arrives (as in 1.x).

- [ ] **Step 1:** Tests: port `markdown-format.test.ts` cases; `switching_modes_keeps_content`; `remote_edit_maps_source_caret`; `typing_in_source_updates_doc`.
- [ ] **Steps 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(editor): Markdown source mode`.

### Task 8: Remote cursors

Paint each `RemoteCursor`: selection highlight at 25 % of its color, 2 px caret, name label above the caret (rounded, colored background, white text) that hides after 2 s of no movement and reappears on change — match `packages/editor/src/cursor.ts` and `document.css` caret styles. Cursors whose sticky indexes don't resolve are skipped.

- [ ] **Step 1:** Tests: `remote_cursor_resolves_after_edits`, `unresolvable_cursor_skipped`.
- [ ] **Steps 2–4:** FAIL → implement → PASS. Demo shows the second editor's caret in the first.
- [ ] **Step 5:** Commit `feat(editor): collaborator cursors`.

### Task 9: PR

- [ ] `cargo fmt --check`, `cargo clippy -p veil-editor -- -D warnings`, `cargo test -p veil-editor` → pass.
- [ ] PR `feat(editor): GPUI rich-text editor` into `develop`. Include screenshots of the demo (all block kinds, remote cursor, Markdown mode), the IME manual result, and "No server contract change."
