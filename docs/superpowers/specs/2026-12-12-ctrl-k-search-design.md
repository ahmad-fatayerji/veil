# Ctrl+K search: design

Status: proposed, awaiting approval. Target: the GPUI app (`apps/veil`,
`crates/veil-editor`).

## Intent

Veil documents are notes people keep open, often on the overlay while they
present or share their screen. The main job is getting to the right place
quickly without scrolling around. Ctrl+K opens one box that works like **find,
but more**. It shows where every match is, puts headings first, searches every
open tab, and can also launch Veil's actions.

It must **feel smooth and be ultra fast**. Results appear in the same frame as
the keystroke, with no loading state and no flicker.

## Goals

1. **Find stays at the core.** Ctrl+K opens a box over the document. As you
   type, every match in the current document is highlighted, the current one
   scrolls into view, and a counter shows `3 of 7`. Up and Down move between
   matches, and the document follows. Enter takes you to the selected match,
   which is selected in the document, and closes the box. Esc closes the box
   and puts you back where you were, at the same scroll position. Search
   never moves the caret, so the selection is already where it was. (Revised after the user tried the first build: Enter originally
   stepped to the next match.)
2. **Matches are shown in context.** A list under the box shows each match with
   its surrounding words and the heading it sits under.
3. **Headings come first.** Matching headings are listed at the top, so typing
   a section name goes straight to that section.
4. **Every open tab is searched.** Matches in other open tabs form their own
   group. Choosing one switches to that tab and goes to the match.
5. **Actions are listed.**
   - With an empty query, the box lists Veil's actions, and Enter runs the
     first one.
   - With a query, matching actions appear in a group at the bottom of the
     list.
   - Open tabs whose name matches are listed too, so typing a tab's title
     switches to it.
   - Each action shows its current shortcut.

## Non-goals

- Replace (in a shared document, "replace all" rewrites text other people
  are typing in), regex, whole-word matching or search options.
- Searching files that are not open, or anything outside Veil.
- Ctrl+K on the overlay window. Search lives in the main window only, though
  landing on a match also scrolls the overlay (see below).
- A system-wide hotkey. Ctrl+K works only while Veil's main window is focused.

## Anti-goals (it fails if...)

- Typing in the box feels a frame behind, flickers, or ever shows "searching…".
- Typing a word **runs an action by accident**, for example typing "save" and
  pressing Enter saves the file.
- Closing with Esc leaves you somewhere other than where you started.

## Constraints

- Search only what is inside Veil: open tabs, their documents, and Veil's
  actions.
- The pinned gpui has no unmount hook, so a closed box is kept by the
  workspace for one short fade (see `apps/veil/src/motion.rs`). All motion
  must respect `App::reduce_motion`, and no motion may delay input: results,
  focus and landing happen in the frame of the key press.
- Windows-first. No change to shared React packages or the Tauri app
  (`apps/desktop`).
- **Server impact: none.** This is a pure UI change. It does not touch
  requests, admission, signaling, invitations, peer negotiation or advertised
  capabilities, and needs no protocol-generation or version bump.

## Approaches considered

1. **Synchronous search on every keystroke (chosen).** Each tab keeps a cached
   copy of its plain text, refreshed only when the document changes. Each
   keystroke scans those copies on the UI thread. Notes are kilobytes, so a
   dozen tabs scan well under a millisecond, and results land in the keystroke's
   own frame. It is the simplest option, and the only one that guarantees no
   flicker.
2. **Background search with cancellation.** It never blocks the UI, even for
   huge files, but results arrive a frame or more late and can flicker. It is
   also more code. Rejected because it works against "ultra fast".
3. **A full-text index.** It is built for thousands of files on disk. Here it
   is overkill, adding a dependency and memory use for no gain. Rejected.

The user picked approach 1.

## Design

### Where it lives

- **`apps/veil/src/workspace/search.rs`** holds the new `Search` view entity.
  It is owned by `Workspace` as `search: Option<Entity<Search>>` and rendered
  as a layer above the document, like the Share dialog layers.
- **`apps/veil/src/workspace/search/matcher.rs`** holds pure, GPUI-free
  matching and ranking, which keeps it unit-testable.
- **`crates/veil-editor`** gets a search-highlight layer and a way to reveal a
  range (below).

### Opening and keys

- **Ctrl+K is a fixed workspace shortcut, like Ctrl+Tab and Ctrl+1–9 (my
  call).** It is handled in `Workspace::on_key_down` and yields if a custom
  keybind already claims Ctrl+K. It is blocked by the same conditions as the
  keybinds (open prompt, Settings, Share dialog, join or capacity dialogs).
  - **Why it is not a rebindable `KeybindAction`:** keybinds are saved in the
    `keybinds` object of `overlay.json`. The 1.x Tauri app parses that object
    with `deny_unknown_fields` (`apps/desktop/src-tauri/src/overlay/settings.rs`).
    A new `search` field would make 1.x reject the user's whole keybinds object
    after a downgrade. Making it rebindable later needs its own storage key.
- **Pressing it again while the box is open** selects the query text and keeps
  the box open.
- **Esc** closes the box and restores the editor's scroll position from when
  it opened, kept as a place in the document so re-measured lines and edits
  above it do not shift it. Search never changes the selection, so it is not
  restored; after a mode switch nothing is restored. It is added at the top of the existing Esc
  chain in `on_key_down`.
- **Up / Down** move the list selection through every row, including actions,
  and wrap at the ends. Page Up / Page Down move by a visible page. When the
  selection lands on a current-document match, the editor reveals it and the
  counter follows.
- **Enter, Ctrl+Enter or a click on a row** opens the selected row and closes
  the box. With no selected row, which happens when the query matches nothing
  in the current document, Enter does nothing. The selection only reaches an
  action, a tab or another tab's match through the arrows or the mouse, or
  with an empty query, which selects the first action. Opening a row means:
  - A match in this document: the editor selects the match and gets focus.
  - A match in another tab: Veil switches to that tab and selects the match.
  - A tab: Veil switches to it.
  - An action: it runs.
- **Clicking into the document** closes the box and leaves the current match
  selected.

### What is listed, and in what order

With a query, the groups appear in this order. Empty groups are hidden.

1. **Sections**: headings in the current document whose text matches.
2. **This document**: matches in the current document, in document order.
   Each row shows about 40 characters of context with the match emphasised,
   prefixed by the heading it sits under (`Q3 Budget · "...the budget is..."`).
   Heading matches appear in Sections, not here.
3. **Other tabs**: matches in other open document tabs, grouped by tab in tab
   order, with the same context format. Each tab shows at most 20 rows, with a
   "+N more" row that opens that tab with the query kept.
4. **Tabs**: open tabs whose label matches.
5. **Actions**: matching actions (list below).

**Default selection with a query:**

- The first Sections row if there is one; otherwise the This document match
  nearest after the caret position from when the box opened.
- If neither group has rows, nothing is selected and Enter does nothing. This
  is the anti-goal guard: typing never selects an action, a tab or another
  tab's match.

**With an empty query:** only the Actions group appears, in the order below,
with the first one selected.

**Counter:** `n of m` counts the current document's body matches, in the
list order (headings first), with `n` the match the editor is showing.
A title hit is not counted. With no matches it shows
`No results`.

**Row cap:** the list shows at most 200 match rows in total. The counter and
the editor highlights still cover every match.

### Actions

The actions use the same code paths as their keybinds and buttons. An action is
hidden when it does not apply, for example Save on the Home tab, or Copy invite
link when the tab is not hosting a link.

| Action              | Notes                                     |
| ------------------- | ----------------------------------------- |
| New document        |                                           |
| Open document…      |                                           |
| Join with a link    |                                           |
| Save document       | Document tab only                         |
| Save document as…   | Document tab only                         |
| Share…              | Opens the Share dialog; document tab only |
| Copy invite link    | Hosting with a link only                  |
| People              | Toggles the People panel when sharing     |
| Show / hide overlay |                                           |
| Settings            |                                           |
| Close document      |                                           |

Each row shows its shortcut on the right, read from the live `Keybinds`, and
nothing when there is none.

### Matching

- **Document text: case-insensitive, exact substring.** Text comes from
  `VeilDoc::text()`, which is the body without Markdown syntax, so matches line
  up with what the editor shows.
  - Offsets are UTF-8 byte offsets into that text. `text()` is the same
    `LineIndex` rope whose byte offsets the editor's blocks and
    `selection_rects` use, so no mapping is expected.
  - Block kinds (task, rule, quote) are attributes, not text. The builder
    should still confirm alignment with a test that covers a task line, a
    rule and a hard break.
  - Lowercasing can change byte lengths (for example `İ`). The matcher must
    fold case while keeping a mapping back to original byte offsets, with a
    char-by-char fold rather than `to_lowercase()` on the whole string.
- **Action and tab names: loose subsequence matching.** For example
  `cpy inv` → "Copy invite link". Word starts and consecutive runs rank
  higher.
- **The title is searched as a heading.** A document's title (which lives in
  the tab's `title_input`, not the editor body) appears as the first Sections
  row when it matches.
  - It is not counted in `n of m`, is not highlighted in the editor, and is
    never selected by default.
  - Opening it (Enter, Ctrl+Enter or a click) closes the box and focuses the title
    field with the match selected.
- **Minimum query length is one character.** A one-letter query highlights
  everything, subject to the row cap.

### Speed

- **Per-tab text cache.** The cache holds `{version, text, lowercase fold +
offset map, heading spans}`. It is rebuilt lazily when the doc version
  changes, using the existing `observe_changes` / version vector, never on
  every keystroke.
- **Each keystroke** runs the matcher over the cached folds synchronously in
  the input's change handler, then calls `cx.notify()` once.
- **Budget:** under 4 ms from keystroke to painted frame with 2 MB of total
  open text on a mid-range machine. Large tabs are guarded: a tab whose text
  exceeds 4 MB is searched only when it is the current tab, and shows a note
  in its Other tabs group.
- **Live updates.** If a collaborator edits while the box is open, the current
  document is re-searched on its change event. The current match keeps its
  identity by position: the editor anchors it with a cursor (`cursor_at` /
  `resolve_cursor`) so it does not jump.
- **No allocation per visible row per frame.** Context snippets are computed
  once per search, not in `render`.

### Smoothness and look

- **The box** sits in the top centre of the document area, about 560 px wide.
  It has a text input and the grouped list with a maximum height of about
  60 % of the window, scrolling inside. Its surface and border tokens match the
  Share dialog's. There is no full-window dim, so the document stays visible
  while you search.
- **Open and close:** the existing `motion::FAST` enter, fading and moving
  4 px down, through `AnimationExt`. Closing plays the reverse (fade out,
  4 px down) over 140 ms while the box ignores input; everything it caused
  has already happened.
- **Morphs (added after the first build, at the user's request):** the
  list's height follows its content with the `motion::LEAD` spring, so the
  box grows and shrinks instead of snapping; the counter fades up when its
  value changes; in the editor the current match's highlight glides from the
  previous match over 150 ms when that was on screen, and fades in
  otherwise.
- **The selected row** uses the existing morph (`motion::LEAD` / `TRAIL`
  springs from "morph selections between options"), so the highlight slides
  between rows instead of jumping.
- **The editor jumps to a match instantly**, without animated scrolling.
  Animated scrolling on every keystroke reads as lag. A revealed match is
  centred vertically unless it is already on screen.
- **Editor highlights:** every match gets a low-alpha accent fill and the
  current match a stronger fill. Both are painted under the text, above block
  decorations and below the local selection. Only visible lines are painted.

### Editor API (`crates/veil-editor`)

- `Editor::set_search_highlights(&mut self, ranges: Vec<Range<usize>>, current: Option<usize>, cx)`
  stores the ranges and notifies. Passing an empty vec clears them.
- `Editor::reveal(&mut self, range: Range<usize>, cx)` scrolls so the range is
  visible, centred, without moving the caret.
- `Editor::scroll_top()` / `set_scroll_top()` (or an equivalent snapshot)
  let Esc restore the exact scroll position.
- `EditorStyle` gets `search_match` and `search_current` colours, set in
  `workspace::editor_style` from the theme accent.
- Painting reuses `layout.selection_rects(range)` in `element.rs`, as remote
  selections do. Ranges are clipped to the visible blocks before rects are
  computed.

### Testing

- **Unit tests for `matcher.rs`:**
  - case folding with byte-length-changing characters
  - offset mapping
  - heading detection
  - group ordering
  - the row cap
  - default selection rules, including "typing never selects an action"
  - subsequence ranking for actions
- **GPUI tests in `apps/veil/tests/`:**
  - Ctrl+K opens the box
  - Esc restores the selection
  - Up/Down step through matches and Enter lands on the selected one
  - Ctrl+Enter on another tab's match switches tab
  - an empty query plus Enter runs New document
  - a custom keybind on Ctrl+K takes precedence
- **Validation.** Per AGENTS.md, the user does the hands-on testing. Unverified
  native behaviour is reported as such.

### The overlay follows (decided by the user)

The overlay shows the same document in its own editor, with its own scroll
position.

- **Landing on a match moves the overlay too.** On Enter, Ctrl+Enter or a click, the
  overlay's editor (`OverlayView::editor()`) scrolls to the same range through
  `Editor::reveal`. This applies when it is bound to that tab, including after
  a tab switch to another tab's match.
- **Stepping with Up / Down does not move it.**
- **Esc does not move it**, since it never moved while you stepped.

## Workflow

- **Branch:** committed directly on `feature/gpui-ui-polish` (the user's
  choice: it holds all current GPUI work), in its existing worktree
  `Veil-app/Veil-gpui-ui-polish`.
- **PR:** the work joins the open PR #107 (`feature/gpui-ui-polish` →
  `feature/gpui-port`).
- **Commits:** Conventional Commit messages such as `feat(app): Ctrl+K search`.
- **PR body:** add the server impact assessment above to PR #107's body.

## Left to the builder

- Exact spacing, row height and the group label style, within the existing
  theme tokens.
- How the text cache subscribes to changes, whether per tab in `Tab` or in the
  `Search` entity.
- The precise subsequence-scoring weights.
- **Risk: keyboard handling inside the gpui-component input.** Up, Down,
  Enter and Shift+Enter must reach the search, not be consumed by the
  `InputState`. Verify this early, using capture-phase key handling on the
  search layer or the input's `InputEvent::PressEnter`. Goal 1 depends on it.
