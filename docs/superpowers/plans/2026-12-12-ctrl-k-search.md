# Ctrl+K search implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ctrl+K opens one box in the GPUI app that finds text across the
current document and the other open tabs (headings first, matches in
context), lists open tabs and Veil's actions, and lands on a result instantly.

**Architecture:**

- A GPUI-free core under `apps/veil/src/workspace/search/` does the work:
  - case-folded matching with byte-offset maps
  - per-tab text caches keyed by document version
  - grouped results with the selection rules
- A `Search` view entity owned by `Workspace` renders the box as a layer and
  drives the current tab's editor.
- `veil-editor` gains a search-highlight paint layer, `reveal` and scroll
  snapshot/restore.
- The overlay window reveals the same range when the user lands on a match.

**Tech stack:** Rust, gpui-pre 0.3.16, gpui-component 0.13.0, veil-doc (Loro).

**Spec:** `docs/superpowers/specs/2026-12-12-ctrl-k-search-design.md`. Read it
first; this plan argues from it.

## Global constraints

- **Branch:** all work is committed on `feature/gpui-ui-polish`, in the
  worktree `D:\Codebase\veil project\Veil-app\Veil-gpui-ui-polish` (the
  user's choice). It joins open PR #107. Never push without the user's go-ahead.
- **Shortcut:** Ctrl+K is a fixed workspace shortcut, not a `KeybindAction`.
  Do not touch the `overlay.json` `keybinds` object, which the 1.x Tauri app
  parses with `deny_unknown_fields`. A custom keybind bound to Ctrl+K wins.
- **Search only what is inside Veil:** open tabs, their documents and titles,
  and Veil's actions. No disk, no regex, no replace, no search options.
- **Speed:** search runs synchronously on the UI thread on every keystroke.
  Never spawn search work and never show a loading state. Text caches rebuild
  only when `VeilDoc::version()` changes.
- **Limits:**
  - `ROW_CAP = 200` match rows in the list
  - `PER_TAB_CAP = 20` rows per other tab
  - `LARGE_TAB_BYTES = 4 * 1024 * 1024` (larger tabs are searched only when
    current)
  - snippet context of about 40 characters (`SNIPPET_RADIUS = 20` chars each
    side)
- **Offsets** are UTF-8 byte offsets into the text of the document the editor
  shows, `Editor::view_doc()`. That is the source view in Markdown mode and the
  real document otherwise.
- **Motion:**
  - open uses `motion::enter(motion::FAST, Duration::ZERO)`, rising 4 px
    (the same body as `motion::rise_in`, which is fixed to `BASE`)
  - the selected-row highlight uses the `motion::LEAD` / `motion::TRAIL` morph,
    like `SettingsView::nav_bar`
  - closing is instant
  - everything respects `App::reduce_motion`
- **Copy:** placeholder `Search documents, tabs and actions`. Group labels
  `Sections`, `This document`, `Other tabs`, `Tabs`, `Actions`. Counter
  `{n} of {m}`, and `No results` when the query matches nothing.
- **Server impact: none.** This is a pure UI change, with no protocol or
  version bump.
- **Testing:** tests are written in the project's style
  (`#[gpui::test]`, `VisualTestContext`). Per AGENTS.md the user does the
  hands-on testing; run only the targeted test commands named in each task,
  never the full suite or `pnpm check`. Run `cargo fmt` and
  `cargo clippy -p veil-app -p veil-editor` before each commit.

## Review focus

The inputs the spec implies that are most likely to bite a real user. Each
line names the test that pins it.

1. **Lowercasing that changes byte length** (`İ`, `ẞ`, `Σ`). Highlights must
   still cover exactly the matched characters. Pinned by
   `fold_keeps_offsets_for_length_changing_chars` (Task 1).
2. **A collaborator edits while the box is open.** The current match keeps its
   place by position and the counter updates. Pinned by
   `remote_edit_while_open_keeps_current_match` (Task 6).
3. **The editor is in Markdown (source) mode.** Highlights must line up with
   the source text that is shown, and the overlay in the other mode is not
   revealed with wrong offsets. Pinned by `markdown_mode_highlights_source_text`
   (Task 4) and `overlay_skips_reveal_in_other_mode` (Task 7).
4. **Typing an action's name and pressing Enter** must never run it. Pinned by
   `typing_never_selects_an_action` (Task 3) and
   `enter_after_typing_save_does_not_save` (Task 5).
5. **The selected tab closes or changes while the box is open**, for example
   when a collaborator ends the session. The box must close instead of acting
   on a missing tab. Pinned by `closing_the_current_tab_closes_search`
   (Task 5).

---

## File structure

- **Create `apps/veil/src/workspace/search/matcher.rs`:** case fold with an
  offset map, substring find, fuzzy name score and snippets. Pure.
- **Create `apps/veil/src/workspace/search/text.rs`:** `TabText` (the cached
  searchable form of one tab) and `TextCache` (rebuilds on version change).
- **Create `apps/veil/src/workspace/search/results.rs`:** `Row`, `Group`,
  `Results` and `build()` (grouping, caps, Enter order and default
  selection). Pure.
- **Create `apps/veil/src/workspace/search/actions.rs`:** `SearchAction`
  (id, label, availability and shortcut lookup).
- **Create `apps/veil/src/workspace/search/mod.rs`:** the `Search` entity
  (input, state, keys and landing) and its `render`.
- **Modify `apps/veil/src/workspace/mod.rs`:** `mod search;`, the
  `search: Option<Entity<Search>>` field, Ctrl+K and Esc in `on_key_down`, a
  render layer, and closing search when the current tab changes or closes.
- **Modify `crates/veil-editor/src/editor.rs`, `element.rs`, `layout.rs`,
  `style.rs`:** the highlight layer, `reveal`, the scroll snapshot and
  `view_doc`.
- **Modify `apps/veil/src/overlay/mod.rs`:** `OverlayEvent::Reveal`,
  `Overlay::reveal`, and `OverlayView` handling it.
- **Tests:**
  - `crates/veil-editor/tests/search.rs`
  - `apps/veil/tests/search.rs`
  - additions to `apps/veil/tests/overlay.rs`
  - unit tests inside `matcher.rs`, `text.rs` and `results.rs`

---

### Task 1: Matcher

**Files:**

- Create: `apps/veil/src/workspace/search/matcher.rs` (with `#[cfg(test)] mod tests`)
- Create: `apps/veil/src/workspace/search/mod.rs` (for now only `pub(crate) mod matcher;`)
- Modify: `apps/veil/src/workspace/mod.rs` (add `mod search;`)

**Interfaces:**

- Produces:
  - `pub struct Folded { pub text: String, map: Vec<usize> }`. `text` is the
    lowercase fold. `map[i]` is the original byte offset of folded byte `i`,
    and `map.len() == text.len() + 1`.
  - `pub fn fold(text: &str) -> Folded`
  - `pub fn fold_query(query: &str) -> String`
  - `pub fn find_all(folded: &Folded, query: &str) -> Vec<Range<usize>>`, with
    `query` already folded. It returns original byte ranges, non-overlapping,
    in order, and is empty for an empty query.
  - `pub fn fuzzy_score(name: &str, query: &str) -> Option<u32>`
  - `#[derive(Clone, Debug, PartialEq)] pub struct Snippet { pub before: String, pub hit: String, pub after: String }`
  - `pub fn snippet(text: &str, range: Range<usize>) -> Snippet`

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn finds_case_insensitively() {
    let f = fold("Budget and BUDGET");
    assert_eq!(find_all(&f, &fold_query("budget")), vec![0..6, 11..17]);
}
#[test] fn fold_keeps_offsets_for_length_changing_chars() {
    // 'İ' is 2 bytes and folds to "i̇" (3 bytes).
    let text = "İstanbul İstanbul";
    let r = find_all(&fold(text), &fold_query("stanbul"));
    assert_eq!(r.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["stanbul", "stanbul"]);
    for r in &r { assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end)); }
}
#[test] fn matches_do_not_overlap() { assert_eq!(find_all(&fold("aaaa"), "aa"), vec![0..2, 2..4]); }
#[test] fn empty_query_finds_nothing() { assert!(find_all(&fold("abc"), "").is_empty()); }
#[test] fn fuzzy_matches_word_prefixes() {
    assert!(fuzzy_score("Copy invite link", "cpy inv").is_some());
    assert!(fuzzy_score("Copy invite link", "xyz").is_none());
    assert!(fuzzy_score("Save document", "save").unwrap() > fuzzy_score("Save document as", "sdas").unwrap_or(0));
}
#[test] fn snippet_cuts_at_line_ends_and_char_boundaries() {
    let text = "first line\nthe budget is fixed at ten thousand euros for now\nlast";
    let s = snippet(text, 15..21);
    assert_eq!(s.hit, "budget");
    assert!(!s.before.contains('\n') && !s.after.contains('\n'));
    assert!(s.after.ends_with('…'));
}
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --lib workspace::search::matcher`. Expected:
compile errors or FAIL.

- [ ] **Step 3: Implement `matcher.rs`.**
  - `fold` walks `char_indices`, pushes `c.to_lowercase()` and records the
    original offset for every byte pushed.
  - `find_all` uses `str::match_indices` on the folded text and maps the start
    with `map[s]` and the end with `map[s + q.len()]`. It must widen to char
    boundaries: an end that lands mid-fold maps to the next original char
    boundary.
  - `fuzzy_score` matches each whitespace-separated query token as an ordered
    subsequence after the previous one. It adds +3 per char at a word start and
    +2 per consecutive char, and returns `None` if any token fails.
  - `snippet` takes up to `SNIPPET_RADIUS` chars each side, stopping at `\n`,
    and adds `…` where it cut mid-line.

- [ ] **Step 4: Run the tests again**

Same command. Expected: PASS.

- [ ] **Step 5: Commit**

`git add apps/veil/src/workspace/search apps/veil/src/workspace/mod.rs`, then
`git commit -m "feat(app): search matcher with case folding and snippets"`.

---

### Task 2: Per-tab text cache

**Files:**

- Create: `apps/veil/src/workspace/search/text.rs` (with unit tests)
- Modify: `apps/veil/src/workspace/search/mod.rs` (add `pub(crate) mod text;`)

**Interfaces:**

- Consumes: `matcher::{fold, Folded}`
- Produces:
  - `pub struct Heading { pub range: Range<usize>, pub level: u8 }`, the
    heading line's content range.
  - `pub struct TabText { pub text: Arc<str>, pub folded: Folded, pub headings: Vec<Heading>, pub title: String, pub title_folded: Folded, pub large: bool }`
  - `impl TabText { pub fn heading_before(&self, at: usize) -> Option<&Heading> }`
  - `pub struct TextCache`, keyed by `u64` (the tab id's inner value)
  - `impl TextCache { pub fn get(&mut self, key: u64, doc: &VeilDoc, title: &str) -> &TabText; pub fn retain(&mut self, keys: &[u64]); pub fn builds(&self) -> usize }`.
    `builds` exists for tests.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn rebuilds_only_when_the_document_changes() {
    let doc = VeilDoc::new(); load_markdown(&doc, "# Plan\nbody\n", "t.md");
    let mut cache = TextCache::default();
    cache.get(1, &doc, "T"); cache.get(1, &doc, "T");
    assert_eq!(cache.builds(), 1);
    doc.insert(0, "x", Marks::default()).unwrap();
    cache.get(1, &doc, "T");
    assert_eq!(cache.builds(), 2);
}
#[test] fn collects_headings_with_ranges() {
    let doc = VeilDoc::new(); load_markdown(&doc, "# Plan\nbody\n## Risks\n", "t.md");
    let mut cache = TextCache::default();
    let t = cache.get(1, &doc, "T");
    let names: Vec<_> = t.headings.iter().map(|h| &t.text[h.range.clone()]).collect();
    assert_eq!(names, ["Plan", "Risks"]);
    assert_eq!(&t.text[t.heading_before(t.text.find("body").unwrap()).unwrap().range.clone()], "Plan");
}
#[test] fn title_change_alone_refolds_title() { /* get(1, doc, "A") then get(1, doc, "B"): title == "B" */ }
#[test] fn flags_large_tabs() { /* a doc of LARGE_TAB_BYTES + 1 bytes: large == true */ }
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --lib workspace::search::text`. Expected: FAIL.

- [ ] **Step 3: Implement `text.rs`.**
  - Key each entry by `doc.version()` bytes.
  - Build the text with `doc.text()`.
  - Build the headings from `doc.snapshot()` blocks whose
    `attrs.kind == BlockKind::Heading(level)`, using `block.start..block.end`.
  - Refold the title whenever it differs, without counting that as a build.

- [ ] **Step 4: Run the tests again**

Expected: PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): cache searchable tab text by document version"`.

---

### Task 3: Results, ordering and selection rules

**Files:**

- Create: `apps/veil/src/workspace/search/results.rs` (with unit tests)
- Create: `apps/veil/src/workspace/search/actions.rs`
- Modify: `apps/veil/src/workspace/search/mod.rs` (add the modules)

**Interfaces:**

- Consumes: `matcher::*`, `text::TabText`.
- Produces, in `actions.rs`:
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum SearchAction { NewDocument, OpenDocument, JoinDocument, SaveDocument, SaveDocumentAs, Share, CopyInvite, People, ToggleOverlay, Settings, CloseDocument }`.
    The variants are listed in the spec's display order.
  - `impl SearchAction { pub const ALL: [Self; 11]; pub fn label(self) -> &'static str }`. The labels
    are exactly: `New document`, `Open document…`, `Join with a link`,
    `Save document`, `Save document as…`, `Share…`, `Copy invite link`,
    `People`, `Show / hide overlay`, `Settings`, `Close document`.
- Produces, in `results.rs`:
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum Group { Sections, ThisDocument, OtherTabs, Tabs, Actions }`
  - `#[derive(Clone, Debug, PartialEq)] pub enum Row { Title { tab: u64 }, Section { tab: u64, range: Range<usize>, snippet: Snippet }, Match { tab: u64, range: Range<usize>, heading: Option<String>, snippet: Snippet }, More { tab: u64, count: usize }, Tab { tab: u64 }, Action(SearchAction) }`.
    `Snippet` derives `Clone, Debug, PartialEq`.
  - `pub struct Input<'a> { pub query: &'a str, pub current: Option<(u64, &'a TabText)>, pub others: Vec<(u64, &'a str /* label */, &'a TabText)>, pub tabs: Vec<(u64, &'a str)>, pub actions: Vec<SearchAction>, pub caret: usize }`.
    `actions` holds only the available ones.
  - `pub struct Results { pub rows: Vec<Row>, pub groups: Vec<(Group, Range<usize>)>, pub highlights: Vec<Range<usize>>, pub enter_order: Vec<Range<usize>>, pub selected: Option<usize> }`.
    - `highlights` covers every current-document match, uncapped: heading and
      body matches, in document order.
    - `enter_order` lists heading matches in list order, then body matches.
  - `pub fn build(input: &Input) -> Results`
  - `impl Results { pub fn row_of(&self, range: &Range<usize>) -> Option<usize>; pub fn counter(&self, current: Option<usize>) -> String }`.
    `current` is an index into `enter_order`. `counter` returns `{n} of {m}`,
    or `No results` when `rows` has no match rows.

- [ ] **Step 1: Write the failing tests**

They run on `TabText`s built through `TextCache` from Markdown fixtures.

```rust
#[test] fn groups_appear_in_spec_order_and_empty_groups_hide() // headings, body, another tab, a tab label, an action all match "plan"
#[test] fn heading_matches_go_to_sections_not_this_document()
#[test] fn title_hit_is_first_section_and_not_counted() // counter(Some(0)) == "1 of 2" with title + 2 body hits
#[test] fn default_selection_prefers_first_section()
#[test] fn default_selection_is_first_body_match_after_caret() // caret past the first match → second selected
#[test] fn typing_never_selects_an_action() {
    // query "save": no text hits, Action(SaveDocument) row present, selected == None
}
#[test] fn empty_query_lists_available_actions_with_first_selected()
#[test] fn other_tabs_cap_at_20_with_a_more_row() // 25 hits in other tab → 20 Match + More { count: 5 }
#[test] fn rows_cap_at_200_but_highlights_do_not() // 300 hits → 200 match rows, highlights.len() == 300
#[test] fn large_other_tab_is_skipped() // TabText.large in others → no OtherTabs rows
#[test] fn enter_order_is_headings_then_body()
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --lib workspace::search::results`. Expected: FAIL.

- [ ] **Step 3: Implement `build`.**
  - The title is matched with `find_all` on `title_folded`. Tab labels and
    actions are matched with `fuzzy_score`, sorted by score descending and
    then by the original order.
  - A body match whose range lies inside a heading's range becomes a
    `Section`. Other matches become a `Match` with
    `heading = heading_before(range.start)` text.
  - Apply `ROW_CAP` across the Sections, This document and Other tabs rows.
  - Selection:
    - With an empty query, select the first `Action` row.
    - Otherwise select the first `Section` row (not `Title`). Failing that,
      select the first `Match` row for the current tab with
      `range.start >= caret`, or the first current-tab `Match` row.
    - Failing that, `None`.

- [ ] **Step 4: Run the tests again**

Expected: PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): build grouped search results with safe default selection"`.

---

### Task 4: Editor highlights, reveal and scroll snapshot

**Files:**

- Modify: `crates/veil-editor/src/editor.rs`, `element.rs`, `layout.rs`, `style.rs`
- Modify: `apps/veil/src/workspace/mod.rs` (`editor_style` sets the two new colours)
- Modify: `apps/veil/src/overlay/mod.rs` (`editor_style` sets them too)
- Test: `crates/veil-editor/tests/search.rs`

**Interfaces:**

- Produces, on `Editor`:
  - `pub fn view_doc(&self) -> &Arc<VeilDoc>` returns the shown document,
    which is the source view in Markdown mode.
  - `pub fn set_search_highlights(&mut self, ranges: Vec<Range<usize>>, current: Option<usize>, cx: &mut Context<Self>)`.
    `current` indexes into `ranges`. An empty vec clears the highlights.
  - `pub fn search_highlights(&self) -> (&[Range<usize>], Option<usize>)`
  - `pub fn reveal(&mut self, range: Range<usize>, cx: &mut Context<Self>)`
    centres the range's line on the next prepaint, unless the line is already
    fully visible. It never moves the caret.
  - `pub fn scroll_top(&self) -> Pixels` and
    `pub fn set_scroll_top(&mut self, top: Pixels, cx: &mut Context<Self>)`.
- Produces, on `EditorStyle`: `pub search_match: Hsla` and
  `pub search_current: Hsla`. `workspace::editor_style` sets them to
  `theme.accent.opacity(0.18)` and `theme.accent.opacity(0.42)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test] fn text_offsets_align_with_blocks_for_tasks_rules_and_breaks(cx) {
    // load_markdown("- [ ] buy milk\n\n---\n\nline one  \nline two\n")
    // for each of "milk", "one", "two": range from doc.text().find(..)
    // the block at range.start (doc.block_at) has span text containing the word at range.start - block.start
}
#[gpui::test] fn highlights_follow_remote_edits_by_position(cx) // set [6..11], insert "XX" at 0 → search_highlights().0 == [8..13]
#[gpui::test] fn reveal_scrolls_a_far_line_into_view(cx) // 400-line doc, reveal(line 300 range) → scroll_top() > 0, caret unchanged
#[gpui::test] fn reveal_leaves_a_visible_line_alone(cx)
#[gpui::test] fn scroll_snapshot_round_trips(cx) // set_scroll_top(px(500.)) → scroll_top() == px(500.)
#[gpui::test] fn markdown_mode_highlights_source_text(cx) // set_mode(Markdown); view_doc().text() contains "# "; highlight of "# Plan" range is accepted and painted without panic
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-editor --test search`. Expected: FAIL.

- [ ] **Step 3: Implement.**
  - **Highlight storage:** store highlights as `(start, end)` veil-doc cursor
    pairs from `view_doc().cursor_at`, like `Marked`, so remote edits move
    them. Resolve them in `search_highlights` and in prepaint.
  - **Painting:** in `element.rs`, add `search: Vec<(Bounds<Pixels>, bool)>`
    to `Prepaint`, built from `layout.selection_rects(range)` for ranges that
    intersect the laid-out blocks only. Paint it right after `paint_groups` and
    before remote selections, using `style.search_match`, or
    `style.search_current` for the current range.
  - **Reveal:** handle `reveal` like `autoscroll`, through a
    `pending_reveal: Option<usize>` offset that is consumed in prepaint. Add
    `LayoutState::center_line(&mut self, line: usize, viewport: Pixels)` in
    `layout.rs`, using `heights.y_of`.
  - **Mode switches:** `switch_doc` clears the highlights.

- [ ] **Step 4: Run the tests again**

Expected: PASS. Also run `cargo test -p veil-editor --test remote_cursors`,
which should still PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(editor): search highlights, reveal and scroll snapshot"`.

---

### Task 5: The Search box, keys and landing in the current tab

**Files:**

- Modify: `apps/veil/src/workspace/search/mod.rs` (the `Search` entity)
- Modify: `apps/veil/src/workspace/mod.rs`
- Test: `apps/veil/tests/search.rs` (copy the `open` helper from `tests/workspace.rs`)

**Interfaces:**

- Consumes: Tasks 1–4.
- Produces:
  - `pub struct Search`, with private fields:
    - `input: Entity<InputState>`
    - `cache: TextCache`
    - `results: Results`
    - `selected: Option<usize>` (row)
    - `current: Option<usize>` (an `enter_order` index)
    - `origin: Origin { tab: TabId, selection: Selection, scroll: Pixels }`
  - `impl Search { pub fn query(&self, cx: &App) -> SharedString; pub fn counter(&self) -> String; pub fn selected_row(&self) -> Option<&Row>; pub fn rows(&self) -> &[Row] }`,
    for tests.
  - `pub enum SearchEvent { Close { restore: bool }, Land(Row), Run(SearchAction) }`,
    with `impl EventEmitter<SearchEvent> for Search`.
  - On `Workspace`:
    - `pub fn open_search(&mut self, window, cx)`
    - `pub fn close_search(&mut self, restore: bool, window, cx)`
    - `pub fn search(&self) -> Option<&Entity<Search>>`
    - `pub fn run_search_action(&mut self, action: SearchAction, window, cx)`
    - `pub(crate) fn search_actions(&self, cx: &App) -> Vec<SearchAction>`,
      which returns the available ones.

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test] fn ctrl_k_opens_and_focuses_search(cx)
#[gpui::test] fn typing_highlights_and_counts(cx) // doc "budget a\nb budget\n"; simulate_input("budget") → counter "1 of 2", editor search_highlights().0.len() == 2
#[gpui::test] fn enter_steps_and_shift_enter_steps_back_wrapping(cx) // "1 of 2" → enter "2 of 2" → enter "1 of 2" → shift-enter "2 of 2"
#[gpui::test] fn escape_restores_selection_and_scroll(cx)
#[gpui::test] fn ctrl_enter_lands_selects_match_and_focuses_editor(cx) // box closed, editor.selection() == match range, highlights cleared
#[gpui::test] fn arrows_move_through_all_rows(cx) // down/up reach the Actions rows; wrap at ends
#[gpui::test] fn enter_after_typing_save_does_not_save(cx) // empty doc, type "save", enter → no save dialog/prompt, box still open
#[gpui::test] fn empty_query_enter_runs_new_document(cx) // tab count +1, box closed
#[gpui::test] fn ctrl_k_again_selects_the_query(cx)
#[gpui::test] fn custom_keybind_on_ctrl_k_wins(cx) // Keybinds global with new_document = "Ctrl+K" → ctrl-k makes a tab, no search
#[gpui::test] fn ctrl_k_blocked_while_settings_open(cx)
#[gpui::test] fn closing_the_current_tab_closes_search(cx)
#[gpui::test] fn clicking_into_the_document_closes_and_keeps_match(cx)
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --test search`. Expected: FAIL.

- [ ] **Step 3: Implement.**
  - **Opening:** `on_key_down` handles Ctrl+K (`m.control && !m.alt && !m.shift && key == "k"`) only when `action.is_none()`, in the same
    position as the Ctrl+Tab branch and behind the same blocking conditions.
  - **Esc:** add `self.search.is_some()` as the first branch of the Esc chain,
    calling `close_search(true)`.
  - **Keys inside the box:** a `capture_key_down` on the box root intercepts
    `up`, `down`, `pageup`, `pagedown`, `enter`, `shift-enter` and
    `ctrl-enter` before `InputState` sees them, then calls
    `cx.stop_propagation()`. Do this first, and prove it with
    `enter_steps_and_shift_enter_steps_back_wrapping` before building further;
    the spec's named risk depends on it.
  - **On every `InputEvent::Change`:** rebuild through the cache from
    `editor.view_doc()` for each document tab, call `results::build`, push
    `results.highlights` plus the current index to the current editor, and call
    `reveal` on the selected match.
  - **Landing:** `Workspace` subscribes to `SearchEvent`.
  - **Tab changes:** `select`, `remove` and `select_index` close the search
    without restoring when the current tab changes.
  - **Clearing highlights:** closing always clears them on every editor it
    touched.
  - **Action dispatch:** `run_search_action` reuses the existing paths:
    - `new_document`, `open`, `join_tab`, `save(id, false/true)`
    - `request_share`, `copy_invite(id, false)`
    - `toggle_people(!people_open)`
    - `Overlay::global(cx)`, then `toggle_visible`
    - `open_settings(Section::General)`
    - `request_close`
  - **Availability:** matches the spec's table. Save, Save as, Share and Close
    need a Document tab. Copy invite needs a hosted session with a link.
    People needs a session.

- [ ] **Step 4: Run the tests again**

Expected: PASS. Also `cargo test -p veil-app --test workspace --test keybinds`,
which should still PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): Ctrl+K search box with find, stepping and landing"`.

---

### Task 6: Other tabs, tab rows, title rows and live updates

**Files:**

- Modify: `apps/veil/src/workspace/search/mod.rs`, `apps/veil/src/workspace/mod.rs`
- Test: `apps/veil/tests/search.rs`

**Interfaces:**

- Consumes: `SearchEvent::Land(Row)` from Task 5.
- Produces: `Workspace::land(&mut self, row: Row, window, cx)`. It handles
  `Match`/`Section` in another tab (select the tab, then select and reveal the
  range in its editor), `More` (select the tab and reopen search with the
  query kept), `Tab`, and `Title` (focus `title_input` and select the matched
  range in it).

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test] fn other_tab_match_switches_tab_and_selects(cx)
#[gpui::test] fn more_row_reopens_search_in_that_tab_with_query(cx)
#[gpui::test] fn tab_row_switches_tab(cx)
#[gpui::test] fn title_row_focuses_title_and_selects_match(cx)
#[gpui::test] fn remote_edit_while_open_keeps_current_match(cx) // current on 2nd hit; insert text at 0 via doc → still 2nd hit, counter same, highlight ranges shifted
#[gpui::test] fn remote_edit_adding_a_match_updates_counter(cx)
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --test search`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement.**
  - **Live updates:** `Search` subscribes to the current editor's
    `EditorEvent::Edited`, and to the doc change notifications the workspace
    already gets through `changed`. It re-runs the search without moving the
    selection. Keep the current match by matching on its highlight cursor:
    the resolved range of the old current highlight becomes the new
    `current`.

- [ ] **Step 4: Run the tests again**

Expected: PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): search other tabs, titles and tab names, live while open"`.

---

### Task 7: The overlay follows on landing

**Files:**

- Modify: `apps/veil/src/overlay/mod.rs`
- Modify: `apps/veil/src/workspace/mod.rs` (`land` calls the overlay)
- Test: `apps/veil/tests/overlay.rs`

**Interfaces:**

- Produces:
  - `OverlayEvent::Reveal { tab: TabId, range: Range<usize>, mode: EditorMode }`
  - `Overlay::reveal(&mut self, tab: TabId, range: Range<usize>, mode: EditorMode, cx)`
    emits it.
  - `OverlayView` subscribes. When `bound` is that tab and its editor's
    `mode()` equals `mode`, it calls `editor.reveal(range)`; otherwise it does
    nothing.

- [ ] **Step 1: Write the failing tests** (using the existing `Harness`)

```rust
#[gpui::test] fn landing_on_a_match_scrolls_the_overlay(cx) // long doc; land via workspace; overlay editor scroll_top() > 0
#[gpui::test] fn stepping_does_not_scroll_the_overlay(cx) // open search, enter twice → overlay scroll_top() unchanged
#[gpui::test] fn overlay_skips_reveal_in_other_mode(cx) // overlay in Markdown mode, main in Rich → scroll unchanged
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --test overlay`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement.** Call the overlay from `Workspace::land` for
      `Match` and `Section` rows only, after the main editor's reveal.

- [ ] **Step 4: Run the tests again**

Expected: PASS, including the existing overlay tests.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): the overlay follows when landing on a search match"`.

---

### Task 8: Look and motion

**Files:**

- Modify: `apps/veil/src/workspace/search/mod.rs` (`render`)
- Test: `apps/veil/tests/search.rs`

**Interfaces:**

- Consumes: `motion::{enter, FAST, LEAD, TRAIL}`, `ui::kbd`, `Theme`, and
  `Keybinds` for shortcut labels.

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test] fn rows_show_snippet_with_heading_prefix(cx) // debug_bounds / element ids "search-row-{i}" exist; row 0 label contains "Plan · "
#[gpui::test] fn action_rows_show_live_shortcuts(cx) // rebinding NewDocument to Ctrl+Shift+N shows "Ctrl+Shift+N" (element "search-shortcut-NewDocument")
#[gpui::test] fn clicking_a_row_lands(cx) // simulate_click on "search-row-1" bounds
#[gpui::test] fn renders_with_reduce_motion(cx) // cx.update(|_, cx| cx.set_reduce_motion(true)); open; no panic, row 0 visible
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p veil-app --test search`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement the render.**
  - **Layer:** an absolute layer over the document area, with no dim, top
    centre, 560 px wide and 72 px from the top. It is rendered next to
    `render_share_layers` (search goes beneath share layers; it cannot be open
    at the same time).
  - **Surface:** the Share dialog's tokens (background, border and radius).
  - **Input row:** the input with the placeholder, and the counter on the
    right (muted).
  - **List:** `max_h` of 60 % of the window, scrolling with `overflow_y_scroll`
    and a tracked scroll handle that keeps the selected row in view. Group
    labels are small, muted, uppercase. Rows are 32 px high; the match text is
    emphasised (`theme.text`, semibold) and the context is muted. Action rows
    show `ui::kbd(shortcut)` from the live `Keybinds` (or the fixed workspace
    shortcuts), or nothing.
  - **Selected-row highlight:** one absolutely positioned rounded bar whose
    top and bottom follow `LEAD`/`TRAIL` springs, keyed by selected index and
    direction, exactly as `SettingsView::nav_bar`. Row offsets come from the
    fixed 32 px rows plus group label heights.
  - **Open animation:** `box.with_animation("search-box", motion::enter(motion::FAST, Duration::ZERO), |e, t| e.relative().top(px(4. * (1. - t))).opacity(t))`.
  - **Row ids:** `search-row-{i}`, and `search-shortcut-{action:?}` on
    shortcuts.

- [ ] **Step 4: Run the tests again**

Expected: PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(app): the search box's look, morphing selection and open motion"`.

---

### Task 9: Wrap-up

- [ ] **Step 1:** check the spec against the work. For every goal, constraint
      and decided item in
      `docs/superpowers/specs/2026-12-12-ctrl-k-search-design.md`, find the commit
      that implements it, and note any gaps.
- [ ] **Step 2:** run `cargo fmt --check` and
      `cargo clippy -p veil-app -p veil-editor -- -D warnings`. Expected: clean.
- [ ] **Step 3:** run `cargo build -p veil-app`, so the user can test the
      debug executable. Expected: success.
- [ ] **Step 4:** draft the PR #107 body addition for the user to approve. It
      covers the Ctrl+K search summary, the server impact assessment ("none: pure
      UI") and what was and wasn't verified. Do not push or edit the PR without
      the user's go-ahead.
