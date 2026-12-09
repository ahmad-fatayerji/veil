//! Applying a whole new block list to a live document as a minimal edit.

use super::*;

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

enum Operation {
    Retain(usize, Option<Attrs>),
    Delete(usize),
    Insert(String, Attrs),
}

#[derive(Default)]
struct DeltaBuilder {
    ops: Vec<Operation>,
}

impl DeltaBuilder {
    fn retain(&mut self, len: usize, attrs: Option<Attrs>) {
        if let Some(Operation::Retain(last, last_attrs)) = self.ops.last_mut() {
            if *last_attrs == attrs {
                *last += len;
                return;
            }
        }
        self.ops.push(Operation::Retain(len, attrs));
    }

    fn delete(&mut self, len: usize) {
        if let Some(Operation::Delete(last)) = self.ops.last_mut() {
            *last += len;
        } else {
            self.ops.push(Operation::Delete(len));
        }
    }

    fn insert(&mut self, text: &str, attrs: Attrs) {
        match self.ops.last_mut() {
            Some(Operation::Insert(pending, previous)) if *previous == attrs => {
                pending.push_str(text)
            }
            _ => self.ops.push(Operation::Insert(text.to_owned(), attrs)),
        }
    }

    fn finish(mut self) -> Vec<Operation> {
        if matches!(self.ops.last(), Some(Operation::Retain(_, None))) {
            self.ops.pop();
        }
        self.ops
    }
}

impl VeilDoc {
    /// Applies source edits and formatting together as a single undo step.
    pub(crate) fn apply_blocks(&self, title: Option<&str>, blocks: &[Block], source: &str) {
        let (target, target_runs) = flatten(blocks);
        let mut lock = self.lock();
        let mut current = String::new();
        let mut runs = Vec::new();
        for change in self.body.to_delta() {
            if let TextDelta::Insert { insert, attributes } = change {
                runs.push((insert.len(), attributes.unwrap_or_default()));
                current.push_str(&insert);
            }
        }
        let can_cache = !runs.iter().any(|(_, attrs)| has_unknown_marks(attrs));
        let operations = body_delta(&current, &runs, &target, &target_runs);
        let requested_title = title.unwrap_or("");
        if operations.is_empty() && requested_title == self.title.to_string() {
            if can_cache {
                self.remember_source(source, title, blocks.len());
            }
            return;
        }
        self.begin_source_undo(&mut lock);
        let mut offset = 0;
        for operation in operations {
            match operation {
                Operation::Retain(len, attrs) => {
                    if let Some(attrs) = attrs {
                        self.write_attrs(offset..offset + len, &attrs)
                            .expect("validated Markdown range");
                    }
                    offset += len;
                }
                Operation::Delete(len) => self
                    .body
                    .delete_utf8(offset, len)
                    .expect("validated Markdown deletion"),
                Operation::Insert(text, attrs) => {
                    self.insert_formatted(offset, &text, &attrs)
                        .expect("validated Markdown insertion");
                    offset += text.len();
                }
            }
        }
        self.write_title(requested_title);
        self.finish_source_undo(&mut lock);
        if can_cache {
            self.remember_source(source, title, blocks.len());
        }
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
) -> Vec<Operation> {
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

    let diff = TextDiff::from_lines(old, new);
    let mut step = |tag: ChangeTag, len: usize, out: &mut DeltaBuilder| {
        if len == 0 {
            return;
        }
        match tag {
            ChangeTag::Equal => {
                retain_equal(len, &mut cur, &mut tgt, out);
                t_pos += len;
            }
            ChangeTag::Delete => {
                let mut remaining = len;
                while remaining != 0 {
                    let (attrs, available) = cur.peek().expect("deletion lies inside source");
                    let count = remaining.min(available);
                    if has_unknown_marks(attrs) {
                        out.retain(count, None);
                    } else {
                        out.delete(count);
                    }
                    cur.advance(count);
                    remaining -= count;
                }
            }
            ChangeTag::Insert => {
                insert_target(&target[t_pos..t_pos + len], &mut tgt, out);
                t_pos += len;
            }
        }
    };
    for op in diff.ops() {
        let old_lines = &diff.old_slices()[op.old_range()];
        let new_lines = &diff.new_slices()[op.new_range()];
        if op.tag() == similar::DiffTag::Equal {
            step(
                ChangeTag::Equal,
                old_lines.iter().map(|line| line.len()).sum(),
                &mut out,
            );
            continue;
        }
        let paired = old_lines.len().min(new_lines.len());
        for (old_line, new_line) in old_lines.iter().zip(new_lines) {
            let chars = TextDiff::from_chars(*old_line, *new_line);
            let mut tag = ChangeTag::Equal;
            let mut len = 0;
            for change in chars.iter_all_changes() {
                if change.tag() != tag {
                    step(tag, len, &mut out);
                    tag = change.tag();
                    len = 0;
                }
                len += change.value().len();
            }
            step(tag, len, &mut out);
        }
        step(
            ChangeTag::Delete,
            old_lines[paired..].iter().map(|line| line.len()).sum(),
            &mut out,
        );
        step(
            ChangeTag::Insert,
            new_lines[paired..].iter().map(|line| line.len()).sum(),
            &mut out,
        );
    }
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

    #[test]
    fn apply_keeps_foreign_content() {
        let raw = LoroDoc::new();
        let mut styles = StyleConfigMap::new();
        styles.insert(
            "comment".into(),
            StyleConfig::new().expand(ExpandType::None),
        );
        raw.config_text_style(styles);
        let body = raw.get_text(DOCUMENT_TEXT);
        body.insert_utf8(0, "aXb\n").unwrap();
        body.mark_utf8(1..2, "comment", "foreign").unwrap();
        let doc = VeilDoc::new();
        doc.import(&raw.export(ExportMode::Snapshot).unwrap())
            .unwrap();

        crate::apply_markdown(&doc, "ab");
        assert_eq!(doc.text(), "aXb\n");
        assert_eq!(
            doc.attrs_at(1).unwrap().get("comment"),
            Some(&Any::from("foreign"))
        );
    }
}
