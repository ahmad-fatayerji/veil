//! Copy, cut and paste.
//!
//! Copy writes the selection as Markdown text, with the exact blocks as
//! clipboard metadata (a Veil fragment). Paste prefers the fragment; other
//! text is read as Markdown, one block per line outside code fences. Inside
//! a code block, paste is literal.

use std::ops::Range;

use gpui::{ClipboardItem, Context, Window};
use serde_json::{json, Value};
use veil_doc::{load_markdown, write_blocks, Block, BlockAttrs, BlockKind, Marks, Span, VeilDoc};

use crate::{actions::*, editor::Editor, selection::Selection};

/// Marks the metadata as a Veil fragment.
const FRAGMENT: &str = "application/x-veil-fragment";

/// The blocks covering `range`, cut to it.
pub(crate) fn fragment(doc: &VeilDoc, range: Range<usize>) -> Vec<Block> {
    let lines = doc.line_of(range.start)..doc.line_of(range.end) + 1;
    doc.blocks(lines)
        .into_iter()
        .map(|block| {
            let mut spans = Vec::new();
            let mut at = block.start;
            for span in block.spans {
                let end = at + span.text.len();
                let (from, to) = (range.start.max(at), range.end.min(end));
                if from < to {
                    spans.push(Span {
                        text: span.text[from - at..to - at].to_owned(),
                        marks: span.marks,
                    });
                }
                at = end;
            }
            Block {
                attrs: block.attrs,
                spans,
                start: 0,
                end: 0,
            }
        })
        .collect()
}

fn kind_json(kind: &BlockKind) -> Value {
    match kind {
        BlockKind::Paragraph => json!({ "type": "paragraph" }),
        BlockKind::Heading(level) => json!({ "type": "heading", "level": level }),
        BlockKind::Bullet => json!({ "type": "bullet" }),
        BlockKind::Ordered => json!({ "type": "ordered" }),
        BlockKind::Task { checked } => json!({ "type": "task", "checked": checked }),
        BlockKind::CodeBlock { language } => json!({ "type": "code", "language": language }),
        BlockKind::Rule => json!({ "type": "rule" }),
    }
}

fn kind_from(v: &Value) -> Option<BlockKind> {
    Some(match v.get("type")?.as_str()? {
        "paragraph" => BlockKind::Paragraph,
        "heading" => BlockKind::Heading(v.get("level")?.as_u64()?.clamp(1, 6) as u8),
        "bullet" => BlockKind::Bullet,
        "ordered" => BlockKind::Ordered,
        "task" => BlockKind::Task {
            checked: v.get("checked")?.as_bool()?,
        },
        "code" => BlockKind::CodeBlock {
            language: v.get("language")?.as_str()?.to_owned(),
        },
        "rule" => BlockKind::Rule,
        _ => return None,
    })
}

pub(crate) fn encode(blocks: &[Block]) -> String {
    let blocks: Vec<Value> = blocks
        .iter()
        .map(|b| {
            let spans: Vec<Value> = b
                .spans
                .iter()
                .map(|s| {
                    let m = s.marks;
                    json!({ "text": s.text, "bold": m.bold, "italic": m.italic,
                            "strike": m.strike, "code": m.code })
                })
                .collect();
            json!({ "kind": kind_json(&b.attrs.kind), "indent": b.attrs.indent,
                    "quote": b.attrs.quote, "spans": spans })
        })
        .collect();
    json!({ "format": FRAGMENT, "blocks": blocks }).to_string()
}

pub(crate) fn decode(metadata: &str) -> Option<Vec<Block>> {
    let v: Value = serde_json::from_str(metadata).ok()?;
    if v.get("format")?.as_str()? != FRAGMENT {
        return None;
    }
    let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    v.get("blocks")?
        .as_array()?
        .iter()
        .map(|b| {
            let spans = b
                .get("spans")?
                .as_array()?
                .iter()
                .map(|s| {
                    Some(Span {
                        // Lines are blocks: no line break inside one.
                        text: s.get("text")?.as_str()?.replace(['\n', '\r'], ""),
                        marks: Marks {
                            bold: flag(s, "bold"),
                            italic: flag(s, "italic"),
                            strike: flag(s, "strike"),
                            code: flag(s, "code"),
                        },
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Block {
                attrs: BlockAttrs {
                    kind: kind_from(b.get("kind")?)?,
                    indent: b.get("indent")?.as_u64()?.min(8) as u8,
                    quote: flag(b, "quote"),
                },
                spans,
                start: 0,
                end: 0,
            })
        })
        .collect()
}

/// Plain or Markdown text as blocks. A single line break outside a code
/// fence separates blocks, as pasted plain text expects.
pub(crate) fn parse_text(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut source = String::new();
    let mut fenced = false;
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        let fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        if !source.is_empty() {
            source.push_str(if fenced { "\n" } else { "\n\n" });
        }
        if fence {
            fenced = !fenced;
        }
        source.push_str(line);
    }
    let scratch = VeilDoc::new();
    // An empty file name: a title can only come from a leading H1.
    load_markdown(&scratch, &source, "");
    let mut blocks = scratch.snapshot();
    let title = scratch.title();
    if !title.is_empty() {
        blocks.insert(
            0,
            Block {
                attrs: BlockAttrs {
                    kind: BlockKind::Heading(1),
                    ..Default::default()
                },
                spans: vec![Span {
                    text: title,
                    marks: Marks::default(),
                }],
                start: 0,
                end: 0,
            },
        );
    }
    blocks
}

/// Gives the line holding `at` the attributes `want`.
fn set_attrs(doc: &VeilDoc, at: usize, want: &BlockAttrs) {
    let have = doc.block_at(at).1.attrs;
    let line = at..at;
    if have.kind != want.kind {
        let same_variant = std::mem::discriminant(&have.kind) == std::mem::discriminant(&want.kind);
        match (&have.kind, &want.kind) {
            (BlockKind::Task { .. }, BlockKind::Task { .. }) => {
                let _ = doc.toggle_task(at);
            }
            (_, BlockKind::Paragraph) => {
                // Setting a line's own kind turns it off.
                let _ = doc.set_block_kind(line.clone(), have.kind.clone());
            }
            _ => {
                if same_variant {
                    let _ = doc.set_block_kind(line.clone(), have.kind.clone());
                }
                let _ = doc.set_block_kind(line.clone(), want.kind.clone());
                if doc.block_at(at).1.attrs.kind != want.kind
                    && matches!(want.kind, BlockKind::Task { .. })
                {
                    let _ = doc.toggle_task(at);
                }
            }
        }
    }
    let indent = doc.block_at(at).1.attrs.indent;
    if indent != want.indent {
        let _ = doc.indent(line.clone(), want.indent as i8 - indent as i8);
    }
    if have.quote != want.quote {
        let _ = doc.toggle_quote(line);
    }
}

fn insert_spans(doc: &VeilDoc, mut at: usize, spans: &[Span]) -> usize {
    for span in spans {
        if !span.text.is_empty() && doc.insert(at, &span.text, span.marks).is_ok() {
            at += span.text.len();
        }
    }
    at
}

impl Editor {
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        let range = self.selection().range();
        if range.is_empty() {
            return false;
        }
        if self.source.is_some() {
            let text = self.doc.text();
            let end = range.end.min(text.len());
            cx.write_to_clipboard(ClipboardItem::new_string(text[range.start..end].to_owned()));
            return true;
        }
        let blocks = fragment(&self.doc, range);
        let item =
            ClipboardItem::new_string_with_metadata(write_blocks("", &blocks), encode(&blocks));
        cx.write_to_clipboard(item);
        true
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        self.cut_selection(cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(cx);
    }

    /// Copies the selection, as Ctrl+C does (for the context menu).
    pub fn copy_to_clipboard(&mut self, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    /// Cuts the selection, as Ctrl+X does.
    pub fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            let range = self.selection().range();
            let _ = self.doc.delete(range.clone());
            self.select(Selection::caret(range.start), cx);
            self.edited(true, cx);
        }
    }

    /// Pastes the clipboard at the selection, as Ctrl+V does.
    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let fragment = item.metadata().and_then(|m| decode(m));
        self.paste_content(&text, fragment, cx);
    }

    pub(crate) fn paste_content(
        &mut self,
        text: &str,
        fragment: Option<Vec<Block>>,
        cx: &mut Context<Self>,
    ) {
        let doc = self.doc.clone();
        doc.stop_capturing();
        let range = self.selection().range();
        if !range.is_empty() {
            let _ = doc.delete(range.clone());
        }
        let mut at = range.start;
        let (_, line) = doc.block_at(at);
        // An empty line takes the first pasted block's attributes.
        let empty_line = line.start == line.end;
        let in_code = matches!(line.attrs.kind, BlockKind::CodeBlock { .. });
        let fragment = if self.source.is_some() {
            None
        } else {
            fragment
        };
        if self.source.is_some() || (in_code && !(empty_line && fragment.is_some())) {
            // Literal lines; a Veil fragment gives its blocks' text.
            let raw = match &fragment {
                Some(blocks) => blocks
                    .iter()
                    .map(|b| b.spans.iter().map(|s| s.text.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => text.replace("\r\n", "\n").replace('\r', "\n"),
            };
            let marks = Marks::default();
            for (i, line) in raw.split('\n').enumerate() {
                if i > 0 {
                    at = doc.split_block(at).unwrap_or(at);
                }
                if !line.is_empty() && doc.insert(at, line, marks).is_ok() {
                    at += line.len();
                }
            }
        } else {
            let blocks = fragment.unwrap_or_else(|| parse_text(text));
            for (i, block) in blocks.iter().enumerate() {
                if i > 0 {
                    at = doc.split_block(at).unwrap_or(at);
                    set_attrs(&doc, at, &block.attrs);
                } else if empty_line {
                    set_attrs(&doc, at, &block.attrs);
                }
                at = insert_spans(&doc, at, &block.spans);
            }
        }
        doc.stop_capturing();
        self.select(Selection::caret(at), cx);
        self.edited(true, cx);
    }
}

macro_rules! clipboard_actions {
    ($($action:ident => $method:ident),* $(,)?) => {
        impl Editor {
            pub(crate) fn clipboard_listeners(div: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
                use gpui::InteractiveElement;
                div $(.on_action(cx.listener(Self::$method)))*
            }
        }
    };
}

clipboard_actions! { Copy => copy, Cut => cut, Paste => paste }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_json_round_trips() {
        let doc = VeilDoc::new();
        load_markdown(&doc, "- [x] **a** `b`\n\n```js\nc\n```\n", "t.md");
        let blocks = fragment(&doc, 0..doc.len());
        assert_eq!(decode(&encode(&blocks)), Some(blocks));
        assert_eq!(decode("{\"format\":\"other\"}"), None);
        assert_eq!(decode("not json"), None);
    }

    #[test]
    fn plain_lines_become_blocks_but_fences_stay_whole() {
        let blocks = parse_text("a\nb\n```\nx\ny\n```");
        let texts: Vec<String> = blocks
            .iter()
            .map(|b| b.spans.iter().map(|s| s.text.as_str()).collect())
            .collect();
        assert_eq!(texts, ["a", "b", "x", "y"]);
        assert!(matches!(blocks[2].attrs.kind, BlockKind::CodeBlock { .. }));
        assert!(matches!(blocks[3].attrs.kind, BlockKind::CodeBlock { .. }));
    }
}
