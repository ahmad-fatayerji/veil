//! Markdown text to a block list.
//!
//! Veil's model is flat, so nesting is flattened (the spec's accepted
//! limitation): list depth becomes `indent`, a blockquote at any depth sets
//! `quote`, and content of a list item other than its first paragraph becomes
//! its own block one level deeper. Constructs the model cannot hold (links,
//! images, HTML, tables, reference definitions, headings deeper than 3) keep
//! their Markdown source as visible plain text.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::model::{Block, BlockAttrs, BlockKind, Marks, Span, HARD_BREAK, MAX_INDENT};

/// Parses `source` into the leading top-level H1 (the title; its plain text,
/// with escapes resolved) and the body blocks. A leading BOM is skipped and
/// `\r\n`/`\r` line endings are read as `\n`. Empty input yields no blocks.
/// `start`/`end` of the returned blocks are `0`.
pub(crate) fn parse_blocks(source: &str) -> (Option<String>, Vec<Block>) {
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut p = Parse::new(&source);
    let iter = Parser::new_ext(
        &source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
    .into_offset_iter();
    for (event, range) in iter {
        p.event(event, range);
    }
    p.uncovered_lines();
    (p.title, p.out.into_iter().map(|(_, b)| b).collect())
}

enum Ctx {
    Quote,
    List {
        ordered: bool,
    },
    Item {
        kind: BlockKind,
        /// Whether the item's own line has been written.
        emitted: bool,
        start: usize,
    },
}

/// The block being built.
struct Cur {
    attrs: BlockAttrs,
    spans: Vec<Span>,
    pos: usize,
    /// It is the line of the innermost list item (a task marker applies).
    own_item: bool,
}

/// How the current element is being read.
#[derive(PartialEq, Eq)]
enum Mode {
    Normal,
    /// Inside a code block: text is collected raw.
    Code,
    /// The leading H1, which becomes the title.
    Title,
}

struct Parse<'s> {
    src: &'s str,
    /// Finished blocks with the source offset they start at.
    out: Vec<(usize, Block)>,
    title: Option<String>,
    stack: Vec<Ctx>,
    cur: Option<Cur>,
    mode: Mode,
    code: String,
    /// Open bold, italic and strike tags.
    open: [u32; 3],
    /// Nesting depth of the tags being skipped (their source was emitted).
    skip: usize,
    /// Source bytes some content event spans (containers excluded).
    covered: Vec<bool>,
    quote_ranges: Vec<Range<usize>>,
    list_ranges: Vec<Range<usize>>,
}

impl<'s> Parse<'s> {
    fn new(src: &'s str) -> Self {
        Parse {
            src,
            out: Vec::new(),
            title: None,
            stack: Vec::new(),
            cur: None,
            mode: Mode::Normal,
            code: String::new(),
            open: [0; 3],
            skip: 0,
            covered: vec![false; src.len()],
            quote_ranges: Vec::new(),
            list_ranges: Vec::new(),
        }
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>) {
        let container = matches!(
            event,
            Event::Start(Tag::List(_) | Tag::Item | Tag::BlockQuote(_)) | Event::End(_)
        );
        if !container {
            if let Some(bytes) = self.covered.get_mut(range.clone()) {
                bytes.fill(true);
            }
        }
        if self.skip > 0 {
            match event {
                Event::Start(_) => self.skip += 1,
                Event::End(_) => self.skip -= 1,
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if self.mode == Mode::Code {
                    self.code.push_str(&text);
                } else {
                    self.text(&text, range.start, self.marks());
                }
            }
            Event::Code(text) => {
                let marks = Marks {
                    code: true,
                    ..self.marks()
                };
                self.text(&text, range.start, marks);
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                self.text(&text, range.start, self.marks())
            }
            Event::SoftBreak => self.text(" ", range.start, self.marks()),
            Event::HardBreak => self.text(&HARD_BREAK.to_string(), range.start, self.marks()),
            Event::Rule => {
                self.flush();
                self.begin(BlockKind::Rule, range.start, false);
                self.flush();
            }
            Event::TaskListMarker(checked) => {
                let kind = BlockKind::Task { checked };
                if let Some(Ctx::Item { kind: k, .. }) = self.stack.last_mut() {
                    *k = kind.clone();
                }
                if let Some(cur) = self.cur.as_mut().filter(|c| c.own_item) {
                    cur.attrs.kind = kind;
                }
            }
            // Not enabled; kept visible should that change.
            Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {
                self.raw_inline(range)
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.flush();
                self.begin(BlockKind::Paragraph, range.start, true);
            }
            Tag::Heading { level, .. } => {
                self.flush();
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => return self.raw_block(range),
                };
                // Only the very first thing in the file: even a reference
                // definition (which has no event) before it disqualifies it.
                let leading = self.stack.is_empty()
                    && self.out.is_empty()
                    && self.title.is_none()
                    && self.src[..range.start].trim().is_empty();
                if level == 1 && leading {
                    self.mode = Mode::Title;
                    self.cur = Some(Cur {
                        attrs: BlockAttrs::default(),
                        spans: Vec::new(),
                        pos: range.start,
                        own_item: false,
                    });
                } else {
                    self.begin(BlockKind::Heading(level), range.start, false);
                }
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.open_item_line();
                self.stack.push(Ctx::Quote);
                self.quote_ranges.push(range);
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.begin(BlockKind::CodeBlock { language }, range.start, false);
                self.mode = Mode::Code;
                self.code.clear();
            }
            Tag::HtmlBlock => {
                self.flush();
                self.begin(BlockKind::Paragraph, range.start, false);
            }
            Tag::List(first) => {
                self.flush();
                self.open_item_line();
                self.stack.push(Ctx::List {
                    ordered: first.is_some(),
                });
                self.list_ranges.push(range);
            }
            Tag::Item => {
                self.flush();
                let ordered = matches!(self.stack.last(), Some(Ctx::List { ordered: true }));
                self.stack.push(Ctx::Item {
                    kind: if ordered {
                        BlockKind::Ordered
                    } else {
                        BlockKind::Bullet
                    },
                    emitted: false,
                    start: range.start,
                });
            }
            Tag::Emphasis => self.open[1] += 1,
            Tag::Strong => self.open[0] += 1,
            Tag::Strikethrough => self.open[2] += 1,
            Tag::Table(_) => {
                self.flush();
                self.raw_block(range);
            }
            // Links, images and anything else: their source, as text.
            _ => self.raw_inline(range),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.flush(),
            TagEnd::HtmlBlock => {
                // The block's final line ending.
                if let Some(cur) = self.cur.as_mut() {
                    trim_trailing_breaks(&mut cur.spans);
                }
                self.flush();
            }
            TagEnd::Heading(_) => {
                if self.mode == Mode::Title {
                    self.mode = Mode::Normal;
                    let spans = self.cur.take().map(|c| c.spans).unwrap_or_default();
                    let title: String = spans.iter().map(|s| s.text.as_str()).collect();
                    self.title = Some(title.replace(HARD_BREAK, " "));
                } else {
                    self.flush();
                }
            }
            TagEnd::CodeBlock => {
                self.mode = Mode::Normal;
                let Some(cur) = self.cur.take() else { return };
                let code = std::mem::take(&mut self.code);
                let code = code.strip_suffix('\n').unwrap_or(&code);
                for line in code.split('\n') {
                    let mut spans = Vec::new();
                    push_span(&mut spans, line, Marks::default());
                    self.push(cur.pos, cur.attrs.clone(), spans);
                }
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) => {
                self.flush();
                self.stack.pop();
            }
            TagEnd::Item => {
                self.flush();
                self.open_item_line();
                self.stack.pop();
            }
            TagEnd::Emphasis => self.open[1] = self.open[1].saturating_sub(1),
            TagEnd::Strong => self.open[0] = self.open[0].saturating_sub(1),
            TagEnd::Strikethrough => self.open[2] = self.open[2].saturating_sub(1),
            _ => {}
        }
    }

    fn marks(&self) -> Marks {
        Marks {
            bold: self.open[0] > 0,
            italic: self.open[1] > 0,
            strike: self.open[2] > 0,
            code: false,
        }
    }

    fn quoted(ctx: &[Ctx]) -> bool {
        ctx.iter().any(|c| matches!(c, Ctx::Quote))
    }

    /// Indent of a block inside `ctx`: its number of lists, minus one for
    /// an item's own line, at most [`MAX_INDENT`].
    fn indent(ctx: &[Ctx], own_line: bool) -> u8 {
        let n = ctx.iter().filter(|c| matches!(c, Ctx::List { .. })).count();
        let n = if own_line { n.saturating_sub(1) } else { n };
        n.min(usize::from(MAX_INDENT)) as u8
    }

    /// Starts a block of `kind`. A paragraph directly inside a list item
    /// that has no line yet becomes that line, with the item's kind; any
    /// other block inside an item first gives the item an empty line of its
    /// own, then sits one level deeper.
    fn begin(&mut self, kind: BlockKind, pos: usize, paragraph: bool) {
        let own = paragraph && matches!(self.stack.last(), Some(Ctx::Item { emitted: false, .. }));
        let (attrs, own_item) = if own {
            let n = self.stack.len() - 1;
            let Some(Ctx::Item { kind, emitted, .. }) = self.stack.last_mut() else {
                return;
            };
            *emitted = true;
            let kind = kind.clone();
            let ctx = &self.stack[..n];
            let attrs = BlockAttrs {
                kind,
                indent: Self::indent(ctx, true),
                quote: Self::quoted(ctx),
            };
            (attrs, true)
        } else {
            self.open_item_line();
            let attrs = BlockAttrs {
                kind,
                indent: Self::indent(&self.stack, false),
                quote: Self::quoted(&self.stack),
            };
            (attrs, false)
        };
        self.cur = Some(Cur {
            attrs,
            spans: Vec::new(),
            pos,
            own_item,
        });
    }

    /// Writes the empty line of the nearest list item if it has none yet.
    fn open_item_line(&mut self) {
        let Some(i) = self
            .stack
            .iter()
            .rposition(|c| matches!(c, Ctx::Item { .. }))
        else {
            return;
        };
        let (ctx, rest) = self.stack.split_at_mut(i);
        let Some(Ctx::Item {
            kind,
            emitted,
            start,
        }) = rest.first_mut()
        else {
            return;
        };
        if *emitted {
            return;
        }
        *emitted = true;
        let attrs = BlockAttrs {
            kind: kind.clone(),
            indent: Self::indent(ctx, true),
            quote: Self::quoted(ctx),
        };
        let pos = *start;
        self.push(pos, attrs, Vec::new());
    }

    /// Appends inline text, opening a block (a tight list item's line) if
    /// none is open.
    fn text(&mut self, text: &str, pos: usize, marks: Marks) {
        if self.cur.is_none() {
            self.begin(BlockKind::Paragraph, pos, true);
        }
        if let Some(cur) = self.cur.as_mut() {
            push_span(&mut cur.spans, text, marks);
        }
    }

    /// The element's Markdown source as text; its events are skipped.
    fn raw_inline(&mut self, range: Range<usize>) {
        let raw = self.src[range.clone()].trim_end_matches('\n');
        let marks = self.marks();
        self.text(raw, range.start, marks);
        self.skip = 1;
    }

    /// A paragraph holding the element's Markdown source; its events are
    /// skipped.
    fn raw_block(&mut self, range: Range<usize>) {
        self.begin(BlockKind::Paragraph, range.start, false);
        let raw = self.src[range.clone()].trim_end();
        if let Some(cur) = self.cur.as_mut() {
            push_span(&mut cur.spans, raw, Marks::default());
        }
        self.flush();
        self.skip = 1;
    }

    fn flush(&mut self) {
        if let Some(cur) = self.cur.take() {
            self.push(cur.pos, cur.attrs, cur.spans);
        }
    }

    fn push(&mut self, pos: usize, attrs: BlockAttrs, spans: Vec<Span>) {
        self.out.push((
            pos,
            Block {
                attrs,
                spans,
                start: 0,
                end: 0,
            },
        ));
    }

    /// Source lines no content event spans hold only container syntax
    /// (`>`, list markers), or Markdown the parser consumed without an
    /// event: link reference definitions. What is left of such a line after
    /// its container syntax becomes a paragraph, in place, with its
    /// container's quote and depth. Linear apart from sorting the container
    /// ranges: the lines, the range boundaries and the blocks are each
    /// walked once, in source order.
    fn uncovered_lines(&mut self) {
        let src = self.src;
        let mut found: Vec<(usize, &str)> = Vec::new();
        let mut line_start = 0;
        for line in src.split_inclusive('\n') {
            let range = line_start..line_start + line.len();
            line_start = range.end;
            if self.covered[range.clone()].contains(&true) {
                continue;
            }
            let content = strip_container_syntax(line);
            if !content.is_empty() {
                let at = range.start + (content.as_ptr() as usize - line.as_ptr() as usize);
                found.push((at, content));
            }
        }
        if found.is_empty() {
            return;
        }

        // Range boundaries in source order: (offset, list delta, quote delta).
        // At equal offsets ends sort before starts (-1 < +1), matching
        // `Range::contains`.
        let mut bounds: Vec<(usize, i32, i32)> = Vec::new();
        for r in &self.list_ranges {
            bounds.push((r.start, 1, 0));
            bounds.push((r.end, -1, 0));
        }
        for r in &self.quote_ranges {
            bounds.push((r.start, 0, 1));
            bounds.push((r.end, 0, -1));
        }
        bounds.sort_unstable_by_key(|&(at, list, quote)| (at, list + quote));

        let mut out = Vec::with_capacity(self.out.len() + found.len());
        let mut blocks = std::mem::take(&mut self.out).into_iter().peekable();
        let mut bounds = bounds.into_iter().peekable();
        let (mut lists, mut quotes) = (0i32, 0i32);
        for (at, content) in found {
            while let Some(&(pos, list, quote)) = bounds.peek() {
                if pos > at {
                    break;
                }
                lists += list;
                quotes += quote;
                bounds.next();
            }
            while let Some(block) = blocks.next_if(|(pos, _)| *pos <= at) {
                out.push(block);
            }
            let depth = usize::try_from(lists).unwrap_or(0);
            let attrs = BlockAttrs {
                kind: BlockKind::Paragraph,
                indent: depth.min(usize::from(MAX_INDENT)) as u8,
                quote: quotes > 0,
            };
            let mut spans = Vec::new();
            push_span(&mut spans, content, Marks::default());
            let block = Block {
                attrs,
                spans,
                start: 0,
                end: 0,
            };
            out.push((at, block));
        }
        out.extend(blocks);
        self.out = out;
    }
}

/// `line` without leading blockquote and list item markers, and without
/// surrounding whitespace.
fn strip_container_syntax(mut line: &str) -> &str {
    loop {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix('>') {
            line = rest;
            continue;
        }
        let marker = if t.starts_with(['-', '*', '+']) {
            1
        } else {
            let digits = t.bytes().take_while(u8::is_ascii_digit).count();
            if (1..=9).contains(&digits) && t[digits..].starts_with(['.', ')']) {
                digits + 1
            } else {
                0
            }
        };
        let rest = &t[marker..];
        if marker > 0 && (rest.is_empty() || rest.starts_with(char::is_whitespace)) {
            line = rest;
            continue;
        }
        return t.trim_end();
    }
}

/// Appends `text` (line breaks read as hard breaks), merging with the last
/// span when the marks match.
fn push_span(spans: &mut Vec<Span>, text: &str, marks: Marks) {
    if text.is_empty() {
        return;
    }
    let text = text.replace('\n', &HARD_BREAK.to_string());
    match spans.last_mut() {
        Some(last) if last.marks == marks => last.text.push_str(&text),
        _ => spans.push(Span { text, marks }),
    }
}

/// Removes hard breaks at the end of a block.
fn trim_trailing_breaks(spans: &mut Vec<Span>) {
    while let Some(last) = spans.last_mut() {
        let kept = last.text.trim_end_matches(HARD_BREAK).len();
        last.text.truncate(kept);
        if !last.text.is_empty() {
            break;
        }
        spans.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::write_blocks;
    use proptest::prelude::*;

    /// Inline pieces before normalization.
    #[derive(Clone, Debug)]
    enum Piece {
        /// Unmarked text; written with a space on each side so marked
        /// neighbours never touch it.
        Plain(String),
        /// Adjacent alphanumeric words, each with non-empty marks. The
        /// equality property uses single words: next to differently marked
        /// words the writer deliberately drops marks it cannot write
        /// unambiguously.
        Marked(Vec<(String, Marks)>),
        Break,
    }

    const PLAIN: &[char] = &[
        'a', 'b', 'Z', 'é', '日', '1', '9', ' ', '\t', '*', '_', '`', '~', '[', ']', '<', '>',
        '\\', '#', '&', ';', '!', '-', '+', '=', '.', ')', '(', ':', '|', '"',
    ];
    const WORD: &[char] = &['a', 'b', 'é', '日', '1'];
    const CODE: &[char] = &['a', ' ', '`', '*', '\\', '<', '&', '\t', '#', '-'];

    fn text_of(chars: &'static [char], len: std::ops::Range<usize>) -> BoxedStrategy<String> {
        prop::collection::vec(prop::sample::select(chars), len)
            .prop_map(|v| v.into_iter().collect())
            .boxed()
    }

    fn marks_of(bits: u8) -> Marks {
        Marks {
            bold: bits & 1 != 0,
            italic: bits & 2 != 0,
            strike: bits & 4 != 0,
            code: bits & 8 != 0,
        }
    }

    /// Whether some mark has a gap inside a run of another mark that
    /// covers it (`***a*b*c***`): the accepted writer limitation R12, where
    /// delimiters may stay literal. Same check as the writer's own tests.
    fn has_gap_inside_run(bits: &[u8]) -> bool {
        let on = |k: usize, m: u8| bits[k] & (1 << m) != 0;
        let n = bits.len();
        (0..3u8).any(|m1| {
            (0..3u8).any(|m2| {
                m1 != m2
                    && (0..n).any(|i| {
                        (i + 1..n).any(|j| {
                            (j + 1..n).any(|k| {
                                (i..=k).all(|x| on(x, m1)) && on(i, m2) && !on(j, m2) && on(k, m2)
                            })
                        })
                    })
            })
        })
    }

    /// Pieces; marked groups hold up to `group` words.
    fn piece(group: usize) -> impl Strategy<Value = Piece> {
        let words = prop::collection::vec((text_of(WORD, 1..4), 1u8..16), 1..=group).prop_map(
            |mut words| {
                let bits: Vec<u8> = words.iter().map(|w| w.1).collect();
                if has_gap_inside_run(&bits) {
                    words.truncate(1);
                }
                Piece::Marked(
                    words
                        .into_iter()
                        .map(|(w, bits)| (w, marks_of(bits)))
                        .collect(),
                )
            },
        );
        prop_oneof![
            3 => text_of(PLAIN, 0..6).prop_map(Piece::Plain),
            3 => words,
            1 => Just(Piece::Break),
        ]
    }

    /// Spans the writer reproduces exactly: marked runs are separated from
    /// everything else by spaces; no whitespace before a hard break or at
    /// the end (Markdown drops it); no leading, trailing or repeated breaks.
    fn spans_of(pieces: &[Piece], breaks: bool) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            match p {
                Piece::Plain(t) => push_span(&mut spans, &format!(" {t} "), Marks::default()),
                Piece::Marked(words) => {
                    if i > 0 {
                        push_span(&mut spans, " ", Marks::default());
                    }
                    for (word, marks) in words {
                        // Code may hold any text; give it a backtick to fence.
                        let word = if marks.code {
                            format!("{word}`x")
                        } else {
                            word.clone()
                        };
                        push_span(&mut spans, &word, *marks);
                    }
                }
                Piece::Break if breaks => {
                    trim_end(&mut spans);
                    // Trimming removed any break before; text is left.
                    if !spans.is_empty() {
                        push_span(&mut spans, &HARD_BREAK.to_string(), Marks::default());
                    }
                }
                Piece::Break => {}
            }
        }
        // A break is only added after trimmed, non-empty text, so none
        // leads or repeats.
        trim_end(&mut spans);
        spans
    }

    /// Trims trailing whitespace and hard breaks.
    fn trim_end(spans: &mut Vec<Span>) {
        while let Some(last) = spans.last_mut() {
            if last.marks.code {
                // Code text is verbatim; only plain text is trimmed.
                return;
            }
            let kept = last
                .text
                .trim_end_matches(|c: char| c.is_whitespace() || c == HARD_BREAK)
                .len();
            last.text.truncate(kept);
            if !last.text.is_empty() {
                return;
            }
            spans.pop();
        }
    }

    #[derive(Clone, Debug)]
    struct Spec {
        kind: u8,
        indent: u8,
        quote: bool,
        pieces: Vec<Piece>,
        code: String,
    }

    fn spec(group: usize) -> impl Strategy<Value = Spec> {
        (
            0u8..10,
            0u8..4,
            prop::bool::weighted(0.25),
            prop::collection::vec(piece(group), 0..5),
            text_of(CODE, 0..5),
        )
            .prop_map(|(kind, indent, quote, pieces, code)| Spec {
                kind,
                indent,
                quote,
                pieces,
                code,
            })
    }

    /// Each character of a block with its marks.
    fn chars(block: &Block) -> Vec<(char, Marks)> {
        block
            .spans
            .iter()
            .flat_map(|s| s.text.chars().map(move |c| (c, s.marks)))
            .collect()
    }

    fn plain(text: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        push_span(&mut spans, text, Marks::default());
        spans
    }

    /// Turns specs into blocks within the writer's faithful subset.
    fn blocks_of(title: &str, specs: &[Spec]) -> Vec<Block> {
        let mut blocks: Vec<Block> = Vec::new();
        for s in specs {
            let kind = match s.kind {
                0 | 1 => BlockKind::Paragraph,
                2 => BlockKind::Heading(1 + s.indent % 3),
                3 => BlockKind::Bullet,
                4 => BlockKind::Ordered,
                5 => BlockKind::Task {
                    checked: s.indent % 2 == 0,
                },
                6 | 7 => BlockKind::CodeBlock {
                    language: ["", "rs", "ts"][usize::from(s.indent % 3)].to_owned(),
                },
                _ => BlockKind::Rule,
            };
            let is_list = matches!(
                kind,
                BlockKind::Bullet | BlockKind::Ordered | BlockKind::Task { .. }
            );
            // A list cannot start nested or skip a level.
            let indent = match blocks.last() {
                Some(prev)
                    if is_list
                        && prev.attrs.quote == s.quote
                        && matches!(
                            prev.attrs.kind,
                            BlockKind::Bullet | BlockKind::Ordered | BlockKind::Task { .. }
                        ) =>
                {
                    s.indent.min(prev.attrs.indent + 1)
                }
                _ => 0,
            };
            let mut spans = match kind {
                BlockKind::Rule => Vec::new(),
                BlockKind::CodeBlock { .. } => plain(&s.code),
                BlockKind::Heading(_) => spans_of(&s.pieces, false),
                _ => spans_of(&s.pieces, true),
            };
            // Blank paragraphs and headings are not written.
            if matches!(kind, BlockKind::Paragraph | BlockKind::Heading(_))
                && spans
                    .iter()
                    .all(|s| s.text.chars().all(|c| c.is_whitespace() || c == HARD_BREAK))
            {
                spans = plain("x");
            }
            blocks.push(Block {
                attrs: BlockAttrs {
                    kind,
                    indent,
                    quote: s.quote,
                },
                spans,
                start: 0,
                end: 0,
            });
        }
        // Without a title, a leading H1 would be read back as the title.
        if title.is_empty() {
            if let Some(first) = blocks.first_mut() {
                if first.attrs.kind == BlockKind::Heading(1) && !first.attrs.quote {
                    first.attrs.kind = BlockKind::Heading(2);
                }
            }
        }
        blocks
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 512,
            ..ProptestConfig::default()
        })]

        #[test]
        fn written_blocks_read_back_equal(
            title in text_of(PLAIN, 0..8),
            specs in prop::collection::vec(spec(1), 0..8),
        ) {
            let title = title.replace('\t', " ").trim().to_owned();
            let blocks = blocks_of(&title, &specs);
            let md = write_blocks(&title, &blocks);
            let (read_title, read) = parse_blocks(&md);
            let expected_title = (!title.is_empty()).then_some(title);
            prop_assert_eq!(read_title, expected_title, "{:?}", md);
            prop_assert_eq!(read, blocks, "{:?}", md);
        }

        /// With differently marked words touching, the writer may drop a
        /// mark (never add one) but keeps all text and block structure.
        #[test]
        fn adjacent_marks_only_shrink(
            title in text_of(PLAIN, 0..8),
            specs in prop::collection::vec(spec(4), 0..8),
        ) {
            let title = title.replace('\t', " ").trim().to_owned();
            let blocks = blocks_of(&title, &specs);
            let md = write_blocks(&title, &blocks);
            let (read_title, read) = parse_blocks(&md);
            let expected_title = (!title.is_empty()).then_some(title);
            prop_assert_eq!(read_title, expected_title, "{:?}", md);
            prop_assert_eq!(read.len(), blocks.len(), "{:?}", md);
            for (r, w) in read.iter().zip(&blocks) {
                prop_assert_eq!(&r.attrs, &w.attrs, "{:?}", md);
                let (rc, wc) = (chars(r), chars(w));
                let text = |c: &[(char, Marks)]| c.iter().map(|x| x.0).collect::<String>();
                prop_assert_eq!(text(&rc), text(&wc), "{:?}", md);
                for ((c, rm), (_, wm)) in rc.iter().zip(&wc) {
                    let subset = (!rm.bold || wm.bold)
                        && (!rm.italic || wm.italic)
                        && (!rm.strike || wm.strike)
                        && (!rm.code || wm.code);
                    prop_assert!(subset, "{:?}: {:?} read as {:?} in {:?}", c, wm, rm, md);
                }
            }
        }
    }
}
