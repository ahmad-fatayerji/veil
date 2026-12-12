//! Formatting commands on Markdown source, mirroring the rich editor.
//! A port of `packages/editor/src/markdown-format.ts`; offsets are UTF-8
//! bytes.

use std::ops::Range;

/// A formatting command in the Markdown source view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownCommand {
    Bold,
    Italic,
    Strike,
    Code,
    BulletList,
    OrderedList,
    TaskList,
    Blockquote,
    CodeBlock,
    HorizontalRule,
    /// Level 0 removes the heading.
    Heading(u8),
}

/// Replace `range` with `insert`, then select `selection`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownEdit {
    pub range: Range<usize>,
    pub insert: String,
    pub selection: Range<usize>,
}

/// The edit a command makes to `text` with `start..end` selected.
pub fn format_markdown(
    text: &str,
    start: usize,
    end: usize,
    command: MarkdownCommand,
) -> MarkdownEdit {
    use MarkdownCommand as C;
    match command {
        C::Bold => wrap(text, start, end, "**"),
        C::Italic => wrap(text, start, end, "*"),
        C::Strike => wrap(text, start, end, "~~"),
        C::Code => wrap(text, start, end, "`"),
        C::CodeBlock => code_block(text, start, end),
        C::HorizontalRule => divider(text, start, end),
        C::BulletList => prefix_lines(text, start, end, Prefix::Bullet, 0),
        C::OrderedList => prefix_lines(text, start, end, Prefix::Ordered, 0),
        C::TaskList => prefix_lines(text, start, end, Prefix::Task, 0),
        C::Blockquote => prefix_lines(text, start, end, Prefix::Quote, 0),
        C::Heading(level) => prefix_lines(text, start, end, Prefix::Heading, level.min(6)),
    }
}

fn wrap(text: &str, start: usize, end: usize, marker: &str) -> MarkdownEdit {
    let size = marker.len();
    let selected = &text[start..end];
    let before = &text[..start];
    // `*` inside `**` is bold, not italic, so it must not be removed as an
    // italic marker.
    let bold_only = marker == "*" && before.ends_with("**") && !before.ends_with("***");
    if before.ends_with(marker) && text[end..].starts_with(marker) && !bold_only {
        return MarkdownEdit {
            range: start - size..end + size,
            insert: selected.to_owned(),
            selection: start - size..end - size,
        };
    }
    if selected.len() >= size * 2 && selected.starts_with(marker) && selected.ends_with(marker) {
        return MarkdownEdit {
            range: start..end,
            insert: selected[size..selected.len() - size].to_owned(),
            selection: start..end - size * 2,
        };
    }
    MarkdownEdit {
        range: start..end,
        insert: format!("{marker}{selected}{marker}"),
        selection: start + size..end + size,
    }
}

/// The whole lines the selection touches, without the final line break.
fn line_range(text: &str, start: usize, end: usize) -> Range<usize> {
    let from = text[..start].rfind('\n').map_or(0, |i| i + 1);
    // A selection ending at the start of a line does not include that line.
    let last = if end > start && text.as_bytes()[end - 1] == b'\n' {
        end - 1
    } else {
        end
    };
    let to = text[last..].find('\n').map_or(text.len(), |i| last + i);
    from..to
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Bullet,
    Ordered,
    Task,
    Quote,
    Heading,
}

const LISTS: [Prefix; 3] = [Prefix::Bullet, Prefix::Ordered, Prefix::Task];

/// The byte length of `kind`'s marker after `line`'s indentation, if the
/// line has one.
fn marker_len(line: &str, kind: Prefix) -> Option<usize> {
    let rest = line.trim_start();
    let b = rest.as_bytes();
    let bullet = matches!(b.first(), Some(b'-' | b'*' | b'+')) && b.get(1) == Some(&b' ');
    let checkbox = |at: usize| {
        b.get(at) == Some(&b'[')
            && matches!(b.get(at + 1), Some(b' ' | b'x' | b'X'))
            && b.get(at + 2) == Some(&b']')
            && b.get(at + 3) == Some(&b' ')
    };
    match kind {
        Prefix::Bullet => (bullet && !checkbox(2)).then_some(2),
        Prefix::Task => (bullet && checkbox(2)).then_some(6),
        Prefix::Ordered => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            (digits > 0
                && matches!(b.get(digits), Some(b'.' | b')'))
                && b.get(digits + 1) == Some(&b' '))
            .then_some(digits + 2)
        }
        Prefix::Quote => {
            (b.first() == Some(&b'>')).then(|| if b.get(1) == Some(&b' ') { 2 } else { 1 })
        }
        Prefix::Heading => {
            let hashes = b.iter().take_while(|&&c| c == b'#').count();
            ((1..=6).contains(&hashes) && b.get(hashes) == Some(&b' ')).then_some(hashes + 1)
        }
    }
}

/// `line` without `kind`'s marker (indentation kept).
fn strip(line: &str, kind: Prefix) -> String {
    let indent = line.len() - line.trim_start().len();
    match marker_len(line, kind) {
        Some(len) => format!("{}{}", &line[..indent], &line[indent + len..]),
        None => line.to_owned(),
    }
}

fn prefix_lines(text: &str, start: usize, end: usize, kind: Prefix, level: u8) -> MarkdownEdit {
    let range = line_range(text, start, end);
    let from = range.start;
    let lines: Vec<&str> = text[range.clone()].split('\n').collect();
    let filled: Vec<&&str> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
    let remove = kind != Prefix::Heading
        && !filled.is_empty()
        && filled.iter().all(|l| marker_len(l, kind).is_some());
    // Lists replace one another, and a heading replaces any heading level.
    let replaced: &[Prefix] = if LISTS.contains(&kind) {
        &LISTS
    } else {
        &[kind]
    };
    let mut number = 0;
    let next: Vec<String> = lines
        .iter()
        .map(|&line| {
            if line.trim().is_empty() {
                return line.to_owned();
            }
            if remove {
                return strip(line, kind);
            }
            let bare = replaced
                .iter()
                .fold(line.to_owned(), |bare, &k| strip(&bare, k));
            let indent = bare.len() - bare.trim_start().len();
            let prefix = match kind {
                Prefix::Bullet => "- ".to_owned(),
                Prefix::Ordered => {
                    number += 1;
                    format!("{number}. ")
                }
                Prefix::Task => "- [ ] ".to_owned(),
                Prefix::Quote => "> ".to_owned(),
                Prefix::Heading if level > 0 => format!("{} ", "#".repeat(level as usize)),
                Prefix::Heading => String::new(),
            };
            format!("{}{prefix}{}", &bare[..indent], &bare[indent..])
        })
        .collect();
    let insert = next.join("\n");
    // A caret in one line follows its text; a multi-line selection keeps
    // the whole block.
    let selection = if start == end && lines.len() == 1 {
        let at = (start as isize + next[0].len() as isize - lines[0].len() as isize)
            .max(from as isize) as usize;
        at..at
    } else {
        from..from + insert.len()
    };
    MarkdownEdit {
        range,
        insert,
        selection,
    }
}

fn code_block(text: &str, start: usize, end: usize) -> MarkdownEdit {
    let range = line_range(text, start, end);
    let from = range.start;
    let block = &text[range.clone()];
    let inner = block.strip_prefix("```").and_then(|rest| {
        let body = &rest[rest.find('\n')? + 1..];
        body.strip_suffix("\n```")
    });
    if let Some(inner) = inner {
        return MarkdownEdit {
            range,
            insert: inner.to_owned(),
            selection: from..from + inner.len(),
        };
    }
    MarkdownEdit {
        range,
        insert: format!("```\n{block}\n```"),
        selection: from + 4..from + 4 + block.len(),
    }
}

fn divider(text: &str, start: usize, end: usize) -> MarkdownEdit {
    let to = line_range(text, start, end).end;
    let insert = format!("{}---\n\n", if to > 0 { "\n\n" } else { "" });
    let at = to + insert.len();
    MarkdownEdit {
        range: to..to,
        insert,
        selection: at..at,
    }
}

#[cfg(test)]
mod tests {
    use super::{format_markdown, MarkdownCommand as C};

    /// Applies a command to text where `[` and `]` mark the selection and
    /// returns the same notation.
    fn run(marked: &str, command: C) -> String {
        let start = marked.find('[').unwrap();
        let end = marked.find(']').unwrap() - 1;
        let text = marked.replacen('[', "", 1).replacen(']', "", 1);
        let edit = format_markdown(&text, start, end, command);
        let next = format!(
            "{}{}{}",
            &text[..edit.range.start],
            edit.insert,
            &text[edit.range.end..]
        );
        let (from, to) = (edit.selection.start, edit.selection.end);
        format!("{}[{}]{}", &next[..from], &next[from..to], &next[to..])
    }

    #[test]
    fn wraps_and_unwraps_inline_marks() {
        assert_eq!(run("a [word] b", C::Bold), "a **[word]** b");
        assert_eq!(run("a **[word]** b", C::Bold), "a [word] b");
        assert_eq!(run("a [**word**] b", C::Bold), "a [word] b");
        assert_eq!(run("a [word] b", C::Italic), "a *[word]* b");
        assert_eq!(run("a *[word]* b", C::Italic), "a [word] b");
        // Italic inside bold adds a mark instead of removing a bold asterisk.
        assert_eq!(run("**[word]**", C::Italic), "***[word]***");
        assert_eq!(run("[x]", C::Strike), "~~[x]~~");
        assert_eq!(run("[]", C::Code), "`[]`");
    }

    #[test]
    fn toggles_list_quote_and_heading_prefixes() {
        assert_eq!(run("[one\ntwo]", C::BulletList), "[- one\n- two]");
        assert_eq!(run("[- one\n- two]", C::BulletList), "[one\ntwo]");
        assert_eq!(run("[- one\n- two]", C::OrderedList), "[1. one\n2. two]");
        // Switching list types keeps indentation and replaces the checkbox.
        assert_eq!(
            format_markdown("  - [x] done", 12, 12, C::BulletList).insert,
            "  - done"
        );
        assert_eq!(run("note[]", C::TaskList), "- [ ] note[]");
        assert_eq!(run("quote[]", C::Blockquote), "> quote[]");
        assert_eq!(run("## Title[]", C::Heading(3)), "### Title[]");
        assert_eq!(run("## Title[]", C::Heading(0)), "Title[]");
    }

    #[test]
    fn fences_code_blocks_and_inserts_dividers() {
        assert_eq!(run("[code]", C::CodeBlock), "```\n[code]\n```");
        assert_eq!(run("[```\ncode\n```]", C::CodeBlock), "[code]");
        assert_eq!(run("text[]", C::HorizontalRule), "text\n\n---\n\n[]");
    }

    #[test]
    fn non_ascii_offsets_are_bytes() {
        assert_eq!(run("é [mot] ü", C::Bold), "é **[mot]** ü");
        let edit = format_markdown("- [x] fait", 10, 10, C::BulletList);
        assert_eq!((edit.insert.as_str(), edit.selection), ("- fait", 6..6));
    }
}
