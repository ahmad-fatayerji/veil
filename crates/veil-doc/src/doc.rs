//! The collaborative document: a yrs `Doc` with a body text and a title text.

use similar::{ChangeTag, TextDiff};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

mod apply;
mod blocks;

use yrs::types::text::Diff;
use yrs::types::Attrs;
use yrs::types::Delta;
use yrs::undo::{Options as UndoOptions, UndoManager};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Doc, GetString, In, OffsetKind, Options, Origin, Out, ReadTxn, StateVector, Text, TextRef,
    Transact, TransactionMut, Update,
};

use crate::model::{
    Block, BlockAttrs, DocError, Mark, Marks, Span, BLOCK_KEYS, DOCUMENT_TEXT, TITLE_TEXT,
};

/// Origin tag for every local write, so an undo manager can track only the
/// local user's edits.
pub(crate) const LOCAL_ORIGIN: &str = "veil-local";
/// Origin of updates received from peers; never captured by undo.
const REMOTE_ORIGIN: &str = "veil-remote";
/// Origin of the transaction that materializes the trailing `'\n'` of an
/// empty body. Untracked, so undoing the first edit never removes the line
/// ending that a collaborator may have typed in front of.
const MATERIALIZE_ORIGIN: &str = "veil-materialize";
/// Origin of the transaction that loads a file into a fresh document.
/// Untracked, so loading is never an undo step.
const LOAD_ORIGIN: &str = "veil-load";
/// Local edits closer together than this form one undo step.
const CAPTURE_TIMEOUT_MILLIS: u64 = 500;

/// The undo manager behind its mutex.
///
/// yrs runs the manager's after-transaction hook on every committed write
/// transaction, mutating the manager through a raw pointer. So every write
/// transaction on the doc (local, materializing, remote, (un)subscribing) is
/// opened and committed while this mutex is held, the same lock `undo`,
/// `redo` and `stop_capturing` take. Lock order: this mutex, then the yrs
/// transaction.
type SharedUndo = Arc<Mutex<UndoManager<()>>>;

/// Proof that the undo mutex is held; see [`SharedUndo`].
pub(crate) type UndoLock<'a> = MutexGuard<'a, UndoManager<()>>;

fn lock_undo(undo: &Mutex<UndoManager<()>>) -> UndoLock<'_> {
    undo.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
type EditGapHook = Box<dyn Fn(&VeilDoc) + Send>;

pub struct VeilDoc {
    doc: Doc,
    body: TextRef,
    title: TextRef,
    undo: SharedUndo,
    /// Test hook run between validating an edit and opening its transaction.
    #[cfg(test)]
    edit_gap: Mutex<Option<EditGapHook>>,
}

/// Keeps an [`VeilDoc::observe_updates`] callback registered; dropping it
/// unsubscribes.
#[must_use = "dropping the subscription unsubscribes immediately"]
pub struct UpdateSubscription {
    doc: Doc,
    undo: SharedUndo,
    key: Origin,
}

impl Drop for UpdateSubscription {
    fn drop(&mut self) {
        let _lock = lock_undo(&self.undo);
        let txn = self.doc.transact_mut();
        txn.unobserve_update_v1(self.key.clone());
    }
}

impl Default for VeilDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl VeilDoc {
    /// A new document with an empty body. Nothing is written, so a guest's
    /// fresh doc never duplicates the host's line ending when synced; the
    /// snapshot of an empty body is one empty paragraph.
    pub fn new() -> Self {
        Self::with_options(Options {
            offset_kind: OffsetKind::Bytes,
            ..Default::default()
        })
    }

    /// A new document with a fixed yrs client id, so tests can reproduce a
    /// particular merge order. Real peers must use [`Self::new`].
    #[doc(hidden)]
    pub fn with_client_id(client_id: u64) -> Self {
        Self::with_options(Options {
            offset_kind: OffsetKind::Bytes,
            client_id: yrs::ClientID::new(client_id),
            ..Default::default()
        })
    }

    fn with_options(options: Options) -> Self {
        let doc = Doc::with_options(options);
        let body = doc.get_or_insert_text(DOCUMENT_TEXT);
        let title = doc.get_or_insert_text(TITLE_TEXT);
        let mut undo = UndoManager::with_options(UndoOptions {
            capture_timeout_millis: CAPTURE_TIMEOUT_MILLIS,
            tracked_origins: [Origin::from(LOCAL_ORIGIN)].into(),
            ..UndoOptions::default()
        });
        undo.expand_scope(&doc, &body);
        undo.expand_scope(&doc, &title);
        VeilDoc {
            doc,
            body,
            title,
            undo: Arc::new(Mutex::new(undo)),
            #[cfg(test)]
            edit_gap: Mutex::new(None),
        }
    }

    /// Takes the undo mutex; hold it across any write transaction.
    pub(crate) fn lock(&self) -> UndoLock<'_> {
        lock_undo(&self.undo)
    }

    /// Reverts the latest local undo step (edits by peers are never undone).
    /// Returns whether anything changed.
    pub fn undo(&self) -> bool {
        self.lock().undo_blocking()
    }

    /// Re-applies the latest undone step. Returns whether anything changed.
    pub fn redo(&self) -> bool {
        self.lock().redo_blocking()
    }

    /// Ends the current undo step: the next local edit starts a new one even
    /// within the capture timeout (e.g. at word boundaries).
    pub fn stop_capturing(&self) {
        self.lock().reset();
    }

    /// The encoded (v1) state vector, to send to a peer.
    pub fn state_vector(&self) -> Vec<u8> {
        self.doc.transact().state_vector().encode_v1()
    }

    /// Everything this doc has that a peer with `remote_state_vector`
    /// lacks, as a v1 update.
    pub fn encode_diff(&self, remote_state_vector: &[u8]) -> Result<Vec<u8>, DocError> {
        let sv = StateVector::decode_v1(remote_state_vector).map_err(|_| DocError::Update)?;
        Ok(self.doc.transact().encode_diff_v1(&sv))
    }

    /// Applies a v1 update from a peer. It is tagged with a remote origin, so
    /// it is never captured by undo.
    pub fn apply_update(&self, update: &[u8]) -> Result<(), DocError> {
        let update = Update::decode_v1(update).map_err(|_| DocError::Update)?;
        let _lock = self.lock();
        let mut txn = self.doc.transact_mut_with(REMOTE_ORIGIN);
        txn.apply_update(update).map_err(|_| DocError::Update)
    }

    /// Calls `f` with the v1 update of every committed transaction, local or
    /// remote, until the returned subscription is dropped.
    ///
    /// `f` runs while the doc is locked for writing: it must not call back
    /// into this `VeilDoc` (or drop its subscription), which would deadlock.
    /// Forward the bytes to a channel instead.
    pub fn observe_updates(&self, f: impl Fn(&[u8]) + Send + Sync + 'static) -> UpdateSubscription {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let key = Origin::from(format!(
            "veil-updates-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        {
            let _lock = self.lock();
            let mut txn = self.doc.transact_mut();
            txn.observe_update_v1(key.clone(), move |_, event| f(&event.update));
        }
        UpdateSubscription {
            doc: self.doc.clone(),
            undo: self.undo.clone(),
            key,
        }
    }

    /// This replica's yrs client id. The raw yrs document stays private
    /// (every write transaction must hold the undo lock), so sync goes through
    /// [`Self::state_vector`], [`Self::encode_diff`] and
    /// [`Self::apply_update`]; awareness lives on a separate `yrs::Doc`
    /// created with this same client id.
    pub fn client_id(&self) -> u64 {
        self.doc.client_id().get()
    }

    /// Opens a write transaction tagged with the local origin. Every local
    /// write goes through here; the transaction borrows `_lock`, so it always
    /// commits before the undo mutex is released.
    pub(crate) fn local_txn<'a>(&'a self, _lock: &'a UndoLock<'_>) -> TransactionMut<'a> {
        self.doc.transact_mut_with(LOCAL_ORIGIN)
    }

    /// Opens a write transaction tagged with the untracked load origin, under
    /// `_lock` like [`Self::local_txn`]. Undo never captures it.
    fn load_txn<'a>(&'a self, _lock: &'a UndoLock<'_>) -> TransactionMut<'a> {
        self.doc.transact_mut_with(LOAD_ORIGIN)
    }

    /// Writes `title` and `blocks` into a fresh document in one transaction
    /// that undo does not track. Every span and line ending carries its full
    /// attribute map. `start`/`end` of the blocks are ignored. If the body or
    /// the title already holds anything (checked inside the transaction),
    /// nothing is written and `false` is returned; likewise for a body too
    /// long for yrs offsets.
    pub(crate) fn load_blocks(&self, title: &str, blocks: &[Block]) -> bool {
        let total: usize = blocks
            .iter()
            .map(|b| 1 + b.spans.iter().map(|s| s.text.len()).sum::<usize>())
            .sum();
        if to_u32(total).is_err() {
            return false;
        }
        let lock = self.lock();
        let mut txn = self.load_txn(&lock);
        if self.body.len(&txn) != 0 || self.title.len(&txn) != 0 {
            return false;
        }
        // Each piece carries its full attribute map: every inline and every
        // line key, absent ones `Null`, so nothing inherits formatting.
        // Neighbouring pieces with equal maps are written as one chunk, and
        // the chunks as one delta with a moving cursor. Inserting piece by
        // piece at absolute offsets is quadratic: each insert seeks from the
        // start, and yrs squashes the many adjacent unformatted items on
        // commit by copying the growing string.
        let mut chunks: Vec<(String, Attrs)> = Vec::new();
        let mut push = |text: &str, attrs: Attrs| match chunks.last_mut() {
            Some((last, last_attrs)) if *last_attrs == attrs => last.push_str(text),
            _ => chunks.push((text.to_owned(), attrs)),
        };
        let plain_line = BlockAttrs::default().to_attrs();
        let plain_text = Marks::default().to_attrs();
        for block in blocks {
            for span in block.spans.iter().filter(|s| !s.text.is_empty()) {
                let mut attrs = span.marks.to_attrs();
                attrs.extend(plain_line.clone());
                push(&span.text, attrs);
            }
            let mut attrs = block.attrs.to_attrs();
            attrs.extend(plain_text.clone());
            push("\n", attrs);
        }
        let delta = chunks
            .into_iter()
            .map(|(text, attrs)| Delta::Inserted(In::Any(Any::from(text)), Some(Box::new(attrs))));
        self.body.apply_delta(&mut txn, delta);
        if !title.is_empty() {
            self.title.insert(&mut txn, 0, title);
        }
        true
    }

    /// A string that is equal for two documents exactly when their titles
    /// and contents (block attributes, text and marks) are equal; CRDT
    /// history and offsets are ignored. An empty body and a body holding only
    /// its line ending are equal. Comparable only within one build.
    pub fn fingerprint(&self) -> String {
        let txn = self.doc.transact();
        let title = self.title.get_string(&txn);
        let content: Vec<(BlockAttrs, Vec<Span>)> = self
            .blocks_in(&txn)
            .into_iter()
            .map(|b| (b.attrs, b.spans))
            .collect();
        format!("{:?}", (title, content))
    }

    /// Raw body plain text (`""` for a new document).
    pub fn text(&self) -> String {
        self.body.get_string(&self.doc.transact())
    }

    /// Materializes the missing trailing `'\n'` of an empty body. Every
    /// editing op does this first, through [`Self::begin_edit`].
    pub(crate) fn ensure_trailing_newline(&self, txn: &mut TransactionMut) {
        if self.body.len(txn) == 0 {
            self.body.insert(txn, 0, "\n");
        }
    }

    /// Body length in UTF-8 bytes.
    pub fn len(&self) -> usize {
        self.body.len(&self.doc.transact()) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The body as one [`Block`] per line. Adjacent spans with equal marks are
    /// merged and empty spans omitted. A missing trailing `'\n'` (possible
    /// only from a remote peer) yields a final paragraph block; an empty body
    /// yields one empty paragraph.
    pub fn snapshot(&self) -> Vec<Block> {
        self.blocks_in(&self.doc.transact())
    }

    /// [`Self::snapshot`] inside an already open transaction.
    fn blocks_in<T: ReadTxn>(&self, txn: &T) -> Vec<Block> {
        let diffs: Vec<Diff<()>> = self.body.diff(txn, |_| ());

        let mut blocks = Vec::new();
        let mut spans: Vec<Span> = Vec::new();
        let mut pos = 0usize;
        let mut line_start = 0usize;
        let mut dangling = false;

        for diff in diffs {
            let Out::Any(Any::String(chunk)) = diff.insert else {
                continue;
            };
            let attrs = diff.attributes.as_deref();
            let marks = attrs.map(Marks::from_attrs).unwrap_or_default();
            for (i, part) in chunk.split('\n').enumerate() {
                if i > 0 {
                    // A '\n' ended the current line; its attributes style the block.
                    blocks.push(Block {
                        attrs: attrs.map(BlockAttrs::from_attrs).unwrap_or_default(),
                        spans: std::mem::take(&mut spans),
                        start: line_start,
                        end: pos,
                    });
                    pos += 1;
                    line_start = pos;
                    dangling = false;
                }
                if !part.is_empty() {
                    push_span(&mut spans, part, marks);
                    pos += part.len();
                    dangling = true;
                }
            }
        }
        if dangling || blocks.is_empty() {
            blocks.push(Block {
                attrs: BlockAttrs::default(),
                spans,
                start: line_start,
                end: pos,
            });
        }
        blocks
    }

    /// Inserts `text` at byte offset `at` carrying exactly `marks`, whatever
    /// formatting surrounds the insertion point. `'\n'` is rejected (use a
    /// block split instead); `at == len()` clamps to just before the final
    /// `'\n'`.
    pub fn insert(&self, at: usize, text: &str, marks: Marks) -> Result<(), DocError> {
        if text.contains('\n') {
            return Err(DocError::Newline);
        }
        let lock = self.lock();
        let (mut txn, s) = self.begin_edit(&lock, |s| check_offset(s, at))?;
        let at = at.min(edit_limit(&s));
        if text.is_empty() {
            return Ok(());
        }
        // Explicit full attribute map: a plain insert would inherit the
        // formatting of the preceding item.
        self.body
            .insert_with_attributes(&mut txn, to_u32(at)?, text, marks.to_attrs());
        Ok(())
    }

    /// Deletes the byte `range`. The final `'\n'` is never removed. When the
    /// range removes line breaks the merged line keeps the attributes of the
    /// first line touched, unless that line's content was entirely deleted, in
    /// which case it keeps the last line's attributes.
    pub fn delete(&self, range: Range<usize>) -> Result<(), DocError> {
        let lock = self.lock();
        let (mut txn, s) = self.begin_edit(&lock, |s| check_range(s, &range))?;
        let end = range.end.min(edit_limit(&s));
        self.delete_joining(&mut txn, &s, range.start, end)
    }

    /// Removes `start..end` of `s` (the current body, already validated and
    /// clamped) and applies the join rule to the line that survives when line
    /// breaks were removed.
    pub(crate) fn delete_joining(
        &self,
        txn: &mut TransactionMut,
        s: &str,
        start: usize,
        end: usize,
    ) -> Result<(), DocError> {
        if start >= end {
            return Ok(());
        }
        let first_line_attrs = if s[start..end].contains('\n') {
            let line_start = s[..start].rfind('\n').map_or(0, |i| i + 1);
            // Only when the first line keeps some content does it win.
            (start > line_start).then(|| {
                let first_break = start + s[start..].find('\n').unwrap_or(0);
                self.block_attrs_at(txn, first_break)
            })
        } else {
            None
        };
        self.body
            .remove_range(txn, to_u32(start)?, to_u32(end - start)?);
        if let Some(attrs) = first_line_attrs {
            // The line break that survives the deletion, if the body has one.
            if let Some(rel) = s[end..].find('\n') {
                self.body.format(txn, to_u32(start + rel)?, 1, attrs);
            }
        }
        Ok(())
    }

    /// Toggles `mark` over `range`: on when any character lacks it, off when
    /// every one has it. Line breaks are skipped.
    pub fn toggle_mark(&self, range: Range<usize>, mark: Mark) -> Result<(), DocError> {
        let lock = self.lock();
        let (mut txn, s) = self.begin_edit(&lock, |s| check_range(s, &range))?;

        let mut segments = Vec::new();
        let mut pos = range.start;
        for piece in s[range.start..range.end].split('\n') {
            if !piece.is_empty() {
                segments.push((pos, pos + piece.len()));
            }
            pos += piece.len() + 1;
        }
        if segments.is_empty() {
            return Ok(());
        }

        let key = Marks::key(mark);
        let runs = self.mark_runs(&txn, key);
        let lacking = segments.iter().any(|&(a, b)| {
            runs.iter()
                .any(|&(run_start, run_end, has)| !has && run_start < b && run_end > a)
        });
        let value = if lacking { Any::Bool(true) } else { Any::Null };
        for (a, b) in segments {
            let mut attrs = Attrs::new();
            attrs.insert(key.into(), value.clone());
            self.body
                .format(&mut txn, to_u32(a)?, to_u32(b - a)?, attrs);
        }
        Ok(())
    }

    /// Marks of the character before `at`; at the start of a line, of the
    /// character after it. Offsets that are out of range or not on a char
    /// boundary, and empty lines, yield no marks.
    pub fn marks_at(&self, at: usize) -> Marks {
        let txn = self.doc.transact();
        let s = self.body.get_string(&txn);
        if at > s.len() || !s.is_char_boundary(at) {
            return Marks::default();
        }
        let target = match s[..at].chars().next_back() {
            Some(c) if c != '\n' => at - c.len_utf8(),
            _ => match s[at..].chars().next() {
                Some(c) if c != '\n' => at,
                _ => return Marks::default(),
            },
        };
        self.attrs_at(&txn, target)
            .map(|attrs| Marks::from_attrs(&attrs))
            .unwrap_or_default()
    }

    /// Starts a local edit under `lock`: validates the current body with
    /// `check`, then, if the body is empty, materializes its trailing `'\n'`
    /// (see [`Self::ensure_trailing_newline`]) in a separate transaction that
    /// undo does not track, and finally opens the local transaction and
    /// validates again against the body it sees, so offsets are always
    /// checked against the exact text the edit slices. Returns the
    /// transaction with that text. On an error nothing is edited (an
    /// already materialized `'\n'` stays).
    pub(crate) fn begin_edit<'a>(
        &'a self,
        lock: &'a UndoLock<'_>,
        check: impl Fn(&str) -> Result<(), DocError>,
    ) -> Result<(TransactionMut<'a>, String), DocError> {
        let before = self.text();
        check(&before)?;
        if before.is_empty() {
            let mut txn = self.doc.transact_mut_with(MATERIALIZE_ORIGIN);
            self.ensure_trailing_newline(&mut txn);
        }
        #[cfg(test)]
        if let Some(hook) = self.edit_gap.lock().unwrap().as_ref() {
            hook(self);
        }
        let txn = self.local_txn(lock);
        let s = self.body.get_string(&txn);
        check(&s)?;
        Ok((txn, s))
    }

    /// Attributes of the text chunk containing byte `pos`.
    fn attrs_at<T: ReadTxn>(&self, txn: &T, pos: usize) -> Option<Attrs> {
        let mut offset = 0usize;
        for diff in self.body.diff(txn, |_| ()) {
            let Out::Any(Any::String(chunk)) = &diff.insert else {
                continue;
            };
            if pos < offset + chunk.len() {
                return diff.attributes.as_deref().cloned();
            }
            offset += chunk.len();
        }
        None
    }

    /// Every line-attribute key of the `'\n'` at `pos`, absent ones as `Null`,
    /// ready to be written back with `format`.
    fn block_attrs_at<T: ReadTxn>(&self, txn: &T, pos: usize) -> Attrs {
        let found = self.attrs_at(txn, pos);
        BLOCK_KEYS
            .iter()
            .map(|&key| {
                let value = found
                    .as_ref()
                    .and_then(|attrs| attrs.get(key).cloned())
                    .unwrap_or(Any::Null);
                (key.into(), value)
            })
            .collect()
    }

    /// `(start, end, has)` for each uniformly formatted run of the body: does
    /// the run carry inline `key`?
    fn mark_runs<T: ReadTxn>(&self, txn: &T, key: &str) -> Vec<(usize, usize, bool)> {
        let mut runs = Vec::new();
        let mut offset = 0usize;
        for diff in self.body.diff(txn, |_| ()) {
            let Out::Any(Any::String(chunk)) = &diff.insert else {
                continue;
            };
            let has = diff
                .attributes
                .as_deref()
                .is_some_and(|attrs| matches!(attrs.get(key), Some(Any::Bool(true))));
            runs.push((offset, offset + chunk.len(), has));
            offset += chunk.len();
        }
        runs
    }

    pub fn title(&self) -> String {
        self.title.get_string(&self.doc.transact())
    }

    /// Replaces the title, writing only the minimal character diff.
    pub fn set_title(&self, title: &str) {
        let lock = self.lock();
        if self.title() == title {
            return;
        }
        let mut txn = self.local_txn(&lock);
        self.write_title(&mut txn, title);
    }

    /// Makes the title `title` inside `txn`, writing only the minimal
    /// character diff (nothing when it is already equal).
    pub(crate) fn write_title(&self, txn: &mut TransactionMut, title: &str) {
        let old = self.title.get_string(txn);
        if old == title {
            return;
        }
        let diff = TextDiff::from_chars(old.as_str(), title);
        let mut pos = 0u32;
        // Coalesce runs of the same tag so each run is one yrs operation.
        let mut run = String::new();
        let mut run_tag = ChangeTag::Equal;
        let mut flush = |txn: &mut TransactionMut, tag: ChangeTag, run: &mut String| {
            let bytes = run.len() as u32;
            match tag {
                ChangeTag::Equal => pos += bytes,
                ChangeTag::Delete => self.title.remove_range(txn, pos, bytes),
                ChangeTag::Insert => {
                    self.title.insert(txn, pos, run);
                    pos += bytes;
                }
            }
            run.clear();
        };
        for change in diff.iter_all_changes() {
            if change.tag() != run_tag {
                flush(txn, run_tag, &mut run);
                run_tag = change.tag();
            }
            run.push_str(change.value());
        }
        flush(txn, run_tag, &mut run);
    }
}

/// `at` must lie within `s` and on a char boundary.
fn check_offset(s: &str, at: usize) -> Result<(), DocError> {
    if at > s.len() {
        Err(DocError::Range)
    } else if !s.is_char_boundary(at) {
        Err(DocError::Boundary)
    } else {
        Ok(())
    }
}

fn check_range(s: &str, range: &Range<usize>) -> Result<(), DocError> {
    if range.start > range.end {
        return Err(DocError::Range);
    }
    check_offset(s, range.start)?;
    check_offset(s, range.end)
}

/// Largest offset local edits may reach: just before the final `'\n'`.
fn edit_limit(s: &str) -> usize {
    if s.ends_with('\n') {
        s.len() - 1
    } else {
        s.len()
    }
}

fn to_u32(n: usize) -> Result<u32, DocError> {
    u32::try_from(n).map_err(|_| DocError::Range)
}

fn push_span(spans: &mut Vec<Span>, text: &str, marks: Marks) {
    match spans.last_mut() {
        Some(last) if last.marks == marks => last.text.push_str(text),
        _ => spans.push(Span {
            text: text.to_owned(),
            marks,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BlockKind;
    use yrs::types::Attrs;
    use yrs::ReadTxn;

    fn bold() -> Marks {
        Marks {
            bold: true,
            ..Default::default()
        }
    }

    #[test]
    fn snapshot_splits_lines_marks_and_attrs() {
        let d = VeilDoc::new();
        {
            let lock = d.lock();
            let mut txn = d.local_txn(&lock);
            d.body.insert(&mut txn, 0, "Hi");
            d.body.format(&mut txn, 0, 1, bold().to_attrs());
            d.body.insert_with_attributes(
                &mut txn,
                2,
                "\n",
                BlockAttrs {
                    kind: BlockKind::Heading(2),
                    ..Default::default()
                }
                .to_attrs(),
            );
            // Explicit attrs: a plain insert would inherit the heading just written.
            d.body
                .insert_with_attributes(&mut txn, 3, "é\u{2028}x", Marks::default().to_attrs());
            d.body.insert_with_attributes(
                &mut txn,
                3 + "é\u{2028}x".len() as u32,
                "\n",
                BlockAttrs::default().to_attrs(),
            );
        }
        let blocks = d.snapshot();
        assert_eq!(d.text(), "Hi\né\u{2028}x\n");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].attrs.kind, BlockKind::Heading(2));
        assert_eq!((blocks[0].start, blocks[0].end), (0, 2));
        assert_eq!(
            blocks[0].spans,
            vec![
                Span {
                    text: "H".into(),
                    marks: bold()
                },
                Span {
                    text: "i".into(),
                    marks: Marks::default()
                },
            ]
        );
        assert_eq!(blocks[1].attrs, BlockAttrs::default());
        assert_eq!(
            (blocks[1].start, blocks[1].end),
            (3, 3 + "é\u{2028}x".len())
        );
        assert_eq!(
            blocks[1].spans,
            vec![Span {
                text: "é\u{2028}x".into(),
                marks: Marks::default()
            }]
        );
    }

    #[test]
    fn ensure_trailing_newline_materializes_once() {
        let d = VeilDoc::new();
        assert_eq!(d.text(), "");
        {
            let lock = d.lock();
            let mut txn = d.local_txn(&lock);
            d.ensure_trailing_newline(&mut txn);
            d.ensure_trailing_newline(&mut txn);
        }
        assert_eq!(d.text(), "\n");
        assert_eq!(d.snapshot().len(), 1);
    }

    #[test]
    fn missing_trailing_newline_is_a_paragraph() {
        let d = VeilDoc::new();
        {
            let lock = d.lock();
            let mut txn = d.local_txn(&lock);
            let len = d.body.len(&txn);
            d.body.remove_range(&mut txn, 0, len);
            d.body.insert(&mut txn, 0, "ab");
        }
        let blocks = d.snapshot();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].spans[0].text, "ab");
        assert_eq!((blocks[0].start, blocks[0].end), (0, 2));
    }

    #[test]
    fn set_title_is_a_minimal_diff() {
        let d = VeilDoc::new();
        d.set_title("hello world");
        d.set_title("hello brave world");
        assert_eq!(d.title(), "hello brave world");
        d.set_title("");
        assert_eq!(d.title(), "");
    }

    #[test]
    fn from_attrs_clamps_and_ignores_unknown() {
        let mut a = Attrs::new();
        a.insert("header".into(), Any::from(9i64));
        a.insert("indent".into(), Any::from(99i64));
        a.insert("mystery".into(), Any::from(true));
        let b = BlockAttrs::from_attrs(&a);
        assert_eq!(b.kind, BlockKind::Heading(3));
        assert_eq!(b.indent, 8);
    }

    /// Builds a document from `(text, attrs)` lines, bypassing the public ops.
    fn doc_with_lines(lines: &[(&str, BlockAttrs)]) -> VeilDoc {
        let d = VeilDoc::new();
        {
            let lock = d.lock();
            let mut txn = d.local_txn(&lock);
            let mut pos = 0u32;
            for (text, attrs) in lines {
                d.body
                    .insert_with_attributes(&mut txn, pos, text, Marks::default().to_attrs());
                pos += text.len() as u32;
                d.body
                    .insert_with_attributes(&mut txn, pos, "\n", attrs.to_attrs());
                pos += 1;
            }
        }
        d
    }

    fn heading(level: u8) -> BlockAttrs {
        BlockAttrs {
            kind: BlockKind::Heading(level),
            indent: 0,
            quote: true,
        }
    }

    fn bullet() -> BlockAttrs {
        BlockAttrs {
            kind: BlockKind::Bullet,
            indent: 2,
            quote: false,
        }
    }

    fn kinds(d: &VeilDoc) -> Vec<(String, BlockAttrs)> {
        d.snapshot()
            .into_iter()
            .map(|b| {
                let text: String = b.spans.iter().map(|s| s.text.as_str()).collect();
                (text, b.attrs)
            })
            .collect()
    }

    #[test]
    fn delete_join_keeps_first_line_attrs() {
        let d = doc_with_lines(&[("ab", heading(2)), ("cd", bullet())]);
        d.delete(1..4).unwrap();
        assert_eq!(kinds(&d), vec![("ad".to_owned(), heading(2))]);
        assert_eq!(d.text(), "ad\n");
    }

    #[test]
    fn delete_join_takes_last_line_attrs_when_first_line_is_emptied() {
        let d = doc_with_lines(&[("ab", heading(2)), ("cd", bullet())]);
        d.delete(0..4).unwrap();
        assert_eq!(kinds(&d), vec![("d".to_owned(), bullet())]);

        // Deleting exactly the first line and its break.
        let d = doc_with_lines(&[("ab", heading(2)), ("cd", bullet())]);
        d.delete(0..3).unwrap();
        assert_eq!(kinds(&d), vec![("cd".to_owned(), bullet())]);

        // An empty first line counts as emptied.
        let d = doc_with_lines(&[("", heading(1)), ("cd", bullet())]);
        d.delete(0..1).unwrap();
        assert_eq!(kinds(&d), vec![("cd".to_owned(), bullet())]);
    }

    #[test]
    fn delete_join_across_three_lines_and_into_the_final_line() {
        let d = doc_with_lines(&[
            ("ab", heading(1)),
            ("cd", bullet()),
            ("ef", BlockAttrs::default()),
        ]);
        d.delete(1..d.len()).unwrap();
        assert_eq!(kinds(&d), vec![("a".to_owned(), heading(1))]);

        let d = doc_with_lines(&[
            ("ab", heading(1)),
            ("cd", bullet()),
            ("ef", BlockAttrs::default()),
        ]);
        d.delete(1..7).unwrap();
        assert_eq!(kinds(&d), vec![("af".to_owned(), heading(1))]);
    }

    #[test]
    fn delete_within_a_line_leaves_line_attrs_alone() {
        let d = doc_with_lines(&[("abc", heading(3)), ("d", bullet())]);
        d.delete(1..2).unwrap();
        assert_eq!(
            kinds(&d),
            vec![("ac".to_owned(), heading(3)), ("d".to_owned(), bullet())]
        );
    }

    #[test]
    fn insert_beside_block_lines_carries_no_block_attrs() {
        let d = doc_with_lines(&[("ab", heading(2)), ("cd", bullet())]);
        d.insert(2, "X", Marks::default()).unwrap(); // end of the heading line
        d.insert(4, "Y", bold()).unwrap(); // start of the bullet line
        assert_eq!(d.text(), "abX\nYcd\n");
        assert_eq!(
            kinds(&d),
            vec![("abX".to_owned(), heading(2)), ("Ycd".to_owned(), bullet())]
        );
        let blocks = d.snapshot();
        assert_eq!(blocks[1].spans[0].marks, bold());
        assert_eq!(blocks[0].spans.len(), 1);
    }

    #[test]
    fn toggle_across_lines_skips_breaks_and_keeps_line_attrs() {
        let d = doc_with_lines(&[("ab", heading(2)), ("cd", bullet())]);
        d.toggle_mark(1..4, Mark::Italic).unwrap();
        let blocks = d.snapshot();
        assert_eq!(blocks[0].attrs, heading(2));
        assert_eq!(blocks[1].attrs, bullet());
        assert!(!blocks[0].spans[0].marks.italic);
        assert!(blocks[0].spans[1].marks.italic);
        assert!(blocks[1].spans[0].marks.italic);
        assert_eq!(blocks[1].spans[0].text, "c");
        assert!(!blocks[1].spans[1].marks.italic);
        // Everything in range is italic now, so toggling again clears it.
        d.toggle_mark(1..4, Mark::Italic).unwrap();
        assert!(d.snapshot().iter().all(|b| b.spans.len() == 1));
    }

    /// The coalesced delta of `load_blocks` gives exactly what inserting
    /// every piece with its own full attribute map gives.
    #[test]
    fn load_blocks_matches_piecewise_inserts() {
        let span = |text: &str, marks: Marks| Span {
            text: text.into(),
            marks,
        };
        let block = |attrs: BlockAttrs, spans: Vec<Span>| Block {
            attrs,
            spans,
            start: 0,
            end: 0,
        };
        let code = BlockAttrs {
            kind: BlockKind::CodeBlock {
                language: "rs".into(),
            },
            ..Default::default()
        };
        let blocks = vec![
            block(
                heading(2),
                vec![span("H", bold()), span("i", Marks::default())],
            ),
            block(
                BlockAttrs::default(),
                vec![span("plain é", Marks::default())],
            ),
            block(BlockAttrs::default(), vec![]),
            block(
                bullet(),
                vec![span("b", bold()), span("c", Marks::default())],
            ),
            block(bullet(), vec![span("d", Marks::default())]),
            block(code.clone(), vec![span("x", Marks::default())]),
            block(code, vec![]),
            block(
                BlockAttrs::default(),
                vec![span("e\u{2028}f", Marks::default()), span("g", bold())],
            ),
        ];
        let loaded = VeilDoc::new();
        assert!(loaded.load_blocks("T", &blocks));
        let piecewise = VeilDoc::new();
        {
            let lock = piecewise.lock();
            let mut txn = piecewise.local_txn(&lock);
            let mut pos = 0u32;
            for b in &blocks {
                for s in &b.spans {
                    piecewise.body.insert_with_attributes(
                        &mut txn,
                        pos,
                        &s.text,
                        s.marks.to_attrs(),
                    );
                    pos += s.text.len() as u32;
                }
                piecewise
                    .body
                    .insert_with_attributes(&mut txn, pos, "\n", b.attrs.to_attrs());
                pos += 1;
            }
            piecewise.title.insert(&mut txn, 0, "T");
        }
        assert_eq!(loaded.text(), piecewise.text());
        assert_eq!(loaded.snapshot(), piecewise.snapshot());
        assert_eq!(loaded.fingerprint(), piecewise.fingerprint());
        // Edits after loading inherit nothing.
        loaded.insert(0, "z", Marks::default()).unwrap();
        assert_eq!(loaded.snapshot()[0].spans[0], span("z", Marks::default()));
    }

    /// Full-state update exchange from `from` to `to`.
    fn sync(from: &VeilDoc, to: &VeilDoc) {
        use yrs::updates::decoder::Decode;
        use yrs::Update;
        let sv = to.doc.transact().state_vector();
        let update = from.doc.transact().encode_state_as_update_v1(&sv);
        let update = Update::decode_v1(&update).unwrap();
        to.doc.transact_mut().apply_update(update).unwrap();
    }

    #[test]
    fn title_edit_in_multibyte_text_merges_with_concurrent_edit() {
        // A delete-all/insert-all implementation would drop or duplicate B's "Z".
        let a = VeilDoc::new();
        a.set_title("é日x");
        let b = VeilDoc::new();
        sync(&a, &b);
        assert_eq!(b.title(), "é日x");

        a.set_title("é日yx");
        b.set_title("é日xZ");
        sync(&a, &b);
        sync(&b, &a);
        assert_eq!(a.title(), "é日yxZ");
        assert_eq!(b.title(), "é日yxZ");
    }

    #[test]
    fn title_multibyte_delete_removes_only_that_run() {
        let a = VeilDoc::new();
        a.set_title("日本語");
        let b = VeilDoc::new();
        sync(&a, &b);

        a.set_title("日語");
        assert_eq!(a.title(), "日語");
        // B concurrently appends; a full rewrite on A would lose this.
        b.set_title("日本語!");
        sync(&a, &b);
        sync(&b, &a);
        assert_eq!(a.title(), "日語!");
        assert_eq!(b.title(), "日語!");
    }

    #[test]
    fn title_edit_writes_only_the_changed_run() {
        let a = VeilDoc::new();
        a.set_title("é日x");
        let before = a.doc.transact().state_vector();
        a.set_title("é日yx");
        // Only one char ("y", one block of length 1) was inserted: the
        // clock advanced by exactly 1 and nothing was deleted.
        let after = a.doc.transact().state_vector();
        let client = a.doc.client_id();
        assert_eq!(after.get(&client) - before.get(&client), 1);
        assert!(a.doc.transact().snapshot().delete_set.is_empty());
    }

    /// Installs a gap hook that, once, replaces the body with `text` + the
    /// final `'\n'` through a remote-origin transaction.
    fn replace_body_in_gap(d: &VeilDoc, text: &'static str) {
        *d.edit_gap.lock().unwrap() = Some(Box::new(move |d: &VeilDoc| {
            let mut txn = d.doc.transact_mut_with(REMOTE_ORIGIN);
            let current = d.body.get_string(&txn);
            if current != format!("{text}\n") {
                d.body.remove_range(&mut txn, 0, current.len() as u32 - 1);
                d.body.insert(&mut txn, 0, text);
            }
        }));
    }

    /// A remote change that commits between an op's first validation and
    /// its transaction (the gap `begin_edit` re-validates) yields an error,
    /// never an out-of-bounds or mid-char slice, and edits nothing.
    #[test]
    fn edit_revalidates_after_a_change_in_the_gap() {
        // Offsets valid before the gap fall past the end after it.
        let d = VeilDoc::new();
        d.insert(0, "abcdef", Marks::default()).unwrap();
        replace_body_in_gap(&d, "f");
        assert_eq!(d.toggle_mark(2..6, Mark::Bold), Err(DocError::Range));
        assert_eq!(d.delete(1..5), Err(DocError::Range));
        assert_eq!(d.insert(4, "x", Marks::default()), Err(DocError::Range));
        assert_eq!(d.text(), "f\n");

        // Offsets on a char boundary before the gap land mid-char after it.
        let d = VeilDoc::new();
        d.insert(0, "xyz", Marks::default()).unwrap();
        replace_body_in_gap(&d, "é");
        assert_eq!(d.split_block(1), Err(DocError::Boundary));
        assert_eq!(d.join_backward(1), Err(DocError::Boundary));
        assert_eq!(
            d.set_block_kind(1..1, BlockKind::Bullet),
            Err(DocError::Boundary)
        );
        assert_eq!(d.insert_rule(1), Err(DocError::Boundary));
        assert_eq!(d.toggle_task(1), Err(DocError::Boundary));
        assert_eq!(d.text(), "é\n");
        assert_eq!(d.snapshot()[0].attrs, BlockAttrs::default());
    }
}
