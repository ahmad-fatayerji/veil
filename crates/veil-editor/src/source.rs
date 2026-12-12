//! Markdown source mode.
//!
//! The source is held in a "view" `VeilDoc` of plain paragraph lines, so
//! the editor's selection, motion, IME and clipboard code edit it
//! unchanged. Each local edit is applied to the real document with
//! `apply_markdown`; the source keeps the user's exact spelling until a
//! remote edit changes the serialization. Remote edits reach the view as an
//! import from a hidden mirror, so its cursors follow them and undo never
//! reverts them.

use std::{cell::OnceCell, sync::Arc, time::Duration};

use futures::{channel::mpsc, StreamExt};
use gpui::{Context, Task};
use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use veil_doc::{apply_markdown, save_markdown, Marks, UpdateSubscription, VeilDoc};
use veil_net::MarkdownCursor;

use crate::{
    commands::Command,
    editor::{Editor, EditorEvent},
    markdown_format::{format_markdown, MarkdownCommand},
    selection::Selection,
};

pub(crate) struct Source {
    /// Shares the view's history; remote edits are made here, then imported.
    mirror: VeilDoc,
    /// `save_markdown` of the real document when the source last matched it.
    last_synced: String,
    projection: OnceCell<Projection>,
    _rich_changes: UpdateSubscription,
    _rich_task: Task<()>,
}

/// Local Markdown can use different whitespace or delimiters. Match equal
/// UTF-8 spans once per edit, never while painting each individual caret.
struct Projection {
    digest: [u8; 32],
    // (local start, canonical start, length)
    spans: Vec<(usize, usize, usize)>,
}

impl Projection {
    fn new(local: &str, canonical: &str) -> Self {
        let digest = Sha256::digest(canonical.as_bytes()).into();
        let mut spans = Vec::new();
        if local == canonical {
            spans.push((0, 0, local.len()));
        } else {
            let diff = TextDiff::configure()
                .timeout(Duration::from_millis(8))
                .diff_chars(local, canonical);
            let (mut a, mut b) = (0, 0);
            for change in diff.iter_all_changes() {
                let n = change.value().len();
                match change.tag() {
                    ChangeTag::Delete => a += n,
                    ChangeTag::Insert => b += n,
                    ChangeTag::Equal => {
                        match spans.last_mut() {
                            Some((x, y, len)) if *x + *len == a && *y + *len == b => *len += n,
                            _ => spans.push((a, b, n)),
                        }
                        a += n;
                        b += n;
                    }
                }
            }
        }
        Self { digest, spans }
    }

    fn translate(&self, at: usize, outgoing: bool) -> Option<usize> {
        self.spans.iter().find_map(|&(a, b, len)| {
            let (from, to) = if outgoing { (a, b) } else { (b, a) };
            at.checked_sub(from)
                .filter(|&delta| delta <= len)
                .map(|delta| to + delta)
        })
    }
}

/// Writes `text` (which may hold line breaks) at `at`; returns its end.
fn write_text(doc: &VeilDoc, mut at: usize, text: &str) -> usize {
    // After the final line break, text ending in one is the same as a break
    // and the rest written just before it.
    if at >= doc.len() && at > 0 {
        if let Some(body) = text.strip_suffix('\n') {
            return write_text(doc, doc.len() - 1, &format!("\n{body}")) + 1;
        }
    }
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            at = doc.split_block(at).unwrap_or(at);
        }
        if !line.is_empty() && doc.insert(at, line, Marks::default()).is_ok() {
            at += line.len();
        }
    }
    at
}

/// Edits `doc`, whose text is `old`, into `new` by a character diff.
fn apply_diff(doc: &VeilDoc, old: &str, new: &str) {
    let diff = TextDiff::from_chars(old, new);
    let mut at = 0;
    let mut deleting = 0;
    let mut inserting = String::new();
    let flush = |at: &mut usize, deleting: &mut usize, inserting: &mut String| {
        if *deleting > 0 {
            let _ = doc.delete(*at..*at + *deleting);
            *deleting = 0;
        }
        if !inserting.is_empty() {
            *at = write_text(doc, *at, inserting);
            inserting.clear();
        }
    };
    for change in diff.iter_all_changes() {
        let value = change.value();
        match change.tag() {
            ChangeTag::Equal => {
                flush(&mut at, &mut deleting, &mut inserting);
                at += value.len();
            }
            ChangeTag::Delete => deleting += value.len(),
            ChangeTag::Insert => inserting.push_str(value),
        }
    }
    flush(&mut at, &mut deleting, &mut inserting);
}

/// The source text of a view doc (its body without the final line break,
/// plus one, as `save_markdown` writes it).
fn text_of(view: &VeilDoc) -> String {
    view.text()
}

fn markdown_command(command: &Command) -> Option<MarkdownCommand> {
    use veil_doc::{BlockKind as K, Mark};
    Some(match command {
        Command::ToggleMark(Mark::Bold) => MarkdownCommand::Bold,
        Command::ToggleMark(Mark::Italic) => MarkdownCommand::Italic,
        Command::ToggleMark(Mark::Strike) => MarkdownCommand::Strike,
        Command::ToggleMark(Mark::Code) => MarkdownCommand::Code,
        Command::SetBlock(K::Bullet) => MarkdownCommand::BulletList,
        Command::SetBlock(K::Ordered) => MarkdownCommand::OrderedList,
        Command::SetBlock(K::Task { .. }) => MarkdownCommand::TaskList,
        Command::SetBlock(K::CodeBlock { .. }) => MarkdownCommand::CodeBlock,
        Command::SetBlock(K::Heading(level)) => MarkdownCommand::Heading(*level),
        Command::SetBlock(K::Paragraph) => MarkdownCommand::Heading(0),
        Command::ToggleQuote => MarkdownCommand::Blockquote,
        Command::InsertRule => MarkdownCommand::HorizontalRule,
        _ => return None,
    })
}

impl Editor {
    fn projection(&self) -> Option<&Projection> {
        let source = self.source.as_ref()?;
        Some(
            source
                .projection
                .get_or_init(|| Projection::new(&self.doc.text(), &source.last_synced)),
        )
    }

    pub fn markdown_cursor(&self) -> Option<MarkdownCursor> {
        let map = self.projection()?;
        let selection = self.selection();
        Some(MarkdownCursor {
            digest: map.digest,
            anchor: map.translate(selection.anchor, true)?.try_into().ok()?,
            head: map.translate(selection.head, true)?.try_into().ok()?,
        })
    }

    pub(crate) fn resolve_markdown(&self, cursor: &MarkdownCursor) -> Option<(usize, usize)> {
        let map = self.projection()?;
        if cursor.digest != map.digest {
            return None;
        }
        let resolve = |offset: u32| {
            let local = map.translate(offset as usize, false)?;
            (local < self.doc.len() && self.doc.is_char_boundary(local)).then_some(local)
        };
        Some((resolve(cursor.anchor)?, resolve(cursor.head)?))
    }

    /// The Markdown source, in Markdown mode.
    pub fn source_text(&self) -> Option<String> {
        self.source.as_ref().map(|_| text_of(&self.doc))
    }

    pub(crate) fn enter_source(&mut self, cx: &mut Context<Self>) {
        let source = save_markdown(&self.rich);
        let mirror = VeilDoc::new();
        write_text(&mirror, 0, source.strip_suffix('\n').unwrap_or(&source));
        let view = Arc::new(VeilDoc::new());
        // Imported, so undo cannot remove the source itself.
        let _ = view.import(&mirror.export_snapshot());

        let (changed, mut changes) = mpsc::unbounded::<()>();
        let rich_changes = self.rich.observe_changes(move |_| {
            let _ = changed.unbounded_send(());
        });
        let rich_task = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                while changes.try_recv().is_ok() {}
                if this.update(cx, |e, cx| e.sync_from_rich(cx)).is_err() {
                    break;
                }
            }
        });
        self.source = Some(Source {
            mirror,
            last_synced: source,
            projection: OnceCell::new(),
            _rich_changes: rich_changes,
            _rich_task: rich_task,
        });
        self.switch_doc(view, cx);
    }

    pub(crate) fn leave_source(&mut self, cx: &mut Context<Self>) {
        self.source = None;
        let rich = self.rich.clone();
        self.switch_doc(rich, cx);
    }

    /// Applies a local source edit to the real document.
    pub(crate) fn sync_to_rich(&mut self) {
        let Some(source) = &mut self.source else {
            return;
        };
        apply_markdown(&self.rich, &text_of(&self.doc));
        source.last_synced = save_markdown(&self.rich);
        source.projection.take();
    }

    /// Brings a remote change of the real document into the source.
    fn sync_from_rich(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &mut self.source else {
            return;
        };
        let now = save_markdown(&self.rich);
        if now == source.last_synced {
            return;
        }
        let mirror = &source.mirror;
        // Catch the mirror up with local edits, then diff it to the new text.
        if let Ok(update) = self.doc.export_since(&mirror.version()) {
            let _ = mirror.import(&update);
        }
        apply_diff(mirror, &text_of(mirror), &now);
        if let Ok(update) = mirror.export_since(&self.doc.version()) {
            let _ = self.doc.import(&update);
        }
        source.last_synced = now;
        source.projection.take();
        cx.emit(EditorEvent::ViewChanged);
        cx.notify();
    }

    /// Runs a formatting command as a Markdown edit. Returns `false` for
    /// commands without one (undo and redo run as usual).
    pub(crate) fn run_in_source(&mut self, command: &Command, cx: &mut Context<Self>) -> bool {
        if self.source.is_none() {
            return false;
        }
        let Some(command) = markdown_command(command) else {
            return matches!(command, Command::Indent | Command::Outdent);
        };
        let text = text_of(&self.doc);
        let body = text.strip_suffix('\n').unwrap_or(&text);
        let range = self.selection().range();
        let edit = format_markdown(
            body,
            range.start.min(body.len()),
            range.end.min(body.len()),
            command,
        );
        self.doc.stop_capturing();
        if !edit.range.is_empty() {
            let _ = self.doc.delete(edit.range.clone());
        }
        write_text(&self.doc, edit.range.start, &edit.insert);
        self.doc.stop_capturing();
        self.select(
            Selection {
                anchor: edit.selection.start,
                head: edit.selection.end,
            },
            cx,
        );
        self.edited(false, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_edits_lines() {
        let doc = VeilDoc::new();
        write_text(&doc, 0, "one\ntwo\nthree");
        assert_eq!(doc.text(), "one\ntwo\nthree\n");
        apply_diff(&doc, &doc.text(), "one!\nthree\nfour\n");
        assert_eq!(doc.text(), "one!\nthree\nfour\n");
        assert_eq!(doc.line_count(), 3);
    }
}
