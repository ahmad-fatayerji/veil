//! The collaborative document: a yrs `Doc` with a body text and a title text.

use similar::{ChangeTag, TextDiff};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

mod blocks;

use yrs::types::text::Diff;
use yrs::types::Attrs;
use yrs::undo::{Options as UndoOptions, UndoManager};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Doc, GetString, OffsetKind, Options, Origin, Out, ReadTxn, StateVector, Text, TextRef,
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
/// Local edits closer together than this form one undo step.
const CAPTURE_TIMEOUT_MILLIS: u64 = 500;

pub struct VeilDoc {
    doc: Doc,
    body: TextRef,
    title: TextRef,
    undo: Mutex<UndoManager<()>>,
}

/// Keeps an [`VeilDoc::observe_updates`] callback registered; dropping it
/// unsubscribes.
#[must_use = "dropping the subscription unsubscribes immediately"]
pub struct UpdateSubscription {
    doc: Doc,
    key: Origin,
}

impl Drop for UpdateSubscription {
    fn drop(&mut self) {
        // Fails only while a transaction is open; nothing useful to do then.
        let _ = self.doc.unobserve_update_v1(self.key.clone());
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
            undo: Mutex::new(undo),
        }
    }

    fn undo_manager(&self) -> MutexGuard<'_, UndoManager<()>> {
        self.undo
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reverts the latest local undo step (edits by peers are never undone).
    /// Returns whether anything changed.
    pub fn undo(&self) -> bool {
        self.undo_manager().undo_blocking()
    }

    /// Re-applies the latest undone step. Returns whether anything changed.
    pub fn redo(&self) -> bool {
        self.undo_manager().redo_blocking()
    }

    /// Ends the current undo step: the next local edit starts a new one even
    /// within the capture timeout (e.g. at word boundaries).
    pub fn stop_capturing(&self) {
        self.undo_manager().reset();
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
        self.doc
            .transact_mut_with(REMOTE_ORIGIN)
            .apply_update(update)
            .map_err(|_| DocError::Update)
    }

    /// Calls `f` with the v1 update of every committed transaction, local or
    /// remote, until the returned subscription is dropped.
    pub fn observe_updates(&self, f: impl Fn(&[u8]) + Send + Sync + 'static) -> UpdateSubscription {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let key = Origin::from(format!(
            "veil-updates-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        self.doc
            .observe_update_v1(key.clone(), move |_, event| f(&event.update))
            .expect("no transaction is open while subscribing");
        UpdateSubscription {
            doc: self.doc.clone(),
            key,
        }
    }

    /// The underlying yrs document (for awareness and sync framing).
    pub fn yrs_doc(&self) -> &Doc {
        &self.doc
    }

    /// Opens a write transaction tagged with the local origin. Every write
    /// goes through here.
    pub(crate) fn local_txn(&self) -> TransactionMut<'_> {
        self.doc.transact_mut_with(LOCAL_ORIGIN)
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
        let (mut txn, s) = self.begin_edit(|s| check_offset(s, at))?;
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
        let (mut txn, s) = self.begin_edit(|s| check_range(s, &range))?;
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
        let (mut txn, s) = self.begin_edit(|s| check_range(s, &range))?;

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

    /// Starts a local edit: validates the current body with `check`, then,
    /// if the body is empty, materializes its trailing `'\n'` (see
    /// [`Self::ensure_trailing_newline`]) in a separate transaction that undo
    /// does not track, and finally opens the local transaction. Returns it
    /// with the body text as it stands then. Nothing is written when `check`
    /// fails.
    pub(crate) fn begin_edit(
        &self,
        check: impl FnOnce(&str) -> Result<(), DocError>,
    ) -> Result<(TransactionMut<'_>, String), DocError> {
        let before = self.text();
        check(&before)?;
        if before.is_empty() {
            let mut txn = self.doc.transact_mut_with(MATERIALIZE_ORIGIN);
            self.ensure_trailing_newline(&mut txn);
        }
        let txn = self.local_txn();
        let s = self.body.get_string(&txn);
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
        let old = self.title();
        if old == title {
            return;
        }
        let diff = TextDiff::from_chars(old.as_str(), title);
        let mut txn = self.local_txn();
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
                flush(&mut txn, run_tag, &mut run);
                run_tag = change.tag();
            }
            run.push_str(change.value());
        }
        flush(&mut txn, run_tag, &mut run);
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
            let mut txn = d.local_txn();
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
            let mut txn = d.local_txn();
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
            let mut txn = d.local_txn();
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
            let mut txn = d.local_txn();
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
}
