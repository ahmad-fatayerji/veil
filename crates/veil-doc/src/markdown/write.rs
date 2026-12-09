//! Block list to Markdown text.

use crate::model::{Block, BlockKind, Marks, Span, HARD_BREAK, MAX_INDENT};

/// Serializes `title` and `blocks` (a [`VeilDoc::snapshot`], or any slice of
/// one) as Markdown.
///
/// [`VeilDoc::snapshot`]: crate::VeilDoc::snapshot
///
/// Blocks are separated by one blank line, except consecutive lines of one
/// list kind (tight) and consecutive code lines of one language (one fence).
/// Blank paragraphs and headings are dropped. Consecutive quoted blocks form
/// one quote. Content Markdown cannot hold is simplified: a hard break in a
/// heading becomes a space, repeated or leading/trailing hard breaks collapse
/// or vanish, and a list item deeper than one level below its predecessor
/// (or opening a list) is written one level below it (or at the top).
pub fn write_blocks(title: &str, blocks: &[Block]) -> String {
    let mut chunks: Vec<Vec<String>> = Vec::new();

    let title = title.replace(['\n', '\r', HARD_BREAK], " ");
    let title = title.trim();
    if !title.is_empty() {
        let span = Span {
            text: title.to_owned(),
            marks: Marks::default(),
        };
        chunks.push(vec![format!(
            "# {}",
            inline(&[span], Mode::Heading).concat()
        )]);
    }

    let kept: Vec<&Block> = blocks.iter().filter(|b| !is_blank(b)).collect();
    let mut i = 0;
    while i < kept.len() {
        let quote = kept[i].attrs.quote;
        let run = kept[i..]
            .iter()
            .take_while(|b| b.attrs.quote == quote)
            .count();
        let mut lines = write_run(&kept[i..i + run]);
        if quote {
            for line in &mut lines {
                *line = if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                };
            }
        }
        chunks.push(lines);
        i += run;
    }

    if chunks.is_empty() {
        return String::new();
    }
    let mut out = chunks
        .iter()
        .map(|c| c.join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    out.push('\n');
    out
}

/// Blank paragraphs and headings write nothing.
fn is_blank(block: &Block) -> bool {
    matches!(
        block.attrs.kind,
        BlockKind::Paragraph | BlockKind::Heading(_)
    ) && block
        .spans
        .iter()
        .all(|s| s.text.chars().all(|c| c.is_whitespace() || c == HARD_BREAK))
}

fn is_list(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Task { .. }
    )
}

/// Lines of consecutive blocks sharing one quote state, with `""` for each
/// blank separator.
fn write_run(blocks: &[&Block]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        let kind = &blocks[i].attrs.kind;
        let len = match kind {
            k if is_list(k) => blocks[i..].iter().take_while(|b| is_list(&b.attrs.kind)).count(),
            BlockKind::CodeBlock { language } => blocks[i..]
                .iter()
                .take_while(|b| {
                    matches!(&b.attrs.kind, BlockKind::CodeBlock { language: l } if l == language)
                })
                .count(),
            _ => 1,
        };
        let group = &blocks[i..i + len];
        if i > 0 {
            out.push(String::new());
        }
        match kind {
            k if is_list(k) => write_list(group, &mut out),
            BlockKind::CodeBlock { language } => write_code(language, group, &mut out),
            BlockKind::Rule => out.push("---".to_owned()),
            BlockKind::Heading(level) => {
                let text = inline(&blocks[i].spans, Mode::Heading).concat();
                out.push(format!(
                    "{} {text}",
                    "#".repeat(usize::from(*level.clamp(&1, &3)))
                ));
            }
            _ => out.extend(inline(&blocks[i].spans, Mode::Body)),
        }
        i += len;
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Bullet,
    Ordered,
    Task,
}

fn write_list(items: &[&Block], out: &mut Vec<String>) {
    const LEVELS: usize = MAX_INDENT as usize + 1;
    let mut numbers = [0usize; LEVELS];
    let mut widths = [0usize; LEVELS];
    let mut prev_level: Option<usize> = None;
    let mut root_family: Option<Family> = None;

    for block in items {
        let level = match prev_level {
            None => 0,
            Some(p) => usize::from(block.attrs.indent).min(p + 1),
        };
        prev_level = Some(level);
        let family = match block.attrs.kind {
            BlockKind::Ordered => Family::Ordered,
            BlockKind::Task { .. } => Family::Task,
            _ => Family::Bullet,
        };
        if level == 0 {
            // Different list kinds at the top are separate lists.
            if root_family.is_some_and(|f| f != family) {
                out.push(String::new());
            }
            root_family = Some(family);
        }
        numbers[level + 1..].fill(0);
        let (marker, width) = match block.attrs.kind {
            BlockKind::Ordered => {
                numbers[level] += 1;
                let m = format!("{}. ", numbers[level]);
                let w = m.len();
                (m, w)
            }
            BlockKind::Task { checked } => {
                numbers[level] = 0;
                (format!("- [{}] ", if checked { 'x' } else { ' ' }), 2)
            }
            _ => {
                numbers[level] = 0;
                ("- ".to_owned(), 2)
            }
        };
        widths[level] = width;
        let pad: usize = widths[..level].iter().sum();

        let lines = inline(&block.spans, Mode::Body);
        for (n, text) in lines.iter().enumerate() {
            if n > 0 {
                out.push(format!("{}{text}", " ".repeat(pad + width)));
            } else if text.is_empty() && !matches!(block.attrs.kind, BlockKind::Task { .. }) {
                out.push(format!("{}{}", " ".repeat(pad), marker.trim_end()));
            } else {
                out.push(format!("{}{marker}{text}", " ".repeat(pad)));
            }
        }
    }
}

fn write_code(language: &str, group: &[&Block], out: &mut Vec<String>) {
    let code: Vec<String> = group
        .iter()
        .flat_map(|b| {
            let text: String = b.spans.iter().map(|s| s.text.as_str()).collect();
            text.replace(HARD_BREAK, "\n")
                .split('\n')
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    let longest = code.iter().map(|l| longest_run(l, '`')).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let info: String = language
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '`')
        .collect();
    out.push(format!("{fence}{info}"));
    out.extend(code);
    out.push(fence);
}

fn longest_run(text: &str, ch: char) -> usize {
    let (mut best, mut cur) = (0, 0);
    for c in text.chars() {
        cur = if c == ch { cur + 1 } else { 0 };
        best = best.max(cur);
    }
    best
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Hard breaks start a new line.
    Body,
    /// Single line: hard breaks become spaces and every `#` is escaped.
    Heading,
}

enum Tok {
    Text(String, Marks),
    Break,
}

/// Inline Markdown of `spans`, one string per output line (hard breaks end a
/// line with two spaces).
fn inline(spans: &[Span], mode: Mode) -> Vec<String> {
    let mut toks: Vec<Tok> = Vec::new();
    for span in spans {
        if mode == Mode::Heading {
            push_text(&mut toks, &span.text.replace(HARD_BREAK, " "), span.marks);
            continue;
        }
        for (i, piece) in span.text.split(HARD_BREAK).enumerate() {
            if i > 0 && !matches!(toks.last(), Some(Tok::Break)) {
                toks.push(Tok::Break);
            }
            push_text(&mut toks, piece, span.marks);
        }
    }
    while matches!(toks.last(), Some(Tok::Break)) {
        toks.pop();
    }
    let skip = toks.iter().take_while(|t| matches!(t, Tok::Break)).count();

    let mut w = Writer {
        mode,
        lines: Vec::new(),
        cur: String::new(),
        open: Vec::new(),
        at_start: true,
    };
    for tok in &toks[skip..] {
        match tok {
            Tok::Text(text, marks) => w.text(text, *marks),
            Tok::Break => w.hard_break(),
        }
    }
    w.close_all();
    w.lines.push(w.cur);
    w.lines
}

/// Adds a text token. Whitespace at the edges of a delimited run is moved out
/// of the delimiters, which Markdown would not recognize otherwise.
fn push_text(toks: &mut Vec<Tok>, text: &str, marks: Marks) {
    if text.is_empty() {
        return;
    }
    let delimited = marks.bold || marks.italic || marks.strike;
    if marks.code || !delimited {
        toks.push(Tok::Text(text.to_owned(), marks));
        return;
    }
    let core = text.trim();
    if core.is_empty() {
        toks.push(Tok::Text(text.to_owned(), Marks::default()));
        return;
    }
    let lead = &text[..text.len() - text.trim_start().len()];
    let trail = &text[text.trim_end().len()..];
    for (part, m) in [
        (lead, Marks::default()),
        (core, marks),
        (trail, Marks::default()),
    ] {
        if !part.is_empty() {
            toks.push(Tok::Text(part.to_owned(), m));
        }
    }
}

/// Delimiters in canonical (outermost first) order.
const DELIMS: [&str; 3] = ["**", "*", "~~"];

struct Writer {
    mode: Mode,
    lines: Vec<String>,
    cur: String,
    /// Indices into [`DELIMS`] of the open delimiters, outermost first.
    open: Vec<usize>,
    /// Only whitespace so far on the current line.
    at_start: bool,
}

impl Writer {
    fn text(&mut self, text: &str, marks: Marks) {
        self.set_marks(marks);
        if marks.code {
            self.cur.push_str(&code_span(text));
            self.at_start = false;
        } else {
            self.escape(text);
        }
    }

    fn hard_break(&mut self) {
        self.close_all();
        self.cur.push_str("  ");
        self.lines.push(std::mem::take(&mut self.cur));
        self.at_start = true;
    }

    fn close_all(&mut self) {
        while let Some(d) = self.open.pop() {
            self.cur.push_str(DELIMS[d]);
        }
    }

    /// Closes and opens delimiters so exactly those of `marks` are open,
    /// keeping the ones that stay open where possible.
    fn set_marks(&mut self, marks: Marks) {
        let want = [marks.bold, marks.italic, marks.strike];
        if let Some(p) = self.open.iter().position(|&d| !want[d]) {
            let reopen: Vec<usize> = self.open[p + 1..]
                .iter()
                .copied()
                .filter(|&d| want[d])
                .collect();
            while self.open.len() > p {
                let d = self.open.pop().expect("length checked");
                self.cur.push_str(DELIMS[d]);
            }
            for d in reopen {
                self.open_delim(d);
            }
        }
        for (d, &on) in want.iter().enumerate() {
            if on && !self.open.contains(&d) {
                self.open_delim(d);
            }
        }
    }

    fn open_delim(&mut self, d: usize) {
        self.cur.push_str(DELIMS[d]);
        self.open.push(d);
        self.at_start = false;
    }

    /// Appends plain text with Markdown syntax escaped.
    fn escape(&mut self, text: &str) {
        let lead = text.len() - text.trim_start().len();
        let mut line_start: Option<usize> = None;
        if self.at_start && lead < text.len() {
            let rest = &text[lead..];
            let first = rest.chars().next().unwrap_or(' ');
            if matches!(first, '#' | '-' | '+') {
                line_start = Some(lead);
            } else if first.is_ascii_digit() {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                if digits <= 9 && matches!(rest[digits..].chars().next(), Some('.' | ')')) {
                    line_start = Some(lead + digits);
                }
            }
            self.at_start = false;
        }
        for (i, c) in text.char_indices() {
            let escape = line_start == Some(i)
                || matches!(c, '\\' | '*' | '_' | '`' | '~' | '[' | ']' | '<' | '>')
                || (c == '#' && self.mode == Mode::Heading)
                || (c == '&' && looks_like_entity(&text[i + 1..]));
            if escape {
                self.cur.push('\\');
            }
            self.cur.push(c);
        }
    }
}

/// Whether `rest` (the text after a `&`) starts like `name;` or `#123;`.
fn looks_like_entity(rest: &str) -> bool {
    let name = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '#')
        .count();
    name > 0 && rest[name..].starts_with(';')
}

/// A code span holding `text` verbatim: its fence is a backtick run no run
/// inside matches, padded when the content would otherwise be altered.
fn code_span(text: &str) -> String {
    let mut runs = Vec::new();
    let mut cur = 0;
    for c in text.chars().chain(std::iter::once(' ')) {
        if c == '`' {
            cur += 1;
        } else if cur > 0 {
            runs.push(cur);
            cur = 0;
        }
    }
    let n = (1..).find(|n| !runs.contains(n)).unwrap_or(1);
    let fence = "`".repeat(n);
    let pad = text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && !text.chars().all(|c| c == ' '));
    let space = if pad { " " } else { "" };
    format!("{fence}{space}{text}{space}{fence}")
}
