# Plan 1b — Move veil-doc from yrs to Loro

> **For coding agents (Codex):** Work task by task in order and tick each `- [ ]` step as you go. This plan explicitly authorizes running the tests and commands it lists, overriding the "skip local tests" default in `AGENTS.md`. All other `AGENTS.md` rules apply (own worktree as a sibling of `Veil`, Conventional Commits, PR into `develop` with a server-impact assessment). Use the names in the **Interfaces** blocks exactly; later plans depend on them. If something can't be built as specified, stop and report instead of improvising.

**Goal:** Replace the yrs engine inside `crates/veil-doc` with Loro, keep the crate's public editing API and all behaviour tests, and make every per-keystroke operation independent of document size.

**Why (decided by the user, 2026-12-09):** Loro gives well-defined concurrent formatting (Peritext-style marks with explicit expand rules), built-in version history for a future "see earlier versions" feature, and fast position lookups. yrs is dropped entirely.

**Architecture:** One `LoroDoc` per tab with two `LoroText` containers: `"title"` (plain) and `"document"` (body). The body keeps the same linear model as plan 1: inline marks are Loro marks on text ranges; block formatting is a set of Loro marks on each line's terminating `\n` character. A small **line index** (a Ropey mirror of the body and a balanced, line-counted tree of block attributes) is kept incrementally in sync from Loro's change events, so every operation finds lines, validates offsets and reads formatting in O(log n) without copying the text. The Markdown reader/writer (`src/markdown/parse.rs`, `write.rs`) works on `Vec<Block>` and is kept unchanged.

**Tech Stack:** `loro =1.20.0`, `imbl 7` for the chunked attribute index, `ropey 1` with `default-features = false` (so only `\n` ends a line — `U+2028` hard breaks and `\r` must not), `pulldown-cmark 0.13`, `similar 2`, `thiserror 2`, `proptest 1` (dev).

**Spec:** `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` (_Document model_). Supersedes the engine parts of plan 1 (`2026-12-09-1-veil-doc.md`); plan 1's tests and behaviour rules remain the reference for _what_ each operation does.

**Starting point:** branch `feature/gpui-rewrite` at or after commit `ccb3fec`. Plan 1 Tasks 1–6 are complete and reviewed on yrs; Task 7 (`apply_markdown`, `src/doc/apply.rs`) was implemented but failed review (see Task 4 below) and is redone here. Read `.superpowers/sdd/2026-12-09-1-veil-doc/progress.md` if present for the rulings made during plan 1 (empty initial body, Enter at line start, join rule, etc.); they all still apply.

## Global Constraints

- Crate `crates/veil-doc`; no GPUI, tokio or networking dependencies. Remove `yrs` from the crate (it stays only in `packages/host` until cutover).
- Container names: body `"document"`, title `"title"`.
- **Text style config** (identical on every peer; call `LoroDoc::config_text_style` in every constructor before any edit): inline `bold`, `italic`, `strike` → `ExpandType::After`; inline `code` → `ExpandType::None`; line keys `header`, `list`, `indent`, `blockquote`, `code-block`, `rule` → `ExpandType::None`. Each key always uses the same expand type.
- **Line attributes** are marks on exactly the `\n` character that ends the line (range `[i, i+1)` in UTF-8 bytes). Values: `header` 1|2|3, `list` "bullet"|"ordered"|"checked"|"unchecked", `indent` 1..=8 (absent when 0), `blockquote` true, `code-block` string language ("" = none), `rule` true. Removing = `unmark`. Inline marks are never applied to `\n` characters; line marks are never applied to other characters.
- Public offsets are **UTF-8 byte offsets** (use Loro's `*_utf8` methods / `convert_pos`). Offsets not on a char boundary → `DocError::Boundary`; out of range → `DocError::Range`; never panic, including on any input from a remote peer.
- New docs have an **empty body** (no seeded `\n`); every editing op materializes the trailing `\n` first. Non-empty body always ends with `\n` for local ops; a remote body lacking it is tolerated by `snapshot()` (normalize on read, never write to repair).
- Hard break = `U+2028` inside a line.
- Peer ids: random `u64` per `VeilDoc::new()`; a hidden `#[doc(hidden)] with_peer_id(u64)` exists for tests only.
- The raw `LoroDoc` is never exposed publicly. All writes go through one internal helper that commits with an origin; local edits use origin `"veil-local"`; loads use `"veil-load"` and are excluded from undo (`UndoManager::add_exclude_origin_prefix("veil-load")`); remote imports are never undoable.
- `VeilDoc: Send + Sync`. Observer callbacks must not call back into the `VeilDoc` (documented; forward bytes to a channel).
- **Performance budgets** (release build, enforced by tests in Task 5 using generous ratios so CI noise doesn't flake): on a 100 000-line (~5 MB) document, any single editing op ≤ 1 ms; `import` of a one-keystroke remote change ≤ 2 ms; `marks_at`, `block_at` ≤ 50 µs; `apply_markdown` for a one-line change ≤ 20 ms; load 100 000 lines ≤ 1 s. Single-keystroke edits and remote updates, cursor lookups, and paragraph lookups must not scan the document. Range operations may scale with the affected range. Whole-document reads, Markdown operations, and full synchronization may scale with their input or output, including the history serialized by a full snapshot.
- Never log document contents.

## Review Focus

1. **Two people bold overlapping ranges while a third types at the edge** → all peers converge; typed text gets bold exactly per the expand rules (typing right after a bold word continues bold; typing right after inline code does not). Test in Task 3.
2. **Remote edit arrives while the line index is mid-update** (local op validating) → no stale-offset panic; ops validate against the index state inside the same lock. Test in Task 3.
3. **Line index drifts from Loro's real text** after random concurrent edits, undo/redo and imports → proptest asserts index == Loro text and per-line attrs == Loro marks after every step. Task 3.
4. **Applying edited Markdown to a large document with scattered changes** (replace-all) → edit stays minimal, collaborator's concurrent change elsewhere survives, no timeout fallback. Task 4.
5. **Foreign or unknown content in the body** (embeds, unknown mark keys from a future version) → preserved, never deleted by our ops or by `apply_markdown`, never causes a panic. Tasks 1 and 4.

---

## Implementation notes

- The attribute tree uses `imbl::Vector`, an RRB tree. It retains raw known
  marks alongside the resolved block style so removing a higher-priority
  mark can reveal a lower-priority mark written by another peer.
- Loro 1.20.0 text inserts carry strings only. Unknown mark keys are
  preserved, and Veil skips deleting text that carries them.
- Typing after an observed bold span follows its configured expansion.
  When the insertion and the bold boundary are concurrent, Loro orders
  their anchors deterministically. Tests cover both resulting styles and
  verify peer agreement.
- Loro checkpoints alone do not prevent timed undo merging. Explicit
  single-commit undo groups enforce the boundaries around Markdown apply
  and after `stop_capturing`.
- Markdown can reuse the previous parse for isolated alphabetic edits in
  supported blocks. The fast path checks the Loro version, affected block,
  and formatting before editing. General Markdown uses the full parse and
  the line and character diff.

## Interfaces kept (public API stays source-compatible)

`VeilDoc::{new, text, len, is_empty, snapshot, fingerprint, title, set_title, insert, delete, toggle_mark, marks_at, block_at, set_block_kind, indent, toggle_quote, toggle_task, split_block, join_backward, insert_rule, undo, redo, stop_capturing}`, `save_markdown`, `load_markdown`, `apply_markdown`, `write_blocks`, `suggested_filename`, and all `model.rs` types keep their current signatures and behaviour (see plan 1 and the existing tests).

## Interfaces changed

```rust
impl VeilDoc {
    pub fn peer_id(&self) -> u64;                                   // replaces client_id()
    pub fn version(&self) -> Vec<u8>;                               // encoded oplog VersionVector; replaces state_vector()
    pub fn export_since(&self, remote_version: &[u8]) -> Result<Vec<u8>, DocError>; // ExportMode::Updates; replaces encode_diff()
    pub fn export_snapshot(&self) -> Vec<u8>;                       // full history snapshot (for late joiners / future version history)
    pub fn import(&self, bytes: &[u8]) -> Result<(), DocError>;     // replaces apply_update(); never undoable; updates the line index
    pub fn observe_local_updates(&self, f: impl Fn(&[u8]) + Send + Sync + 'static) -> UpdateSubscription; // replaces observe_updates(); fires for LOCAL commits only (remote bytes are forwarded by veil-net's relay, not re-emitted)
}
```

`DocError::Update` is kept for undecodable/invalid imports.

## Interfaces added (needed by the editor and veil-net for size-independent speed)

```rust
pub struct ChangedLines { pub start: usize, pub old_count: usize, pub new_count: usize } // line range replaced by an edit (local or remote)
impl VeilDoc {
    pub fn line_count(&self) -> usize;
    pub fn blocks(&self, lines: Range<usize>) -> Vec<Block>;          // O(log n + size of range); Block.start/end are absolute byte offsets
    pub fn line_of(&self, at: usize) -> usize;
    pub fn observe_changes(&self, f: impl Fn(&[ChangedLines]) + Send + Sync + 'static) -> UpdateSubscription; // after every commit/import, in order
    pub fn cursor_at(&self, at: usize, sticks_after: bool) -> Vec<u8>; // encoded loro Cursor (stable across remote edits)
    pub fn resolve_cursor(&self, cursor: &[u8]) -> Option<usize>;      // current byte offset, None if undecodable
}
```

These are implemented in Task 2 (`line_count`, `blocks`, `line_of`, `observe_changes`) and Task 3 (`cursor_at`, `resolve_cursor`), each with tests: `blocks_range_matches_snapshot_slice`, `observe_changes_reports_exact_lines` (local insert, split, join, remote import), `cursor_survives_remote_insert_before_it`.

---

### Task 1: Engine swap — core, text ops, foreign content

**Files:** Modify `crates/veil-doc/Cargo.toml`, `src/lib.rs`, `src/model.rs` (attr conversion to/from `LoroValue`), `src/doc.rs`; Delete nothing from `tests/`.

- [x] **Step 1:** Replace yrs with Loro in `Cargo.toml`. Port `VeilDoc::new`, `with_peer_id`, the internal commit helper (origins per Global Constraints), `text`, `len`, `is_empty`, `snapshot` (from `LoroText::to_delta` / `slice_delta`; marks → `Marks`, `\n` marks → `BlockAttrs`; unknown keys ignored), `fingerprint`, `title`, `set_title` (minimal diff), `insert`, `delete` (join rule), `toggle_mark`, `marks_at`. Inline marks are applied with `mark_utf8`/`unmark` per Global Constraints, never on `\n`.
- [x] **Step 2:** Make `tests/text_ops.rs` and the Task-1 tests in `tests/block_ops.rs` compile against the new engine without changing their assertions (only replace yrs-specific helpers, e.g. client-id or raw-doc helpers, with the new APIs).
- [x] **Step 3:** Add tests: `expand_rules_match_config` (type after bold → bold; type after code → plain; type right before a heading's `\n` → line attrs unchanged), `unknown_mark_keys_survive_edits` (a peer marks a range with key `"comment"` configured on its side; our ops never remove it and `snapshot` ignores it), `string_and_container_embeds_never_panic` (if Loro text can contain them via `apply_delta` with non-string inserts, ensure ops and snapshot treat them as opaque, 1-unit, preserved).
- [x] **Step 4:** `cargo test -p veil-doc --test text_ops` and `--test block_ops` (Task-1 tests only may still fail for block ops — those move in Task 2; mark them `#[ignore = "ported in plan 1b Task 2"]` temporarily) → pass. `cargo clippy -p veil-doc --all-targets -- -D warnings`.
- [x] **Step 5:** Commit `refactor(doc)!: run veil-doc on Loro`.

### Task 2: Line index and block ops

**Interfaces — Produces (crate-internal):**

```rust
pub(crate) struct LineIndex { /* ropey::Rope of the body + balanced tree of dense attribute chunks */ }
impl LineIndex {
    pub fn apply(&mut self, delta: &[loro::TextDelta]) -> Vec<ChangedLines>;   // event delta in UTF-8 coordinates (convert if Loro reports Unicode/event indices)
    pub fn line_of(&self, byte: usize) -> usize;  pub fn line_range(&self, line: usize) -> Range<usize>;
    pub fn attrs(&self, line: usize) -> &BlockAttrs;  pub fn is_char_boundary(&self, byte: usize) -> bool;  pub fn len(&self) -> usize;
}
```

Each leaf stores a bounded chunk with one entry per terminating newline. Internal nodes track subtree line counts so splitting or joining a line only updates the affected chunks and their ancestors. Range reads descend once and iterate through consecutive leaf entries.

Kept in sync by subscribing to the body container (`LoroDoc::subscribe`) for local _and_ remote events; all ops read it under the same lock they write with. Port `block_at`, `set_block_kind`, `indent`, `toggle_quote`, `toggle_task`, `split_block`, `join_backward`, `insert_rule` to use it (line attrs via `mark_utf8`/`unmark` on the `\n`). Replace any whole-text scans in Task 1 ops (`check_offset`, `line_at`, `marks_at`) with index lookups.

- [x] Step 1: Un-ignore and pass all of `tests/block_ops.rs` unchanged. Step 2: add `line_index_matches_text_after_every_op` (unit; after each of 1 000 random local ops assert `index.rope == body.to_string()` and attrs == snapshot attrs). Step 3: `cargo test -p veil-doc` (sync/markdown suites may still fail until Tasks 3–4 — allowed only for those files). Step 4: Commit `feat(doc): incremental line index for O(log n) edits`.

### Task 3: Undo, sync, convergence

Port undo to `loro::UndoManager` (merge interval 500 ms, `add_exclude_origin_prefix("veil-load")`, remote imports excluded, `stop_capturing` → `record_new_checkpoint`), and the new sync interface above (`version`, `export_since`, `export_snapshot`, `import`, `observe_local_updates`, `peer_id`). Keep `VeilDoc: Send + Sync`; any Loro type that is not `Sync` lives behind the same mutex that serializes local writes, and imports take that mutex too.

- [x] Step 1: Port `tests/sync.rs` to the new names without weakening assertions (undo only local, concurrent Enter/Backspace converge, join+format converge, two-thread stress, revalidation in the gap, random-ops proptest with 3 peers).
- [x] Step 2: Extend the proptest: add `toggle_mark` on overlapping ranges by different peers, `indent`, `toggle_quote`, `insert_rule`, `undo`/`redo` steps, and after every sync assert (a) all peers' `snapshot()`s equal, (b) each peer's `LineIndex` equals its Loro text and marks (Review Focus 3).
- [x] Step 3: Add `concurrent_bold_and_typing_at_edge` (Review Focus 1) and `import_during_local_op_never_panics` (Review Focus 2).
- [x] Step 4: `cargo test -p veil-doc --test sync` → pass. Commit `feat(doc): Loro undo and sync`.

### Task 4: Markdown load and apply on Loro

`load_markdown`: build the body as one `apply_delta` (full mark sets per piece, coalesced) in a single `"veil-load"` commit; title in the same commit; doc must be fresh (else no-op). `parse.rs`/`write.rs` unchanged except for compile fixes.
`apply_markdown` (redo of plan 1 Task 7, which failed review): one `"veil-local"` commit, its own undo step (`record_new_checkpoint` before and after, **skipped entirely when nothing changes** so a no-op apply never splits the user's undo group); compute the edit with a **line diff first, then a char diff only inside paired replaced line hunks — no timeout**; insert with explicit full mark sets; reformat only differing runs; never delete content our model doesn't understand (embeds, unknown marks are retained); title in the same commit.

- [x] Step 1: Pass all of `tests/markdown.rs` (plan 1 Tasks 5–6 tests) unchanged.
- [x] Step 2: Add plan 1 Task 7's tests: `applies_edited_source`, `keeps_concurrent_edit_elsewhere`, `apply_is_one_undo_step` (inputs in plan 1 Task 7), plus `scattered_edit_stays_minimal` (3 000 paragraphs, replace a word in every one, a peer concurrently deletes a word in paragraph 1500 → deletion survives; update size < 10 % of the document), `no_op_apply_emits_nothing_and_keeps_undo_group`, `apply_keeps_foreign_content`.
- [x] Step 3: Delete `src/doc/apply.rs`'s yrs implementation and replace it. `cargo test -p veil-doc` → all suites pass. Commit `feat(doc): Markdown load and apply on Loro`.

### Task 5: Performance budgets

**Files:** `crates/veil-doc/tests/perf.rs` (`#[ignore]` by default; CI runs `cargo test -p veil-doc --release --test perf -- --ignored`), `.github/workflows/ci.yml` (add that step to the Rust job).

- [x] Step 1: Build a 100 000-line document (mixed paragraphs, lists, headings, bold runs). For each budget in Global Constraints, measure the median of 21 runs and assert it is within the budget × 3 (headroom for CI machines); additionally assert scaling: single-keystroke typing on 100 000 lines takes less than 3× the time on 10 000 lines.
- [x] Step 2: Run locally in release → pass; record the measured medians in the PR.
- [x] Step 3: Commit `test(doc): enforce editing performance budgets`.

### Task 6: Docs and PR

- [x] Step 1: Update `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` _Document model_ only if anything in this plan changed during implementation (the controller already updated it for Loro).
- [x] Step 2: `cargo fmt --check`, `cargo clippy -p veil-doc --all-targets -- -D warnings`, `cargo test -p veil-doc`, `cargo test -p veil-doc --release --test perf -- --ignored` → pass; `cargo build` at the workspace root succeeds.
- [x] Step 3: Push and open the PR into `develop`: `feat(doc): add veil-doc document model on Loro for the GPUI client`. Body: summary, link to the spec and plans 1/1b, validation actually run (with perf medians), server impact: "No server contract change; crate is not used by any shipped client."

Validation and performance medians are recorded in [PR #92](https://github.com/ahmad-fatayerji/veil/pull/92).
