//! Applying a whole new block list to a live document as a minimal edit.

use std::time::Duration;

use super::*;

/// Upper bound on the character diff. Past it `similar` settles for a
/// coarser (still correct) diff, so a wholesale rewrite never stalls.
const DIFF_TIMEOUT: Duration = Duration::from_millis(500);

/// Target formatting of a run of the new body.
#[derive(Clone, PartialEq)]
enum Fmt {
    /// Text (never containing `'\n'`) with these marks.
    Text(Marks),
    /// One `'\n'` ending a line with these attributes.
    Line(BlockAttrs),
}

impl Fmt {
    /// The full attribute map to write: every inline and line key, absent
    /// ones `Null`, so nothing is inherited.
    fn full_attrs(&self) -> Attrs {
        let (mut attrs, rest) = match self {
            Fmt::Text(marks) => (marks.to_attrs(), BlockAttrs::default().to_attrs()),
            Fmt::Line(line) => (line.to_attrs(), Marks::default().to_attrs()),
        };
        attrs.extend(rest);
        attrs
    }

    /// Whether `current` (the attributes stored on such a run) already reads
    /// as this formatting.
    fn matches(&self, current: &Attrs) -> bool {
        match self {
            Fmt::Text(marks) => Marks::from_attrs(current) == *marks,
            Fmt::Line(line) => BlockAttrs::from_attrs(current) == *line,
        }
    }
}

/// A sequence of `(byte length, value)` runs read front to back.
struct Runs<'a, T> {
    runs: &'a [(usize, T)],
    index: usize,
    /// Bytes of `runs[index]` already consumed.
    used: usize,
}

impl<'a, T> Runs<'a, T> {
    fn new(runs: &'a [(usize, T)]) -> Self {
        Runs {
            runs,
            index: 0,
            used: 0,
        }
    }

    /// The current run's value and its remaining length.
    fn peek(&self) -> Option<(&'a T, usize)> {
        self.runs
            .get(self.index)
            .map(|(len, value)| (value, len - self.used))
    }

    fn advance(&mut self, mut n: usize) {
        while n > 0 {
            let Some((_, rest)) = self.peek() else { return };
            let step = rest.min(n);
            self.used += step;
            n -= step;
            if self.used == self.runs[self.index].0 {
                self.index += 1;
                self.used = 0;
            }
        }
    }
}

/// Builds the delta, merging neighbouring operations of the same shape.
#[derive(Default)]
struct DeltaBuilder {
    ops: Vec<Delta<In>>,
    /// Pending text and attributes of an insert not yet pushed.
    insert: Option<(String, Attrs)>,
}

impl DeltaBuilder {
    fn retain(&mut self, len: usize, attrs: Option<Attrs>) {
        self.flush_insert();
        if let Some(Delta::Retain(last, last_attrs)) = self.ops.last_mut() {
            if last_attrs.as_deref() == attrs.as_ref() {
                *last += len as u32;
                return;
            }
        }
        self.ops
            .push(Delta::Retain(len as u32, attrs.map(Box::new)));
    }

    fn delete(&mut self, len: usize) {
        self.flush_insert();
        if let Some(Delta::Deleted(last)) = self.ops.last_mut() {
            *last += len as u32;
        } else {
            self.ops.push(Delta::Deleted(len as u32));
        }
    }

    fn insert(&mut self, text: &str, attrs: Attrs) {
        match &mut self.insert {
            Some((pending, pending_attrs)) if *pending_attrs == attrs => pending.push_str(text),
            _ => {
                self.flush_insert();
                self.insert = Some((text.to_owned(), attrs));
            }
        }
    }

    fn flush_insert(&mut self) {
        if let Some((text, attrs)) = self.insert.take() {
            self.ops.push(Delta::Inserted(
                In::Any(Any::from(text)),
                Some(Box::new(attrs)),
            ));
        }
    }

    /// The operations, without a trailing plain retain (it changes nothing).
    fn finish(mut self) -> Vec<Delta<In>> {
        self.flush_insert();
        if let Some(Delta::Retain(_, None)) = self.ops.last() {
            self.ops.pop();
        }
        self.ops
    }
}

impl VeilDoc {
    /// Makes the body equal to `blocks` (their `start`/`end` ignored; none
    /// means one empty paragraph) and the title equal to `title`, in one
    /// local transaction that is its own undo step.
    ///
    /// Only the character diff is written, so concurrent remote edits
    /// elsewhere survive, then only the runs whose marks and the line breaks
    /// whose attributes differ from the target are reformatted. Inserted text
    /// carries full attribute maps. The final `'\n'` is never deleted or
    /// inserted after. Everything goes through one yrs delta with a moving
    /// cursor, so the cost is linear in the document size plus the diff.
    pub(crate) fn apply_blocks(&self, title: &str, blocks: &[Block]) {
        let (target, target_runs) = flatten(blocks);
        if to_u32(target.len()).is_err() {
            return;
        }
        let mut lock = self.lock();
        // A separate undo step from any typing just before.
        lock.reset();
        {
            let Ok((mut txn, _)) = self.begin_edit(&lock, |_| Ok(())) else {
                return;
            };
            // The current body as attributed chunks, straight from yrs, so
            // offsets match what the delta walks. Embeds (never written by
            // Veil, invisible in its model) would throw those offsets off,
            // so any a peer sent are removed first.
            let (current, current_runs) = loop {
                let (current, runs, embeds) = self.attributed_body(&txn);
                if embeds.is_empty() {
                    break (current, runs);
                }
                for at in embeds.into_iter().rev() {
                    self.body.remove_range(&mut txn, at, 1);
                }
            };
            let delta = body_delta(&current, &current_runs, &target, &target_runs);
            if !delta.is_empty() {
                self.body.apply_delta(&mut txn, delta);
            }
            self.write_title(&mut txn, title);
        }
        // And from any typing just after.
        lock.reset();
    }
}

impl VeilDoc {
    /// The body's text and `(byte length, attributes)` runs, plus the yrs
    /// offset of every non-text chunk (embed), which the text leaves out.
    fn attributed_body<T: ReadTxn>(&self, txn: &T) -> (String, Vec<(usize, Attrs)>, Vec<u32>) {
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut embeds = Vec::new();
        let mut offset = 0u32;
        for diff in self.body.diff(txn, |_| ()) {
            if let Out::Any(Any::String(chunk)) = &diff.insert {
                text.push_str(chunk);
                runs.push((
                    chunk.len(),
                    diff.attributes.as_deref().cloned().unwrap_or_default(),
                ));
                offset += chunk.len() as u32;
            } else {
                embeds.push(offset);
                offset += 1;
            }
        }
        (text, runs, embeds)
    }
}

/// The target body text (every block's content and its `'\n'`) and its
/// formatting runs. No blocks give one empty paragraph.
fn flatten(blocks: &[Block]) -> (String, Vec<(usize, Fmt)>) {
    let mut text = String::new();
    let mut runs: Vec<(usize, Fmt)> = Vec::new();
    let empty = [Block {
        attrs: BlockAttrs::default(),
        spans: Vec::new(),
        start: 0,
        end: 0,
    }];
    let blocks = if blocks.is_empty() {
        &empty[..]
    } else {
        blocks
    };
    for block in blocks {
        for span in block.spans.iter().filter(|s| !s.text.is_empty()) {
            text.push_str(&span.text);
            match runs.last_mut() {
                Some((len, Fmt::Text(marks))) if *marks == span.marks => *len += span.text.len(),
                _ => runs.push((span.text.len(), Fmt::Text(span.marks))),
            }
        }
        text.push('\n');
        runs.push((1, Fmt::Line(block.attrs.clone())));
    }
    (text, runs)
}

/// The delta turning `current` (formatted by `current_runs`) into `target`
/// (formatted by `target_runs`). `target` ends with `'\n'`.
fn body_delta(
    current: &str,
    current_runs: &[(usize, Attrs)],
    target: &str,
    target_runs: &[(usize, Fmt)],
) -> Vec<Delta<In>> {
    // The final '\n' stays put: diff everything before it.
    let has_final = current.ends_with('\n');
    let old = if has_final {
        &current[..current.len() - 1]
    } else {
        current
    };
    let new = &target[..target.len() - 1];

    let mut out = DeltaBuilder::default();
    let mut cur = Runs::new(current_runs);
    let mut tgt = Runs::new(target_runs);
    let mut t_pos = 0usize;

    let diff = TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_chars(old, new);
    let mut tag = ChangeTag::Equal;
    let mut len = 0usize;
    let mut step = |tag: ChangeTag, len: usize, out: &mut DeltaBuilder| match tag {
        ChangeTag::Equal => {
            retain_equal(len, &mut cur, &mut tgt, out);
            t_pos += len;
        }
        ChangeTag::Delete => {
            cur.advance(len);
            out.delete(len);
        }
        ChangeTag::Insert => {
            insert_target(&target[t_pos..t_pos + len], &mut tgt, out);
            t_pos += len;
        }
    };
    for change in diff.iter_all_changes() {
        if change.tag() != tag {
            step(tag, len, &mut out);
            tag = change.tag();
            len = 0;
        }
        len += change.value().len();
    }
    step(tag, len, &mut out);
    // The final line ending: reformat the kept one, or add the missing one.
    if has_final {
        step(ChangeTag::Equal, 1, &mut out);
    } else {
        step(ChangeTag::Insert, 1, &mut out);
    }
    out.finish()
}

/// Walks `len` bytes that are equal in both texts, reformatting each piece
/// whose current attributes do not read as its target formatting.
fn retain_equal(
    mut len: usize,
    cur: &mut Runs<Attrs>,
    tgt: &mut Runs<Fmt>,
    out: &mut DeltaBuilder,
) {
    while len > 0 {
        let (Some((attrs, cur_rest)), Some((fmt, tgt_rest))) = (cur.peek(), tgt.peek()) else {
            return;
        };
        let n = len.min(cur_rest).min(tgt_rest);
        let fix = (!fmt.matches(attrs)).then(|| fmt.full_attrs());
        out.retain(n, fix);
        cur.advance(n);
        tgt.advance(n);
        len -= n;
    }
}

/// Inserts `text` (the next bytes of the target) with the full attributes of
/// each target run it covers.
fn insert_target(mut text: &str, tgt: &mut Runs<Fmt>, out: &mut DeltaBuilder) {
    while !text.is_empty() {
        let Some((fmt, rest)) = tgt.peek() else {
            return;
        };
        let n = rest.min(text.len());
        out.insert(&text[..n], fmt.full_attrs());
        tgt.advance(n);
        text = &text[n..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A peer's embed (Veil never writes one) does not shift the offsets
    /// the apply delta walks; it is removed with the rest of the edit.
    #[test]
    fn apply_removes_foreign_embeds_and_keeps_offsets() {
        let d = VeilDoc::new();
        d.insert(0, "abcdef", Marks::default()).unwrap();
        {
            let _lock = d.lock();
            let mut txn = d.doc.transact_mut_with(REMOTE_ORIGIN);
            d.body.insert_embed(&mut txn, 2, Any::Bool(true));
        }
        let span = |text: &str, bold| Span {
            text: text.into(),
            marks: Marks {
                bold,
                ..Default::default()
            },
        };
        let block = Block {
            attrs: BlockAttrs::default(),
            spans: vec![span("ab", false), span("cd", true), span("eXf", false)],
            start: 0,
            end: 0,
        };
        d.apply_blocks("", std::slice::from_ref(&block));
        assert_eq!(d.text(), "abcdeXf\n");
        assert_eq!(d.len(), 8, "no embed left");
        assert_eq!(d.snapshot()[0].spans, block.spans);
    }
}
