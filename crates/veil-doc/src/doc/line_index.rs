use std::ops::Range;

use imbl::Vector;
use loro::{LoroValue, TextDelta};
use ropey::Rope;

use crate::model::{Attrs, BLOCK_KEYS};
use crate::{Block, BlockAttrs, ChangedLines};

#[derive(Clone, Default)]
struct LineAttrs {
    raw: Option<Box<Attrs>>,
    resolved: BlockAttrs,
}

impl LineAttrs {
    fn apply(&mut self, patch: &Attrs) {
        for key in BLOCK_KEYS {
            match patch.get(key) {
                Some(LoroValue::Null) => {
                    if let Some(raw) = &mut self.raw {
                        raw.remove(key);
                    }
                }
                Some(value) => {
                    self.raw
                        .get_or_insert_with(Default::default)
                        .insert(key.to_owned(), value.clone());
                }
                None => {}
            }
        }
        if self.raw.as_ref().is_some_and(|raw| raw.is_empty()) {
            self.raw = None;
        }
        self.resolved = self
            .raw
            .as_deref()
            .map(BlockAttrs::from_attrs)
            .unwrap_or_default();
    }
}

/// A text mirror addressed in bytes, with a chunked, line-counted RRB tree
/// of attribute entries. Only terminating newlines have stored attributes.
#[derive(Default)]
pub(crate) struct LineIndex {
    rope: Rope,
    lines: Vector<LineAttrs>,
}

impl LineIndex {
    pub fn apply(&mut self, delta: &[TextDelta]) -> Vec<ChangedLines> {
        if self.len() == 0
            && !delta.is_empty()
            && delta
                .iter()
                .all(|item| matches!(item, TextDelta::Insert { .. }))
        {
            let mut text = String::new();
            for item in delta {
                if let TextDelta::Insert { insert, attributes } = item {
                    self.lines
                        .extend(Self::newlines(insert, attributes.as_ref()));
                    text.push_str(insert);
                }
            }
            self.rope = Rope::from_str(&text);
            return vec![ChangedLines {
                start: 0,
                old_count: 1,
                new_count: self.line_count(),
            }];
        }
        let mut changes = Vec::<ChangedLines>::new();
        let mut pos = 0;
        for item in delta {
            let start = self.rope.char_to_line(pos);
            let before = self.line_count();
            let (changed, affected) = match item {
                TextDelta::Insert { insert, attributes } => {
                    let added: Vector<_> = Self::newlines(insert, attributes.as_ref()).collect();
                    if !added.is_empty() {
                        let after = self.lines.split_off(start);
                        self.lines.append(added);
                        self.lines.append(after);
                    }
                    self.rope.insert(pos, insert);
                    pos += insert.chars().count();
                    (true, 1)
                }
                TextDelta::Delete { delete } => {
                    let end = self.rope.char_to_line(pos + delete);
                    if start != end {
                        let mut removed = self.lines.split_off(start);
                        let after = removed.split_off(end - start);
                        self.lines.append(after);
                    }
                    self.rope.remove(pos..pos + delete);
                    (true, end - start + 1)
                }
                TextDelta::Retain { retain, attributes } => {
                    pos += retain;
                    let end = self.rope.char_to_line(pos);
                    if let Some(attrs) = attributes {
                        for line in start..end {
                            self.lines[line].apply(attrs);
                        }
                    }
                    (
                        attributes.is_some(),
                        end - start + usize::from(pos > self.rope.line_to_char(end)),
                    )
                }
            };
            if changed {
                let old_count = affected.min(before.saturating_sub(start));
                let new_count = old_count + self.line_count().saturating_sub(before)
                    - before.saturating_sub(self.line_count());
                let next = ChangedLines {
                    start,
                    old_count,
                    new_count,
                };
                if let Some(last) = changes
                    .last_mut()
                    .filter(|last| next.start <= last.start + last.new_count)
                {
                    let covered = (last.start + last.new_count)
                        .saturating_sub(next.start)
                        .min(next.old_count);
                    last.old_count += next.old_count - covered;
                    last.new_count = last.new_count - covered + next.new_count;
                } else {
                    changes.push(next);
                }
            }
        }
        changes
    }

    fn newlines<'a>(text: &'a str, attrs: Option<&Attrs>) -> impl Iterator<Item = LineAttrs> + 'a {
        let mut line = LineAttrs::default();
        if let Some(attrs) = attrs {
            line.apply(attrs);
        }
        text.bytes()
            .filter(|&b| b == b'\n')
            .map(move |_| line.clone())
    }

    pub fn line_count(&self) -> usize {
        let trailing = self.has_trailing_newline();
        self.rope.len_lines() - usize::from(trailing)
    }

    pub fn line_of(&self, byte: usize) -> usize {
        self.rope
            .byte_to_line(byte.min(self.len()))
            .min(self.line_count() - 1)
    }

    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.rope.line_to_byte(line);
        let end = self.rope.line_to_byte(line + 1) - usize::from(line < self.lines.len());
        start..end
    }

    pub fn blocks(&self, lines: Range<usize>) -> Vec<Block> {
        let start = self.rope.line_to_byte(lines.start);
        let mut offset = start;
        let mut attrs = self.lines.focus();
        self.rope
            .lines_at(lines.start)
            .take(lines.len())
            .zip(lines)
            .map(|(text, line)| {
                let start = offset;
                offset += text.len_bytes();
                let attrs = attrs.get(line);
                Block {
                    start,
                    end: offset - usize::from(attrs.is_some()),
                    attrs: attrs
                        .map(|entry| entry.resolved.clone())
                        .unwrap_or_default(),
                    spans: Vec::new(),
                }
            })
            .collect()
    }

    pub fn attrs(&self, line: usize) -> &BlockAttrs {
        static PLAIN: BlockAttrs = BlockAttrs {
            kind: crate::BlockKind::Paragraph,
            indent: 0,
            quote: false,
        };
        self.lines.get(line).map_or(&PLAIN, |entry| &entry.resolved)
    }

    pub fn is_char_boundary(&self, byte: usize) -> bool {
        byte <= self.len() && self.rope.char_to_byte(self.rope.byte_to_char(byte)) == byte
    }

    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    fn has_trailing_newline(&self) -> bool {
        self.rope
            .len_chars()
            .checked_sub(1)
            .map(|pos| self.rope.char(pos))
            == Some('\n')
    }

    pub fn edit_limit(&self) -> usize {
        self.len() - usize::from(self.has_trailing_newline())
    }

    pub fn before(&self, byte: usize) -> Option<char> {
        self.rope
            .byte_to_char(byte)
            .checked_sub(1)
            .map(|pos| self.rope.char(pos))
    }

    pub fn at(&self, byte: usize) -> Option<char> {
        self.rope.get_char(self.rope.byte_to_char(byte))
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }
}
