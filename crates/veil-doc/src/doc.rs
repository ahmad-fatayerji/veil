//! The collaborative document: a yrs `Doc` with a body text and a title text.

use similar::{ChangeTag, TextDiff};
use yrs::types::text::Diff;
use yrs::Any;
use yrs::{Doc, GetString, OffsetKind, Options, Out, Text, TextRef, Transact, TransactionMut};

use crate::model::{Block, BlockAttrs, Marks, Span, DOCUMENT_TEXT, TITLE_TEXT};

/// Origin tag for every local write, so an undo manager can track only the
/// local user's edits.
pub(crate) const LOCAL_ORIGIN: &str = "veil-local";

pub struct VeilDoc {
    doc: Doc,
    body: TextRef,
    title: TextRef,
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
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Bytes,
            ..Default::default()
        });
        let body = doc.get_or_insert_text(DOCUMENT_TEXT);
        let title = doc.get_or_insert_text(TITLE_TEXT);
        VeilDoc { doc, body, title }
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
    /// editing op calls this first, inside its own local transaction.
    #[allow(dead_code)]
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
        let txn = self.doc.transact();
        let diffs: Vec<Diff<()>> = self.body.diff(&txn, |_| ());
        drop(txn);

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
