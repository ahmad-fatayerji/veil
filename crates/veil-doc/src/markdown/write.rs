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
    // The previous item wrote paragraph text.
    let mut prev_text = false;

    for block in items {
        let level = match prev_level {
            None => 0,
            Some(p) => usize::from(block.attrs.indent).min(p + 1),
        };
        let deeper = prev_level.is_some_and(|p| level > p);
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
        let empty = lines.iter().all(String::is_empty);
        let task = matches!(block.attrs.kind, BlockKind::Task { .. });
        if empty && !task && deeper && prev_text {
            // An empty item cannot interrupt a paragraph: right below the
            // parent's text it would be read as a setext underline or as
            // more text. A blank line ends the paragraph first.
            out.push(String::new());
        }
        prev_text = !empty;
        for (n, text) in lines.iter().enumerate() {
            if n > 0 {
                out.push(format!("{}{text}", " ".repeat(pad + width)));
            } else if text.is_empty() && !task {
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

#[derive(Clone)]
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
    toks.drain(..skip);

    // Dropping a mark can invalidate delimiters written before it, so
    // render again until a pass drops nothing (marks only ever shrink).
    let mut toks = shrink_marks(toks);
    loop {
        let mut w = Writer {
            mode,
            toks,
            lines: Vec::new(),
            cur: String::new(),
            open: Vec::new(),
            at_start: true,
            dropped: false,
        };
        w.emit();
        if !w.dropped {
            return w.lines;
        }
        // Runs whose marks became equal are one run again: two code spans
        // written side by side would merge their fences.
        toks = merge_equal(w.toks);
    }
}

fn push_text(toks: &mut Vec<Tok>, text: &str, marks: Marks) {
    if !text.is_empty() {
        toks.push(Tok::Text(text.to_owned(), marks));
    }
}

/// Delimiter marks, outermost first when freshly opened.
const BOLD: usize = 0;
const ITALIC: usize = 1;
const STRIKE: usize = 2;

/// Opening/closing text of each delimiter mark: the `*` form, then the `_`
/// form used when a mark opens right behind a `*` closer (which would
/// otherwise merge with it into one unparseable run).
const DELIMS: [[&str; 2]; 3] = [["**", "__"], ["*", "_"], ["~~", "~~"]];

fn get(m: &Marks, d: usize) -> bool {
    [m.bold, m.italic, m.strike][d]
}

fn set(m: &mut Marks, d: usize, on: bool) {
    match d {
        BOLD => m.bold = on,
        ITALIC => m.italic = on,
        _ => m.strike = on,
    }
}

fn wanted(m: &Marks) -> [bool; 3] {
    [m.bold, m.italic, m.strike]
}

/// Punctuation as CommonMark's flanking rules see it.
fn is_punct(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace()
}

fn first_char(tok: &Tok) -> Option<char> {
    match tok {
        Tok::Text(_, m) if m.code => Some('`'),
        Tok::Text(s, _) => s.chars().next(),
        Tok::Break => None,
    }
}

fn last_char(tok: &Tok) -> Option<char> {
    match tok {
        Tok::Text(_, m) if m.code => Some('`'),
        Tok::Text(s, _) => s.chars().next_back(),
        Tok::Break => None,
    }
}

/// Makes every delimited run (bold, italic, strike) one that Markdown can
/// open and close: whitespace at its edges, and punctuation at an edge that
/// touches an alphanumeric outside, is moved out of the delimiters (and a
/// code span in that position loses the mark), because such delimiters are
/// not flanking and would stay literal. Text is never changed, only which of
/// it is marked.
fn shrink_marks(mut toks: Vec<Tok>) -> Vec<Tok> {
    let has = |t: &Tok, d: usize| matches!(t, Tok::Text(_, m) if get(m, d));
    for d in [BOLD, ITALIC, STRIKE] {
        let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            if !has(&toks[i], d) {
                out.push(toks[i].clone());
                i += 1;
                continue;
            }
            let mut j = i;
            while j < toks.len() && has(&toks[j], d) {
                j += 1;
            }
            let mut prev = out.last().and_then(last_char);
            let mut next = toks.get(j).and_then(first_char);
            let mut run: Vec<Tok> = toks[i..j].to_vec();
            let mut lead: Vec<Tok> = Vec::new();
            let mut trail: Vec<Tok> = Vec::new();

            while let Some(Tok::Text(s, m)) = run.first() {
                let outside_alnum = prev.is_some_and(char::is_alphanumeric);
                if m.code {
                    if !outside_alnum {
                        break;
                    }
                    let Tok::Text(s, mut m) = run.remove(0) else {
                        break;
                    };
                    set(&mut m, d, false);
                    prev = Some('`');
                    lead.push(Tok::Text(s, m));
                    continue;
                }
                let Some(c) = s.chars().next() else { break };
                if !(c.is_whitespace() || (is_punct(c) && outside_alnum)) {
                    break;
                }
                let mut head = *m;
                set(&mut head, d, false);
                lead.push(Tok::Text(c.to_string(), head));
                prev = Some(c);
                let rest = s[c.len_utf8()..].to_owned();
                if rest.is_empty() {
                    run.remove(0);
                } else if let Some(Tok::Text(s, _)) = run.first_mut() {
                    *s = rest;
                }
            }
            while let Some(Tok::Text(s, m)) = run.last() {
                let outside_alnum = next.is_some_and(char::is_alphanumeric);
                if m.code {
                    if !outside_alnum {
                        break;
                    }
                    let Some(Tok::Text(s, mut m)) = run.pop() else {
                        break;
                    };
                    set(&mut m, d, false);
                    next = Some('`');
                    trail.push(Tok::Text(s, m));
                    continue;
                }
                let Some(c) = s.chars().next_back() else {
                    break;
                };
                if !(c.is_whitespace() || (is_punct(c) && outside_alnum)) {
                    break;
                }
                let mut tailm = *m;
                set(&mut tailm, d, false);
                trail.push(Tok::Text(c.to_string(), tailm));
                next = Some(c);
                let rest = s[..s.len() - c.len_utf8()].to_owned();
                if rest.is_empty() {
                    run.pop();
                } else if let Some(Tok::Text(s, _)) = run.last_mut() {
                    *s = rest;
                }
            }
            out.extend(lead);
            out.extend(run);
            out.extend(trail.into_iter().rev());
            i = j;
        }
        toks = out;
    }

    merge_equal(toks)
}

/// Joins neighbouring text tokens with the same marks.
fn merge_equal(toks: Vec<Tok>) -> Vec<Tok> {
    let mut merged: Vec<Tok> = Vec::with_capacity(toks.len());
    for tok in toks {
        if let (Some(Tok::Text(prev, pm)), Tok::Text(s, m)) = (merged.last_mut(), &tok) {
            if pm == m {
                prev.push_str(s);
                continue;
            }
        }
        merged.push(tok);
    }
    merged
}

enum Op {
    Close(usize),
    Open(usize),
}

/// What to emit to go from the open delimiters `stack` (outermost first) to
/// exactly the set `want`: close from the first one no longer wanted, reopen
/// those still wanted, then open the new ones in canonical order.
fn plan(stack: &[usize], want: [bool; 3]) -> Vec<Op> {
    let mut st = stack.to_vec();
    let mut ops = Vec::new();
    if let Some(p) = st.iter().position(|&d| !want[d]) {
        let reopen: Vec<usize> = st[p + 1..].iter().copied().filter(|&d| want[d]).collect();
        while st.len() > p {
            if let Some(d) = st.pop() {
                ops.push(Op::Close(d));
            }
        }
        for d in reopen {
            ops.push(Op::Open(d));
            st.push(d);
        }
    }
    for (d, &on) in want.iter().enumerate() {
        if on && !st.contains(&d) {
            ops.push(Op::Open(d));
            st.push(d);
        }
    }
    ops
}

fn apply(stack: &mut Vec<usize>, ops: &[Op]) {
    for op in ops {
        match op {
            Op::Close(_) => {
                stack.pop();
            }
            Op::Open(mark) => stack.push(*mark),
        }
    }
}

struct Writer {
    mode: Mode,
    toks: Vec<Tok>,
    lines: Vec<String>,
    cur: String,
    /// Open delimiters, outermost first, with their closing text.
    open: Vec<(usize, &'static str)>,
    /// Only whitespace so far on the current line.
    at_start: bool,
    /// A mark was dropped from some run during this pass.
    dropped: bool,
}

impl Writer {
    fn emit(&mut self) {
        for i in 0..self.toks.len() {
            match self.toks[i].clone() {
                Tok::Break => {
                    self.transition(i, [false; 3]);
                    self.cur.push_str("  ");
                    self.lines.push(std::mem::take(&mut self.cur));
                    self.at_start = true;
                }
                Tok::Text(text, marks) => {
                    self.transition(i, wanted(&marks));
                    if marks.code {
                        self.cur.push_str(&code_span(&text));
                        self.at_start = false;
                    } else {
                        self.escape(&text);
                    }
                }
            }
        }
        self.transition(self.toks.len(), [false; 3]);
        self.lines.push(std::mem::take(&mut self.cur));
    }

    /// Emits the delimiters that take the open set to `want` before token
    /// `at`. A mark whose delimiters could not be read back as such is
    /// dropped from its run instead (the text stays): see
    /// [`Self::closes_cleanly`] and [`Self::opens_cleanly`].
    fn transition(&mut self, at: usize, mut want: [bool; 3]) {
        let stack: Vec<usize> = self.open.iter().map(|o| o.0).collect();
        let ops = loop {
            let ops = plan(&stack, want);
            let mut after = stack.clone();
            apply(&mut after, &ops);
            let alt = self.forms(&ops);
            let bad = if !self.opens_cleanly(&ops) {
                Some(STRIKE)
            } else {
                ops.iter().zip(&alt).find_map(|(op, &alt)| match op {
                    Op::Open(mark)
                        if (*mark == STRIKE || alt)
                            && !self.closes_cleanly(at, *mark, after.clone()) =>
                    {
                        Some(*mark)
                    }
                    _ => None,
                })
            };
            let Some(mark) = bad else { break ops };
            want[mark] = false;
            self.dropped = true;
            for k in at..self.toks.len() {
                match &mut self.toks[k] {
                    Tok::Text(_, m) if get(m, mark) => set(m, mark, false),
                    _ => break,
                }
            }
        };
        let alt = self.forms(&ops);
        for (op, alt) in ops.iter().zip(alt) {
            match *op {
                Op::Close(_) => {
                    if let Some((_, close)) = self.open.pop() {
                        self.cur.push_str(close);
                    }
                }
                Op::Open(mark) => {
                    let text = DELIMS[mark][usize::from(alt)];
                    self.cur.push_str(text);
                    self.open.push((mark, text));
                    self.at_start = false;
                }
            }
        }
    }

    /// For each op, whether it opens with the `_` form: a bold/italic opener
    /// directly behind a closer ending in the same character would merge
    /// with it into one run that parses wrongly.
    fn forms(&self, ops: &[Op]) -> Vec<bool> {
        let mut closing: Vec<&str> = self.open.iter().map(|o| o.1).collect();
        let mut last: Option<char> = None;
        ops.iter()
            .map(|op| match *op {
                Op::Close(_) => {
                    last = closing.pop().and_then(|s| s.chars().next_back());
                    false
                }
                Op::Open(mark) => {
                    let alt = mark != STRIKE && last == DELIMS[mark][0].chars().next();
                    closing.push(DELIMS[mark][usize::from(alt)]);
                    last = None;
                    alt
                }
            })
            .collect()
    }

    /// An opening cluster of strike next to bold or italic delimiters, right
    /// after a letter, is not left-flanking (its first run is followed by
    /// punctuation) and would stay literal.
    fn opens_cleanly(&self, ops: &[Op]) -> bool {
        let only_opens = !ops.is_empty() && ops.iter().all(|o| matches!(o, Op::Open(_)));
        if !only_opens
            || !self
                .cur
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        {
            return true;
        }
        let marks: Vec<usize> = ops
            .iter()
            .filter_map(|o| match o {
                Op::Open(mark) => Some(*mark),
                Op::Close(_) => None,
            })
            .collect();
        !(marks.contains(&STRIKE) && marks.iter().any(|&m| m != STRIKE))
    }

    /// Whether the delimiter opened now for `mark` (token `at` on) can be
    /// read back at the transition that closes it. Two things prevent that:
    /// - a reopened bold/italic uses `_`, whose closer is intraword, hence
    ///   literal, when only a letter follows it;
    /// - a strike closed together with bold/italic delimiters, directly
    ///   before a letter, puts punctuation in front of the closing run.
    fn closes_cleanly(&self, at: usize, mark: usize, mut sim: Vec<usize>) -> bool {
        for k in at + 1..=self.toks.len() {
            let want = match self.toks.get(k) {
                Some(Tok::Text(_, m)) => wanted(m),
                _ => [false; 3],
            };
            let ops = plan(&sim, want);
            let Some(p) = ops
                .iter()
                .position(|op| matches!(op, Op::Close(d) if *d == mark))
            else {
                apply(&mut sim, &ops);
                continue;
            };
            let letter_follows = matches!(
                self.toks.get(k),
                Some(Tok::Text(s, m)) if !m.code && s.starts_with(char::is_alphanumeric)
            );
            if mark == STRIKE {
                let only_closes = ops.iter().all(|o| matches!(o, Op::Close(_)));
                let mixed = ops
                    .iter()
                    .any(|o| matches!(o, Op::Close(d) if *d != STRIKE));
                return !(only_closes && mixed && letter_follows);
            }
            return p + 1 < ops.len() || !letter_follows;
        }
        true
    }

    /// Appends plain text with Markdown syntax escaped.
    fn escape(&mut self, mut text: &str) {
        // Leading blanks would turn the line into code or a continuation.
        if self.at_start {
            for (blank, entity) in [(' ', "&#32;"), ('\t', "&#9;")] {
                if let Some(rest) = text.strip_prefix(blank) {
                    self.cur.push_str(entity);
                    self.at_start = false;
                    text = rest;
                    break;
                }
            }
        }
        let lead = text.len() - text.trim_start().len();
        let mut line_start: Option<usize> = None;
        if self.at_start && lead < text.len() {
            let rest = &text[lead..];
            let first = rest.chars().next().unwrap_or(' ');
            if matches!(first, '#' | '-' | '+' | '=') {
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
                // `|` too: lines joined by hard breaks could form a table.
                || matches!(c, '\\' | '*' | '_' | '`' | '~' | '[' | ']' | '<' | '>' | '|')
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
