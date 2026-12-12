//! The collaborative document's Loro storage and editing operations.

use loro::{
    cursor::{Cursor, PosType, Side},
    CommitOptions, ExpandType, ExportMode, LoroDoc, LoroText, LoroValue as Any, StyleConfig,
    StyleConfigMap, TextDelta, UndoManager, VersionVector,
};
use similar::{ChangeTag, TextDiff};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

mod apply;
mod blocks;
mod line_index;
mod source_cache;

use line_index::LineIndex;
use loro::{event::Diff, ContainerTrait};
use source_cache::SourceCache;

use crate::model::{
    Attrs, Block, BlockAttrs, DocError, Mark, Marks, Span, BLOCK_KEYS, DOCUMENT_TEXT, TITLE_TEXT,
};

const LOCAL_ORIGIN: &str = "veil-local";
const LOAD_ORIGIN: &str = "veil-load";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChangedLines {
    pub start: usize,
    pub old_count: usize,
    pub new_count: usize,
}

type ChangeCallback = Arc<dyn Fn(&[ChangedLines]) + Send + Sync>;
type ChangeObservers = Arc<Mutex<BTreeMap<u64, ChangeCallback>>>;

pub struct VeilDoc {
    doc: LoroDoc,
    body: LoroText,
    title: LoroText,
    undo: Mutex<UndoManager>,
    start_undo_step: AtomicBool,
    index: Arc<Mutex<LineIndex>>,
    observers: ChangeObservers,
    _index_subscription: loro::Subscription,
    source_cache: Mutex<Option<SourceCache>>,
}

/// Dropping this handle unregisters the observer.
#[must_use = "dropping the subscription unsubscribes immediately"]
pub struct UpdateSubscription {
    _subscription: Option<loro::Subscription>,
    observer: Option<(ChangeObservers, u64)>,
}

impl Drop for UpdateSubscription {
    fn drop(&mut self) {
        if let Some((observers, key)) = &self.observer {
            observers
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(key);
        }
    }
}

struct Edit<'a> {
    owner: &'a VeilDoc,
    lock: MutexGuard<'a, UndoManager>,
}

impl Drop for Edit<'_> {
    fn drop(&mut self) {
        let separate = self.owner.doc.get_pending_txn_len() != 0
            && self.owner.start_undo_step.swap(false, Ordering::Relaxed);
        if separate {
            let _ = self.lock.group_start();
        }
        self.owner
            .doc
            .commit_with(CommitOptions::new().origin(LOCAL_ORIGIN));
        if separate {
            self.lock.group_end();
        }
    }
}

impl Default for VeilDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl VeilDoc {
    pub fn new() -> Self {
        Self::from_doc(LoroDoc::new())
    }

    #[doc(hidden)]
    pub fn with_peer_id(peer: u64) -> Self {
        let doc = LoroDoc::new();
        doc.set_peer_id(peer).expect("valid Loro peer ID");
        Self::from_doc(doc)
    }

    fn from_doc(doc: LoroDoc) -> Self {
        let mut styles = StyleConfigMap::new();
        for key in ["bold", "italic", "strike"] {
            styles.insert(key.into(), StyleConfig::new().expand(ExpandType::After));
        }
        for key in BLOCK_KEYS.into_iter().chain(["code"]) {
            styles.insert(key.into(), StyleConfig::new().expand(ExpandType::None));
        }
        doc.config_text_style(styles);
        let mut undo = UndoManager::new(&doc);
        undo.set_merge_interval(500);
        undo.add_exclude_origin_prefix(LOAD_ORIGIN);
        let body = doc.get_text(DOCUMENT_TEXT);
        let index = Arc::new(Mutex::new(LineIndex::default()));
        let observers = ChangeObservers::default();
        let event_index = Arc::clone(&index);
        let event_observers = Arc::clone(&observers);
        let subscription = doc.subscribe(
            &body.id(),
            Arc::new(move |event| {
                let mut changes = Vec::new();
                for item in event.events {
                    if let Diff::Text(delta) = item.diff {
                        changes.extend(
                            event_index
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .apply(&delta),
                        );
                    }
                }
                if !changes.is_empty() {
                    let callbacks: Vec<_> = event_observers
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .values()
                        .cloned()
                        .collect();
                    for callback in callbacks {
                        callback(&changes);
                    }
                }
            }),
        );
        Self {
            body,
            index,
            observers,
            _index_subscription: subscription,
            source_cache: Mutex::new(None),
            title: doc.get_text(TITLE_TEXT),
            doc,
            undo: Mutex::new(undo),
            start_undo_step: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, UndoManager> {
        self.undo
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn undo(&self) -> bool {
        self.lock().undo().unwrap_or(false)
    }

    pub fn redo(&self) -> bool {
        self.lock().redo().unwrap_or(false)
    }

    pub fn stop_capturing(&self) {
        let mut undo = self.lock();
        let _ = undo.record_new_checkpoint();
        self.start_undo_step.store(true, Ordering::Relaxed);
    }

    pub fn peer_id(&self) -> u64 {
        self.doc.peer_id()
    }

    pub fn version(&self) -> Vec<u8> {
        let _lock = self.lock();
        self.doc.oplog_vv().encode()
    }

    pub fn export_since(&self, remote_version: &[u8]) -> Result<Vec<u8>, DocError> {
        let version = VersionVector::decode(remote_version).map_err(|_| DocError::Update)?;
        let _lock = self.lock();
        self.doc
            .export(ExportMode::updates(&version))
            .map_err(|_| DocError::Update)
    }

    pub fn export_snapshot(&self) -> Vec<u8> {
        let _lock = self.lock();
        self.doc
            .export(ExportMode::Snapshot)
            .expect("export local Loro snapshot")
    }

    pub fn import(&self, bytes: &[u8]) -> Result<(), DocError> {
        let _lock = self.lock();
        self.doc
            .import(bytes)
            .map(|_| ())
            .map_err(|_| DocError::Update)
    }

    /// The callback runs under the edit lock. Forward the bytes to a channel.
    pub fn observe_local_updates(
        &self,
        f: impl Fn(&[u8]) + Send + Sync + 'static,
    ) -> UpdateSubscription {
        let _lock = self.lock();
        UpdateSubscription {
            observer: None,
            _subscription: Some(self.doc.subscribe_local_update(Box::new(move |bytes| {
                f(bytes);
                true
            }))),
        }
    }

    pub fn cursor_at(&self, at: usize, sticks_after: bool) -> Vec<u8> {
        let _lock = self.lock();
        if !self.index().is_char_boundary(at) {
            return Vec::new();
        }
        let Some(pos) = self.body.convert_pos(at, PosType::Bytes, PosType::Unicode) else {
            return Vec::new();
        };
        let cursor = if sticks_after {
            self.body.get_cursor(pos, Side::Left)
        } else if pos > 0 {
            self.body.get_cursor(pos - 1, Side::Right)
        } else {
            self.body.get_cursor(0, Side::Left).map(|mut cursor| {
                cursor.id = None;
                cursor
            })
        };
        cursor.map_or_else(Vec::new, |cursor| cursor.encode())
    }

    pub fn resolve_cursor(&self, cursor: &[u8]) -> Option<usize> {
        let _lock = self.lock();
        let cursor = Cursor::decode(cursor).ok()?;
        if cursor.container != self.body.id() {
            return None;
        }
        let resolved = self.doc.get_cursor_pos(&cursor).ok()?;
        let anchor = resolved.update.as_ref().unwrap_or(&cursor);
        let adjustment = usize::from(anchor.id.is_some() && resolved.current.side == Side::Right);
        let pos = resolved.current.pos.checked_add(adjustment)?;
        self.body.convert_pos(pos, PosType::Unicode, PosType::Bytes)
    }

    fn index(&self) -> MutexGuard<'_, LineIndex> {
        self.index.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn line_count(&self) -> usize {
        let _lock = self.lock();
        self.index().line_count()
    }

    pub fn line_of(&self, at: usize) -> usize {
        let _lock = self.lock();
        self.index().line_of(at)
    }

    pub fn blocks(&self, lines: Range<usize>) -> Vec<Block> {
        let _lock = self.lock();
        let index = self.index();
        self.read_blocks(&index, lines)
    }

    /// The callback runs under the edit lock. Forward the changes to a channel.
    pub fn observe_changes(
        &self,
        f: impl Fn(&[ChangedLines]) + Send + Sync + 'static,
    ) -> UpdateSubscription {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.observers
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id, Arc::new(f));
        UpdateSubscription {
            _subscription: None,
            observer: Some((Arc::clone(&self.observers), id)),
        }
    }

    fn read_blocks(&self, index: &LineIndex, lines: Range<usize>) -> Vec<Block> {
        let end = lines.end.min(index.line_count());
        if lines.start >= end {
            return Vec::new();
        }
        let start = index.line_range(lines.start).start;
        let last = index.line_range(end - 1).end;
        let mut blocks = index.blocks(lines.start..end);
        let mut line = 0;
        for delta in self
            .body
            .slice_delta(start, last, PosType::Bytes)
            .unwrap_or_default()
        {
            if let TextDelta::Insert { insert, attributes } = delta {
                let marks = attributes
                    .as_ref()
                    .map(Marks::from_attrs)
                    .unwrap_or_default();
                for (offset, part) in insert.split('\n').enumerate() {
                    line += usize::from(offset != 0);
                    if !part.is_empty() {
                        push_span(&mut blocks[line].spans, part, marks);
                    }
                }
            }
        }
        blocks
    }

    pub(crate) fn load_blocks(
        &self,
        title: &str,
        blocks: &[Block],
        source: Option<(&str, Option<&str>)>,
    ) -> bool {
        let _lock = self.lock();
        if self.body.len_utf8() != 0 || self.title.len_utf8() != 0 {
            return false;
        }
        let mut chunks: Vec<(String, Attrs)> = Vec::new();
        let mut push = |text: &str, mut attrs: Attrs| {
            attrs.retain(|_, value| *value != Any::Null);
            match chunks.last_mut() {
                Some((last, last_attrs)) if *last_attrs == attrs => last.push_str(text),
                _ => chunks.push((text.to_owned(), attrs)),
            }
        };
        for block in blocks {
            for span in block.spans.iter().filter(|span| !span.text.is_empty()) {
                push(&span.text, span.marks.to_attrs());
            }
            push("\n", block.attrs.to_attrs());
        }
        let delta: Vec<_> = chunks
            .into_iter()
            .map(|(insert, attributes)| TextDelta::Insert {
                insert,
                attributes: Some(attributes),
            })
            .collect();
        if self.body.apply_delta(&delta).is_err() || self.title.insert_utf8(0, title).is_err() {
            return false;
        }
        self.doc
            .commit_with(CommitOptions::new().origin(LOAD_ORIGIN));
        if let Some((source, source_title)) = source {
            self.remember_source(source, source_title, blocks.len());
        }
        true
    }

    /// A string that is equal for two documents exactly when their titles
    /// and contents (block attributes, text and marks) are equal; CRDT
    /// history and offsets are ignored. An empty body and a body holding only
    /// its line ending are equal. Comparable only within one build.
    pub fn fingerprint(&self) -> String {
        let _lock = self.lock();
        let title = self.title.to_string();
        let content: Vec<(BlockAttrs, Vec<Span>)> = self
            .blocks_in()
            .into_iter()
            .map(|b| (b.attrs, b.spans))
            .collect();
        format!("{:?}", (title, content))
    }

    /// Raw body plain text (`""` for a new document).
    pub fn text(&self) -> String {
        let _lock = self.lock();
        self.index().text()
    }

    /// Validate a byte offset before drawing a remote cursor.
    pub fn is_char_boundary(&self, at: usize) -> bool {
        self.index().is_char_boundary(at)
    }

    /// Body length in UTF-8 bytes.
    pub fn len(&self) -> usize {
        let _lock = self.lock();
        self.index().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The body as one [`Block`] per line. Adjacent spans with equal marks are
    /// merged and empty spans omitted. A missing trailing `'\n'` (possible
    /// only from a remote peer) yields a final paragraph block; an empty body
    /// yields one empty paragraph.
    pub fn snapshot(&self) -> Vec<Block> {
        let _lock = self.lock();
        self.blocks_in()
    }

    /// [`Self::snapshot`] while holding the document lock.
    fn blocks_in(&self) -> Vec<Block> {
        let diffs = self.body.to_delta();

        let mut blocks = Vec::new();
        let mut spans: Vec<Span> = Vec::new();
        let mut pos = 0usize;
        let mut line_start = 0usize;
        let mut dangling = false;

        for diff in diffs {
            let TextDelta::Insert {
                insert: chunk,
                attributes,
            } = diff
            else {
                continue;
            };
            let attrs = attributes.as_ref();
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
        let _edit = self.begin_edit(|index| check_offset(index, at))?;
        let at = at.min(self.index().edit_limit());
        if text.is_empty() {
            return Ok(());
        }
        // Explicit full attribute map: a plain insert would inherit the
        // formatting of the preceding item.
        self.insert_formatted(at, text, &marks.to_attrs())?;
        Ok(())
    }

    /// Deletes the byte `range`. The final `'\n'` is never removed. When the
    /// range removes line breaks the merged line keeps the attributes of the
    /// first line touched, unless that line's content was entirely deleted, in
    /// which case it keeps the last line's attributes.
    pub fn delete(&self, range: Range<usize>) -> Result<(), DocError> {
        let _edit = self.begin_edit(|index| check_range(index, &range))?;
        let end = range.end.min(self.index().edit_limit());
        self.delete_joining(range.start, end)
    }

    /// Removes `start..end` (already validated and
    /// clamped) and applies the join rule to the line that survives when line
    /// breaks were removed.
    fn delete_joining(&self, start: usize, end: usize) -> Result<(), DocError> {
        if start >= end {
            return Ok(());
        }
        let protected = self.marked_foreign_ranges(start..end)?;
        if !protected.is_empty() {
            let mut limit = end;
            for range in protected.into_iter().rev() {
                if range.end < limit {
                    self.body
                        .delete_utf8(range.end, limit - range.end)
                        .map_err(|_| DocError::Range)?;
                }
                limit = range.start;
            }
            if start < limit {
                self.body
                    .delete_utf8(start, limit - start)
                    .map_err(|_| DocError::Range)?;
            }
            return Ok(());
        }
        let index = self.index();
        let first = index.line_of(start);
        let last = index.line_of(end);
        let first_range = index.line_range(first);
        let last_end = index.line_range(last).end;
        let attrs = (first != last && first_range.start < start && last_end < index.len())
            .then(|| self.block_attrs_at(first_range.end));
        drop(index);
        self.body
            .delete_utf8(start, end - start)
            .map_err(|_| DocError::Range)?;
        if let Some(attrs) = attrs {
            let at = last_end - (end - start);
            self.write_attrs(at..at + 1, &attrs)?;
        }
        Ok(())
    }

    fn marked_foreign_ranges(&self, range: Range<usize>) -> Result<Vec<Range<usize>>, DocError> {
        let mut at = range.start;
        let delta = self
            .body
            .slice_delta(range.start, range.end, PosType::Bytes)
            .map_err(|_| DocError::Boundary)?;
        Ok(delta
            .into_iter()
            .filter_map(|change| {
                let TextDelta::Insert { insert, attributes } = change else {
                    return None;
                };
                let start = at;
                at += insert.len();
                attributes
                    .as_ref()
                    .is_some_and(has_unknown_marks)
                    .then_some(start..at)
            })
            .collect())
    }

    /// Toggles `mark` over `range`: on when any character lacks it, off when
    /// every one has it. Line breaks are skipped.
    pub fn toggle_mark(&self, range: Range<usize>, mark: Mark) -> Result<(), DocError> {
        let _edit = self.begin_edit(|index| check_range(index, &range))?;
        let index = self.index();
        let mut segments = Vec::new();
        let first = index.line_of(range.start);
        let last = index.line_of(range.end);
        for line in first..=last {
            let line = index.line_range(line);
            let start = line.start.max(range.start);
            let end = line.end.min(range.end);
            if start < end {
                segments.push((start, end));
            }
        }
        drop(index);
        if segments.is_empty() {
            return Ok(());
        }

        let key = Marks::key(mark);
        let runs = self.mark_runs(key, range.clone());
        let lacking = segments.iter().any(|&(a, b)| {
            runs.iter()
                .any(|&(run_start, run_end, has)| !has && run_start < b && run_end > a)
        });
        let value = if lacking { Any::Bool(true) } else { Any::Null };
        for (a, b) in segments {
            let mut attrs = Attrs::default();
            attrs.insert(key.into(), value.clone());
            self.write_attrs(a..b, &attrs)?;
        }
        Ok(())
    }

    /// Marks of the character before `at`; at the start of a line, of the
    /// character after it. Offsets that are out of range or not on a char
    /// boundary, and empty lines, yield no marks.
    pub fn marks_at(&self, at: usize) -> Marks {
        let _lock = self.lock();
        let index = self.index();
        if !index.is_char_boundary(at) {
            return Marks::default();
        }
        let target = match index.before(at) {
            Some(c) if c != '\n' => at - c.len_utf8(),
            _ => match index.at(at) {
                Some(c) if c != '\n' => at,
                _ => return Marks::default(),
            },
        };
        self.attrs_at(target)
            .map(|attrs| Marks::from_attrs(&attrs))
            .unwrap_or_default()
    }

    fn begin_edit(
        &self,
        check: impl Fn(&LineIndex) -> Result<(), DocError>,
    ) -> Result<Edit<'_>, DocError> {
        let lock = self.lock();
        let index = self.index();
        check(&index)?;
        let len = index.len();
        let needs_newline = len == index.edit_limit();
        drop(index);
        if needs_newline {
            self.insert_formatted(len, "\n", &Marks::default().to_attrs())?;
            self.doc
                .commit_with(CommitOptions::new().origin(LOAD_ORIGIN));
        }
        Ok(Edit { owner: self, lock })
    }

    fn attrs_at(&self, pos: usize) -> Option<Attrs> {
        let end = self
            .body
            .convert_pos(pos, PosType::Bytes, PosType::Unicode)?
            + 1;
        let delta = self.body.slice_delta(end - 1, end, PosType::Unicode).ok()?;
        match delta.into_iter().next()? {
            TextDelta::Insert { attributes, .. } => attributes,
            _ => None,
        }
    }

    fn write_attrs(&self, range: Range<usize>, attrs: &Attrs) -> Result<(), DocError> {
        let start = self
            .body
            .convert_pos(range.start, PosType::Bytes, PosType::Unicode)
            .ok_or(DocError::Boundary)?;
        let end = self
            .body
            .convert_pos(range.end, PosType::Bytes, PosType::Unicode)
            .ok_or(DocError::Boundary)?;
        let current = self
            .body
            .slice_delta(range.start, range.end, PosType::Bytes)
            .map_err(|_| DocError::Boundary)?;
        for (key, value) in attrs {
            let different = current.iter().any(|change| match change {
                TextDelta::Insert { attributes, .. } => {
                    let actual = attributes
                        .as_ref()
                        .and_then(|attributes| attributes.get(key));
                    actual.unwrap_or(&Any::Null) != value
                }
                _ => false,
            });
            if !different {
                continue;
            }
            if *value == Any::Null {
                self.body.unmark(start..end, key)
            } else {
                self.body.mark_utf8(range.clone(), key, value.clone())
            }
            .map_err(|_| DocError::Range)?;
        }
        Ok(())
    }

    fn insert_formatted(&self, at: usize, text: &str, attrs: &Attrs) -> Result<(), DocError> {
        if text.is_empty() {
            return Ok(());
        }
        self.body
            .insert_utf8(at, text)
            .map_err(|_| DocError::Range)?;
        self.write_attrs(at..at + text.len(), attrs)
    }

    /// Every line-attribute key of the `'\n'` at `pos`, absent ones as `Null`,
    /// ready to be written back with `format`.
    fn block_attrs_at(&self, pos: usize) -> Attrs {
        let found = self.attrs_at(pos);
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
    fn mark_runs(&self, key: &str, range: Range<usize>) -> Vec<(usize, usize, bool)> {
        let mut offset = range.start;
        self.body
            .slice_delta(range.start, range.end, PosType::Bytes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|delta| {
                let TextDelta::Insert { insert, attributes } = delta else {
                    return None;
                };
                let start = offset;
                offset += insert.len();
                let has = attributes.as_ref().and_then(|a| a.get(key)) == Some(&Any::Bool(true));
                Some((start, offset, has))
            })
            .collect()
    }

    pub fn title(&self) -> String {
        let _lock = self.lock();
        self.title.to_string()
    }

    /// Replaces the title, writing only the minimal character diff.
    pub fn set_title(&self, title: &str) {
        let _edit = Edit {
            owner: self,
            lock: self.lock(),
        };
        self.write_title(title);
    }

    fn write_title(&self, title: &str) {
        let old = self.title.to_string();
        if old == title {
            return;
        }
        let diff = TextDiff::from_chars(old.as_str(), title);
        let mut pos = 0usize;
        // Coalesce runs of the same tag so each run is one Loro operation.
        let mut run = String::new();
        let mut run_tag = ChangeTag::Equal;
        let mut flush = |tag: ChangeTag, run: &mut String| {
            let bytes = run.len();
            match tag {
                ChangeTag::Equal => pos += bytes,
                ChangeTag::Delete => self
                    .title
                    .delete_utf8(pos, bytes)
                    .expect("valid title diff"),
                ChangeTag::Insert => {
                    self.title.insert_utf8(pos, run).expect("valid title diff");
                    pos += bytes;
                }
            }
            run.clear();
        };
        for change in diff.iter_all_changes() {
            if change.tag() != run_tag {
                flush(run_tag, &mut run);
                run_tag = change.tag();
            }
            run.push_str(change.value());
        }
        flush(run_tag, &mut run);
    }
}

/// `at` must lie within `s` and on a char boundary.
fn check_offset(s: &LineIndex, at: usize) -> Result<(), DocError> {
    if at > s.len() {
        Err(DocError::Range)
    } else if !s.is_char_boundary(at) {
        Err(DocError::Boundary)
    } else {
        Ok(())
    }
}

fn check_range(s: &LineIndex, range: &Range<usize>) -> Result<(), DocError> {
    if range.start > range.end {
        return Err(DocError::Range);
    }
    check_offset(s, range.start)?;
    check_offset(s, range.end)
}

fn has_unknown_marks(attrs: &Attrs) -> bool {
    attrs.keys().any(|key| {
        !BLOCK_KEYS.contains(&key.as_str())
            && !["bold", "italic", "strike", "code"].contains(&key.as_str())
    })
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
            let _edit = Edit {
                owner: &d,
                lock: d.lock(),
            };
            d.body.insert_utf8(0, "Hi").unwrap();
            d.write_attrs(0..1, &bold().to_attrs()).unwrap();
            d.insert_formatted(
                2,
                "\n",
                &BlockAttrs {
                    kind: BlockKind::Heading(2),
                    ..Default::default()
                }
                .to_attrs(),
            )
            .unwrap();
            // Explicit attrs: a plain insert would inherit the heading just written.
            d.insert_formatted(3, "é\u{2028}x", &Marks::default().to_attrs())
                .unwrap();
            d.insert_formatted(
                3 + "é\u{2028}x".len(),
                "\n",
                &BlockAttrs::default().to_attrs(),
            )
            .unwrap();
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
            let _edit = Edit {
                owner: &d,
                lock: d.lock(),
            };
            drop(_edit);
            drop(d.begin_edit(|_| Ok(())).unwrap());
            drop(d.begin_edit(|_| Ok(())).unwrap());
        }
        assert_eq!(d.text(), "\n");
        assert_eq!(d.snapshot().len(), 1);
    }

    #[test]
    fn missing_trailing_newline_is_a_paragraph() {
        let d = VeilDoc::new();
        {
            let _edit = Edit {
                owner: &d,
                lock: d.lock(),
            };
            d.body.insert_utf8(0, "ab").unwrap();
        }
        let blocks = d.snapshot();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].spans[0].text, "ab");
        assert_eq!((blocks[0].start, blocks[0].end), (0, 2));
    }

    #[test]
    fn line_index_matches_text_after_every_op() {
        let doc = VeilDoc::new();
        let mut state = 0x7665_696c_u32;
        for _ in 0..1_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let text = doc.text();
            let boundaries: Vec<_> = text
                .char_indices()
                .map(|(at, _)| at)
                .chain([text.len()])
                .collect();
            let at = boundaries[(state >> 8) as usize % boundaries.len()];
            match state % 8 {
                0 => doc.insert(at, "\u{00e9}X", bold()).unwrap(),
                1 => {
                    doc.split_block(at).unwrap();
                }
                2 => {
                    doc.join_backward(at).unwrap();
                }
                3 => doc.toggle_quote(at..at).unwrap(),
                4 => doc.delete(0..at).unwrap(),
                5 => doc.set_block_kind(at..at, BlockKind::Heading(2)).unwrap(),
                6 => {
                    doc.undo();
                }
                _ => {
                    doc.redo();
                }
            }
            assert_eq!(doc.index().text(), doc.body.to_string());
            assert_eq!(doc.blocks(0..doc.line_count()), doc.snapshot());
        }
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
        let mut a = Attrs::default();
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
            let _edit = Edit {
                owner: &d,
                lock: d.lock(),
            };
            let mut pos = 0usize;
            for (text, attrs) in lines {
                d.insert_formatted(pos, text, &Marks::default().to_attrs())
                    .unwrap();
                pos += text.len();
                d.insert_formatted(pos, "\n", &attrs.to_attrs()).unwrap();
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
        assert!(loaded.load_blocks("T", &blocks, None));
        let piecewise = VeilDoc::new();
        {
            let _edit = Edit {
                owner: &piecewise,
                lock: piecewise.lock(),
            };
            let mut pos = 0usize;
            for b in &blocks {
                for s in &b.spans {
                    piecewise
                        .insert_formatted(pos, &s.text, &s.marks.to_attrs())
                        .unwrap();
                    pos += s.text.len();
                }
                piecewise
                    .insert_formatted(pos, "\n", &b.attrs.to_attrs())
                    .unwrap();
                pos += 1;
            }
            piecewise.title.insert_utf8(0, "T").unwrap();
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
        to.import(&from.export_since(&to.version()).unwrap())
            .unwrap();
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
        let before = a.doc.oplog_vv();
        a.set_title("é日yx");
        // Only one char ("y", one block of length 1) was inserted: the
        // clock advanced by exactly 1 and nothing was deleted.
        let after = a.doc.oplog_vv();
        let client = a.peer_id();
        assert_eq!(
            after.get(&client).unwrap() - before.get(&client).unwrap(),
            1
        );
    }

    /// Installs a gap hook that, once, replaces the body with `text` + the
    /// final `'\n'` through a remote-origin transaction.
    fn replace_body_in_gap(d: &VeilDoc, text: &'static str) {
        let peer = VeilDoc::new();
        sync(d, &peer);
        peer.delete(0..peer.len() - 1).unwrap();
        peer.insert(0, text, Marks::default()).unwrap();
        sync(&peer, d);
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
