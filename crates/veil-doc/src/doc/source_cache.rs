use super::*;
use crate::markdown::parse::parse_blocks;

pub(super) struct SourceCache {
    version: VersionVector,
    source: String,
    title: Option<String>,
    starts: Vec<usize>,
}

impl SourceCache {
    /// This cache maps isolated, single-source-line blocks to body lines.
    /// More general Markdown uses the full parser and line diff.
    fn new(
        source: &str,
        title: Option<&str>,
        lines: usize,
        version: VersionVector,
    ) -> Option<Self> {
        if source.bytes().any(|byte| {
            matches!(
                byte,
                b'\r' | b'\t' | b'[' | b']' | b'<' | b'>' | b'\\' | 96 | b'|' | b'~'
            )
        }) {
            return None;
        }
        let mut starts = Vec::new();
        let mut offset = 0;
        let mut previous_nonempty = false;
        for line in source.split_inclusive('\n') {
            if line.trim().is_empty() {
                previous_nonempty = false;
            } else {
                if previous_nonempty || line.starts_with(' ') {
                    return None;
                }
                starts.push(offset);
                previous_nonempty = true;
            }
            offset += line.len();
        }
        if starts.len() != lines + usize::from(title.is_some()) {
            return None;
        }
        Some(Self {
            version,
            source: source.to_owned(),
            title: title.map(str::to_owned),
            starts,
        })
    }
}

impl VeilDoc {
    pub(super) fn remember_source(&self, source: &str, title: Option<&str>, lines: usize) {
        *self
            .source_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            SourceCache::new(source, title, lines, self.doc.oplog_vv());
    }

    pub(super) fn begin_source_undo(&self, undo: &mut UndoManager) {
        let _ = undo.record_new_checkpoint();
        let _ = undo.group_start();
    }

    pub(super) fn finish_source_undo(&self, undo: &mut UndoManager) {
        self.doc
            .commit_with(CommitOptions::new().origin(LOCAL_ORIGIN));
        undo.group_end();
        let _ = undo.record_new_checkpoint();
        self.start_undo_step.store(true, Ordering::Relaxed);
    }

    /// An isolated edit to alphabetic text can reuse the previous parse
    /// after verifying the block in Loro and the isolated block's formatting.
    pub(crate) fn try_apply_source_edit(&self, source: &str) -> bool {
        let mut undo = self.lock();
        let mut cached = self
            .source_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(cache) = cached
            .as_mut()
            .filter(|cache| cache.version == self.doc.oplog_vv())
        else {
            return false;
        };
        let title = cache.title.as_deref().unwrap_or("");
        let old = &cache.source;
        if old == source {
            if title != self.title.to_string() {
                self.begin_source_undo(&mut undo);
                self.write_title(title);
                self.finish_source_undo(&mut undo);
                cache.version = self.doc.oplog_vv();
            }
            return true;
        }

        let prefix = old
            .bytes()
            .zip(source.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old.as_bytes()[prefix..]
            .iter()
            .rev()
            .zip(source.as_bytes()[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old_end = old.len() - suffix;
        let new_end = source.len() - suffix;
        let (Some(removed), Some(inserted)) =
            (old.get(prefix..old_end), source.get(prefix..new_end))
        else {
            return false;
        };
        if !removed
            .bytes()
            .chain(inserted.bytes())
            .all(|byte| byte.is_ascii_alphabetic())
        {
            return false;
        }

        let Some(source_line) = cache
            .starts
            .partition_point(|&at| at <= prefix)
            .checked_sub(1)
        else {
            return false;
        };
        let Some(body_line) = source_line.checked_sub(usize::from(cache.title.is_some())) else {
            return false;
        };
        let start = cache.starts[source_line];
        let old_line = old[start..].split('\n').next().unwrap_or_default();
        let line_end = start + old_line.len();
        if old_end > line_end || prefix <= start {
            return false;
        }
        let new_line_end = line_end - removed.len() + inserted.len();
        let new_line = &source[start..new_line_end];
        let (old_title, mut before) = parse_blocks(old_line);
        let (new_title, mut after) = parse_blocks(new_line);
        if old_title.is_some() || new_title.is_some() || before.len() != 1 || after.len() != 1 {
            return false;
        }
        let before = before.pop().unwrap();
        let after = after.pop().unwrap();
        let index = self.index();
        let Some(current) = self.read_blocks(&index, body_line..body_line + 1).pop() else {
            return false;
        };
        drop(index);
        if before.attrs != current.attrs
            || before.spans != current.spans
            || after.attrs != before.attrs
        {
            return false;
        }
        // Restrict the fast path to one existing text run. Comparing both
        // parsed runs also rules out changing a Markdown delimiter's meaning.
        if before.spans.len() != after.spans.len() {
            return false;
        }
        let mut offset = current.start;
        let mut edit = None;
        for (old_span, new_span) in before.spans.iter().zip(&after.spans) {
            if old_span != new_span {
                if edit.is_some() || old_span.marks != new_span.marks {
                    return false;
                }
                let span_prefix = old_span
                    .text
                    .bytes()
                    .zip(new_span.text.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                let Some(span_removed) =
                    old_span.text.get(span_prefix..span_prefix + removed.len())
                else {
                    return false;
                };
                let Some(span_inserted) =
                    new_span.text.get(span_prefix..span_prefix + inserted.len())
                else {
                    return false;
                };
                if span_removed != removed
                    || span_inserted != inserted
                    || old_span.text[span_prefix + removed.len()..]
                        != new_span.text[span_prefix + inserted.len()..]
                {
                    return false;
                }
                let at = offset + span_prefix;
                edit = Some((at, old_span.marks));
            }
            offset += old_span.text.len();
        }
        let Some((at, marks)) = edit else {
            return false;
        };
        if self
            .marked_foreign_ranges(at..at + removed.len())
            .map_or(true, |ranges| !ranges.is_empty())
        {
            return false;
        }

        self.begin_source_undo(&mut undo);
        if !removed.is_empty() {
            self.body
                .delete_utf8(at, removed.len())
                .expect("validated source edit");
        }
        self.insert_formatted(at, inserted, &marks.to_attrs())
            .expect("validated source edit");
        self.write_title(title);
        self.finish_source_undo(&mut undo);

        for next in &mut cache.starts[source_line + 1..] {
            *next = *next - removed.len() + inserted.len();
        }
        cache.source.replace_range(prefix..old_end, inserted);
        cache.version = self.doc.oplog_vv();
        true
    }
}
