//! Block operations: every function here rewrites line attributes (stored on
//! each line's terminating `'\n'`) or adds/removes whole lines.

use super::*;
use crate::model::{BlockKind, MAX_INDENT};

fn is_list(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Task { .. }
    )
}

/// Whether applying `wanted` to a line of kind `have` is "the same kind
/// again". Task state and code language do not make kinds differ.
fn same_kind(have: &BlockKind, wanted: &BlockKind) -> bool {
    match (have, wanted) {
        (BlockKind::Task { .. }, BlockKind::Task { .. })
        | (BlockKind::CodeBlock { .. }, BlockKind::CodeBlock { .. }) => true,
        _ => have == wanted,
    }
}

/// Attributes of the line created below `cur` by Enter.
fn next_line_attrs(cur: &BlockAttrs) -> BlockAttrs {
    let kind = match cur.kind {
        BlockKind::Heading(_) | BlockKind::Rule => BlockKind::Paragraph,
        BlockKind::Task { .. } => BlockKind::Task { checked: false },
        ref other => other.clone(),
    };
    BlockAttrs {
        kind,
        ..cur.clone()
    }
}

impl VeilDoc {
    /// The line containing byte offset `at` (the line break belongs to the
    /// line it ends; offsets past the end give the last line) and its index.
    pub fn block_at(&self, at: usize) -> (usize, Block) {
        let mut blocks = self.snapshot();
        let index = line_index(&blocks, at);
        (index, blocks.swap_remove(index))
    }

    /// Sets `kind` on every line touched by `range`. When every touched line
    /// already has that kind the lines become paragraphs instead (toggle).
    /// Only list kinds keep their indent. A range ending exactly at a line's
    /// start does not touch that line.
    pub fn set_block_kind(&self, range: Range<usize>, kind: BlockKind) -> Result<(), DocError> {
        self.map_lines(range, |lines| {
            let off = lines.iter().all(|l| same_kind(&l.attrs.kind, &kind));
            lines
                .iter()
                .map(|l| {
                    let mut a = l.attrs.clone();
                    if off {
                        a.kind = BlockKind::Paragraph;
                    } else if !same_kind(&a.kind, &kind) {
                        a.kind = kind.clone();
                    }
                    if !is_list(&a.kind) {
                        a.indent = 0;
                    }
                    a
                })
                .collect()
        })
    }

    /// Adds `delta` to the indent of every touched list line, clamped to
    /// `0..=8`. Other lines are left alone.
    pub fn indent(&self, range: Range<usize>, delta: i8) -> Result<(), DocError> {
        self.map_lines(range, |lines| {
            lines
                .iter()
                .map(|l| {
                    let mut a = l.attrs.clone();
                    if is_list(&a.kind) {
                        let n = i16::from(a.indent) + i16::from(delta);
                        a.indent = n.clamp(0, i16::from(MAX_INDENT)) as u8;
                    }
                    a
                })
                .collect()
        })
    }

    /// Turns the quote off when every touched line has it, on otherwise.
    pub fn toggle_quote(&self, range: Range<usize>) -> Result<(), DocError> {
        self.map_lines(range, |lines| {
            let on = !lines.iter().all(|l| l.attrs.quote);
            lines
                .iter()
                .map(|l| BlockAttrs {
                    quote: on,
                    ..l.attrs.clone()
                })
                .collect()
        })
    }

    /// Flips the checked state of the task line containing `at`; any other
    /// line is left alone.
    pub fn toggle_task(&self, at: usize) -> Result<(), DocError> {
        self.map_lines(at..at, |lines| {
            lines
                .iter()
                .map(|l| {
                    let mut a = l.attrs.clone();
                    if let BlockKind::Task { checked } = a.kind {
                        a.kind = BlockKind::Task { checked: !checked };
                    }
                    a
                })
                .collect()
        })
    }

    /// Enter at `at`. Returns the new caret.
    ///
    /// The upper line keeps its attributes; the lower line gets the same
    /// except that a heading or rule gives way to a paragraph and a task
    /// starts unchecked. Enter at the start of a non-empty line instead
    /// pushes that line down with its attributes unchanged and leaves a plain
    /// empty paragraph above it (kind paragraph, indent 0; the quote is kept
    /// so a quoted block does not gain a hole in its quote bar). Enter on an
    /// empty list line turns it into a paragraph, and on an empty quoted line
    /// removes the quote, without inserting anything.
    pub fn split_block(&self, at: usize) -> Result<usize, DocError> {
        let mut txn = self.local_txn();
        let s = self.body.get_string(&txn);
        check_offset(&s, at)?;
        let s = self.materialize(&mut txn, s);
        let at = at.min(edit_limit(&s));
        let (_, line) = self.line_at(&txn, at);
        let cur = line.attrs.clone();
        let has_break = line.end < s.len();

        if line.start == line.end && has_break && (is_list(&cur.kind) || cur.quote) {
            let mut a = cur;
            if is_list(&a.kind) {
                a.kind = BlockKind::Paragraph;
                a.indent = 0;
            } else {
                a.quote = false;
            }
            self.write_line_attrs(&mut txn, line.end, &a)?;
            return Ok(at);
        }

        // The new break ends the upper line; the original break now ends the
        // lower one.
        if at == line.start && line.start < line.end {
            // The original break keeps `cur`; only the new, empty upper line
            // is a plain paragraph.
            let upper = BlockAttrs {
                kind: BlockKind::Paragraph,
                indent: 0,
                quote: cur.quote,
            };
            self.insert_break(&mut txn, at, &upper)?;
        } else {
            let lower = next_line_attrs(&cur);
            self.insert_break(&mut txn, at, &cur)?;
            if has_break && lower != cur {
                self.write_line_attrs(&mut txn, line.end + 1, &lower)?;
            }
        }
        Ok(at + 1)
    }

    /// Backspace at the start of a line. Returns the new caret.
    ///
    /// An indented list line outdents; any other list, heading, code or
    /// quoted line becomes a plain paragraph; a plain paragraph joins the
    /// previous line (see [`Self::delete`] for which attributes survive), and
    /// at offset 0 does nothing. An `at` that is not a line start does
    /// nothing either.
    pub fn join_backward(&self, at: usize) -> Result<usize, DocError> {
        let mut txn = self.local_txn();
        let s = self.body.get_string(&txn);
        check_offset(&s, at)?;
        let s = self.materialize(&mut txn, s);
        let (_, line) = self.line_at(&txn, at);
        if at != line.start {
            return Ok(at);
        }

        let mut a = line.attrs.clone();
        if is_list(&a.kind) && a.indent > 0 {
            a.indent -= 1;
        } else if is_list(&a.kind)
            || matches!(a.kind, BlockKind::Heading(_) | BlockKind::CodeBlock { .. })
            || a.quote
        {
            a = BlockAttrs::default();
        } else if at == 0 {
            return Ok(0);
        } else {
            self.delete_joining(&mut txn, &s, at - 1, at)?;
            return Ok(at - 1);
        }
        self.write_line_attrs(&mut txn, line.end, &a)?;
        Ok(at)
    }

    /// Inserts a horizontal rule line after the line containing `at`, then an
    /// empty paragraph. Returns the caret in that paragraph.
    pub fn insert_rule(&self, at: usize) -> Result<usize, DocError> {
        let mut txn = self.local_txn();
        let s = self.body.get_string(&txn);
        check_offset(&s, at)?;
        let s = self.materialize(&mut txn, s);
        let at = at.min(edit_limit(&s));
        let (_, line) = self.line_at(&txn, at);

        // Inserted before the line's own break (never after the final one):
        // that break ends the new paragraph, the two new ones end the current
        // line and the rule.
        let rule = BlockAttrs {
            kind: BlockKind::Rule,
            ..Default::default()
        };
        self.insert_break(&mut txn, line.end, &line.attrs)?;
        self.insert_break(&mut txn, line.end + 1, &rule)?;
        if line.end < s.len() {
            self.write_line_attrs(&mut txn, line.end + 2, &BlockAttrs::default())?;
        } else {
            self.insert_break(&mut txn, line.end + 2, &BlockAttrs::default())?;
        }
        Ok(line.end + 2)
    }

    /// Validates `range`, then rewrites the attributes of every line it
    /// touches with `update` (one result per line), writing only the lines
    /// that changed.
    fn map_lines(
        &self,
        range: Range<usize>,
        update: impl FnOnce(&[Block]) -> Vec<BlockAttrs>,
    ) -> Result<(), DocError> {
        let mut txn = self.local_txn();
        let s = self.body.get_string(&txn);
        check_range(&s, &range)?;
        let s = self.materialize(&mut txn, s);

        let blocks = self.blocks_in(&txn);
        let first = line_index(&blocks, range.start);
        let last = line_index(&blocks, range.end.saturating_sub(1).max(range.start));
        // A final line without a break (remote peers only) has nowhere to
        // keep attributes.
        let touched: Vec<Block> = blocks[first..=last]
            .iter()
            .filter(|b| b.end < s.len())
            .cloned()
            .collect();
        let updated = update(&touched);
        for (line, attrs) in touched.iter().zip(&updated) {
            if *attrs != line.attrs {
                self.write_line_attrs(&mut txn, line.end, attrs)?;
            }
        }
        Ok(())
    }

    /// The line containing `at`, with its index.
    fn line_at<T: ReadTxn>(&self, txn: &T, at: usize) -> (usize, Block) {
        let mut blocks = self.blocks_in(txn);
        let index = line_index(&blocks, at);
        (index, blocks.swap_remove(index))
    }

    /// Writes every line-attribute key onto the `'\n'` at `line_end`, so keys
    /// absent from `attrs` are cleared.
    fn write_line_attrs(
        &self,
        txn: &mut TransactionMut,
        line_end: usize,
        attrs: &BlockAttrs,
    ) -> Result<(), DocError> {
        self.body
            .format(txn, to_u32(line_end)?, 1, attrs.to_attrs());
        Ok(())
    }

    /// Inserts a `'\n'` carrying exactly `attrs` (a plain insert would
    /// inherit the formatting of the preceding item).
    fn insert_break(
        &self,
        txn: &mut TransactionMut,
        at: usize,
        attrs: &BlockAttrs,
    ) -> Result<(), DocError> {
        self.body
            .insert_with_attributes(txn, to_u32(at)?, "\n", attrs.to_attrs());
        Ok(())
    }
}

/// Index of the line containing byte `at`: the last one starting at or before
/// it. `blocks` is never empty.
fn line_index(blocks: &[Block], at: usize) -> usize {
    blocks.partition_point(|b| b.start <= at).saturating_sub(1)
}
