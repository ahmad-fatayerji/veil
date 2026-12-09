use veil_doc::{save_markdown, write_blocks, BlockKind, Marks, VeilDoc};

fn mk(bold: bool, italic: bool, strike: bool, code: bool) -> Marks {
    Marks {
        bold,
        italic,
        strike,
        code,
    }
}

/// One line to build: text pieces with marks, plus block attributes.
struct L {
    pieces: Vec<(&'static str, Marks)>,
    kind: BlockKind,
    indent: u8,
    quote: bool,
}

fn line(text: &'static str) -> L {
    L {
        pieces: vec![(text, Marks::default())],
        kind: BlockKind::Paragraph,
        indent: 0,
        quote: false,
    }
}

fn pieces(p: Vec<(&'static str, Marks)>) -> L {
    L {
        pieces: p,
        ..line("")
    }
}

impl L {
    fn kind(mut self, kind: BlockKind) -> L {
        self.kind = kind;
        self
    }
    fn indent(mut self, n: u8) -> L {
        self.indent = n;
        self
    }
    fn quote(mut self) -> L {
        self.quote = true;
        self
    }
}

/// Builds a document through the public editing operations.
fn build(title: &str, lines: Vec<L>) -> VeilDoc {
    let d = VeilDoc::new();
    d.set_title(title);
    let mut pos = 0;
    let mut starts = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        starts.push(pos);
        for (text, marks) in &l.pieces {
            d.insert(pos, text, *marks).unwrap();
            pos += text.len();
        }
        if i + 1 < lines.len() {
            pos = d.split_block(pos).unwrap();
        }
    }
    for (l, &s) in lines.iter().zip(&starts) {
        if l.kind != BlockKind::Paragraph {
            d.set_block_kind(s..s, l.kind.clone()).unwrap();
        }
        if l.indent > 0 {
            d.indent(s..s, l.indent as i8).unwrap();
        }
        if l.quote {
            d.toggle_quote(s..s).unwrap();
        }
    }
    d
}

fn md(lines: Vec<L>) -> String {
    save_markdown(&build("", lines))
}

fn ordered(text: &'static str) -> L {
    line(text).kind(BlockKind::Ordered)
}

fn bullet(text: &'static str) -> L {
    line(text).kind(BlockKind::Bullet)
}

#[test]
fn empty_doc_saves_empty() {
    assert_eq!(save_markdown(&VeilDoc::new()), "");
}

#[test]
fn title_only_and_empty_paragraphs() {
    assert_eq!(save_markdown(&build("Plan", vec![line("")])), "# Plan\n");
    assert_eq!(md(vec![line(""), line("a"), line(""), line("")]), "a\n");
}

#[test]
fn writes_every_block() {
    let d = build(
        "Plan",
        vec![
            line("Agenda").kind(BlockKind::Heading(2)),
            pieces(vec![
                ("Bold", mk(true, false, false, false)),
                (" and ", Marks::default()),
                ("italic", mk(false, true, false, false)),
                (", ", Marks::default()),
                ("strike", mk(false, false, true, false)),
                (", ", Marks::default()),
                ("inline", mk(false, false, false, true)),
                (".", Marks::default()),
            ]),
            bullet("Item"),
            bullet("Nested").indent(1),
            ordered("First"),
            ordered("Second"),
            line("Done").kind(BlockKind::Task { checked: true }),
            line("Follow up")
                .kind(BlockKind::Task { checked: false })
                .indent(1),
            line("Quoted").quote(),
            line("const value = \"<example>\";").kind(BlockKind::CodeBlock {
                language: "ts".into(),
            }),
            line("").kind(BlockKind::Rule),
            line("End").kind(BlockKind::Heading(3)),
        ],
    );
    assert_eq!(
        save_markdown(&d),
        "# Plan\n\n## Agenda\n\n**Bold** and *italic*, ~~strike~~, `inline`.\n\n- Item\n  - Nested\n\n1. First\n2. Second\n\n- [x] Done\n  - [ ] Follow up\n\n> Quoted\n\n```ts\nconst value = \"<example>\";\n```\n\n---\n\n### End\n"
    );
}

#[test]
fn escapes_literal_markdown_in_text() {
    assert_eq!(
        md(vec![line("A *literal* [title]")]),
        "A \\*literal\\* \\[title\\]\n"
    );
    assert_eq!(
        md(vec![line("a_b `c` ~d~ <e> \\f")]),
        "a\\_b \\`c\\` \\~d\\~ \\<e\\> \\\\f\n"
    );
}

#[test]
fn escapes_line_start_markers() {
    assert_eq!(md(vec![line("# not a heading")]), "\\# not a heading\n");
    assert_eq!(md(vec![line("- not a list")]), "\\- not a list\n");
    assert_eq!(md(vec![line("+ not a list")]), "\\+ not a list\n");
    assert_eq!(md(vec![line("1. not a list")]), "1\\. not a list\n");
    assert_eq!(md(vec![line("12) not a list")]), "12\\) not a list\n");
    // Only at the start of a line.
    assert_eq!(md(vec![line("a - b # c 1. d")]), "a - b # c 1. d\n");
    assert_eq!(md(vec![line("2024 was")]), "2024 was\n");
    // List item content starts a line too.
    assert_eq!(md(vec![bullet("- x")]), "- \\- x\n");
    assert_eq!(md(vec![line("&amp; and R&D")]), "\\&amp; and R&D\n");
}

#[test]
fn ordered_nested_under_ordered_uses_three_spaces() {
    assert_eq!(
        md(vec![ordered("a"), ordered("b").indent(1)]),
        "1. a\n   1. b\n"
    );
}

#[test]
fn nested_indent_follows_parent_marker_width() {
    let mut lines: Vec<L> = Vec::new();
    for t in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
        lines.push(ordered(t));
    }
    lines.push(bullet("n").indent(1));
    lines.push(ordered("m").indent(2));
    assert_eq!(
        md(lines),
        "1. a\n2. b\n3. c\n4. d\n5. e\n6. f\n7. g\n8. h\n9. i\n10. j\n    - n\n      1. m\n"
    );
}

#[test]
fn ordered_numbers_restart_per_run_and_level() {
    assert_eq!(
        md(vec![
            ordered("a"),
            ordered("b"),
            ordered("c").indent(1),
            ordered("d").indent(1),
            ordered("e"),
            ordered("f").indent(1),
            bullet("g"),
            ordered("h"),
        ]),
        "1. a\n2. b\n   1. c\n   2. d\n3. e\n   1. f\n\n- g\n\n1. h\n"
    );
}

#[test]
fn list_kinds_are_tight_inside_and_loose_between() {
    assert_eq!(
        md(vec![
            bullet("a"),
            line("t").kind(BlockKind::Task { checked: false }).indent(1),
            ordered("o").indent(1),
            line("x"),
            bullet("b"),
        ]),
        "- a\n  - [ ] t\n  1. o\n\nx\n\n- b\n"
    );
}

#[test]
fn list_indent_never_skips_a_level() {
    // A list cannot start nested or jump two levels in Markdown.
    assert_eq!(
        md(vec![bullet("a").indent(2), bullet("b").indent(5)]),
        "- a\n  - b\n"
    );
}

#[test]
fn consecutive_code_lines_share_one_fence() {
    let ts = BlockKind::CodeBlock {
        language: "ts".into(),
    };
    let plain = BlockKind::CodeBlock {
        language: String::new(),
    };
    assert_eq!(
        md(vec![
            line("a").kind(ts.clone()),
            line("").kind(ts.clone()),
            line("*b*").kind(ts),
            line("c").kind(plain),
        ]),
        "```ts\na\n\n*b*\n```\n\n```\nc\n```\n"
    );
}

#[test]
fn code_fence_is_longer_than_any_backtick_run_inside() {
    let code = BlockKind::CodeBlock {
        language: String::new(),
    };
    assert_eq!(md(vec![line("``` x").kind(code)]), "````\n``` x\n````\n");
}

#[test]
fn inline_code_is_verbatim_with_safe_fence() {
    let c = mk(false, false, false, true);
    assert_eq!(md(vec![pieces(vec![("a*b_c", c)])]), "`a*b_c`\n");
    assert_eq!(md(vec![pieces(vec![("a`b", c)])]), "``a`b``\n");
    assert_eq!(md(vec![pieces(vec![("`", c)])]), "`` ` ``\n");
    assert_eq!(md(vec![pieces(vec![(" x ", c)])]), "`  x  `\n");
}

#[test]
fn marks_nest_and_share_delimiters() {
    let b = mk(true, false, false, false);
    let bi = mk(true, true, false, false);
    let all = mk(true, true, true, true);
    assert_eq!(
        md(vec![pieces(vec![
            ("a", b),
            ("b", bi),
            ("c", b),
            ("d", Marks::default())
        ])]),
        "**a*b*c**d\n"
    );
    assert_eq!(md(vec![pieces(vec![("x", all)])]), "***~~`x`~~***\n");
}

#[test]
fn whitespace_moves_outside_delimiters() {
    let b = mk(true, false, false, false);
    assert_eq!(
        md(vec![pieces(vec![
            ("a ", b),
            ("b", Marks::default()),
            (" c ", b),
        ])]),
        "**a** b **c** \n"
    );
}

#[test]
fn hard_break_and_quote_runs() {
    assert_eq!(md(vec![line("a\u{2028}b")]), "a  \nb\n");
    assert_eq!(
        md(vec![
            line("a\u{2028}b").quote(),
            line("c").quote(),
            line("d"),
            line("e").quote(),
        ]),
        "> a  \n> b\n>\n> c\n\nd\n\n> e\n"
    );
    // A trailing break has nothing to continue and is dropped.
    assert_eq!(md(vec![line("a\u{2028}")]), "a\n");
}

#[test]
fn quote_with_lists_code_and_rule() {
    let code = BlockKind::CodeBlock {
        language: "rs".into(),
    };
    assert_eq!(
        md(vec![
            bullet("a").quote(),
            bullet("b").indent(1).quote(),
            line("x").kind(code.clone()).quote(),
            line("").kind(code).quote(),
            line("").kind(BlockKind::Rule).quote(),
        ]),
        "> - a\n>   - b\n>\n> ```rs\n> x\n>\n> ```\n>\n> ---\n"
    );
}

#[test]
fn hard_break_inside_list_item_is_indented() {
    assert_eq!(
        md(vec![bullet("a\u{2028}b"), ordered("c\u{2028}d")]),
        "- a  \n  b\n\n1. c  \n   d\n"
    );
}

#[test]
fn title_and_headings_are_escaped_single_line() {
    let d = build(
        "A *b* # c\nd",
        vec![line("x # y\u{2028}z").kind(BlockKind::Heading(1))],
    );
    assert_eq!(save_markdown(&d), "# A \\*b\\* \\# c d\n\n# x \\# y z\n");
}

#[test]
fn write_blocks_matches_save_markdown() {
    let d = build("T", vec![bullet("a"), line("b")]);
    assert_eq!(write_blocks(&d.title(), &d.snapshot()), save_markdown(&d));
}

// ---- Re-read fidelity (pulldown-cmark) ----

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

fn parse(md: &str) -> impl Iterator<Item = Event<'_>> {
    Parser::new_ext(
        md,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES,
    )
}

/// Each character of the parsed inline content with its (bold, italic,
/// strike) state.
fn marked_chars(md: &str) -> Vec<(char, [bool; 3])> {
    let mut state = [0i32; 3];
    let mut out = Vec::new();
    for e in parse(md) {
        match e {
            Event::Start(Tag::Strong) => state[0] += 1,
            Event::End(TagEnd::Strong) => state[0] -= 1,
            Event::Start(Tag::Emphasis) => state[1] += 1,
            Event::End(TagEnd::Emphasis) => state[1] -= 1,
            Event::Start(Tag::Strikethrough) => state[2] += 1,
            Event::End(TagEnd::Strikethrough) => state[2] -= 1,
            Event::Text(t) | Event::Code(t) => {
                for c in t.chars() {
                    out.push((c, [state[0] > 0, state[1] > 0, state[2] > 0]));
                }
            }
            _ => {}
        }
    }
    out
}

fn combo(bits: u8) -> Marks {
    mk(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, false)
}

#[test]
fn overlapping_marks_reread_with_the_same_marks() {
    let (b, i) = (1, 2);
    let d = build(
        "",
        vec![pieces(vec![
            ("a", combo(b)),
            ("b", combo(b | i)),
            ("c", combo(i)),
        ])],
    );
    let out = save_markdown(&d);
    assert_eq!(
        marked_chars(&out),
        vec![
            ('a', [true, false, false]),
            ('b', [true, true, false]),
            ('c', [false, true, false]),
        ],
        "{out:?}"
    );
}

/// Whether some mark `m2` has a gap inside a run of another mark `m1` that
/// covers it, with single letters touching on both sides. That shape (e.g.
/// `***a*b*c***`) is the one known case where CommonMark's rule of 3 makes
/// the delimiters unreadable.
fn has_gap_inside_run(seq: &[u8]) -> bool {
    let on = |k: usize, m: u8| seq[k] & (1 << m) != 0;
    for m1 in 0..3u8 {
        for m2 in 0..3u8 {
            for (i, j, k) in (0..seq.len()).flat_map(|i| {
                (i + 1..seq.len()).flat_map(move |j| (j + 1..seq.len()).map(move |k| (i, j, k)))
            }) {
                if m1 != m2 && (i..=k).all(|n| on(n, m1)) && on(i, m2) && !on(j, m2) && on(k, m2) {
                    return true;
                }
            }
        }
    }
    false
}

#[test]
fn every_short_mark_sequence_keeps_its_text() {
    let letters = ["a", "b", "c", "d"];
    for n in 1..=4usize {
        for code in 0..8usize.pow(n as u32) {
            let seq: Vec<u8> = (0..n).map(|k| ((code >> (3 * k)) & 7) as u8).collect();
            if seq.windows(2).any(|w| w[0] == w[1]) || has_gap_inside_run(&seq) {
                continue;
            }
            let spans: Vec<(&'static str, Marks)> =
                (0..n).map(|k| (letters[k], combo(seq[k]))).collect();
            let out = save_markdown(&build("", vec![pieces(spans)]));
            let text: String = marked_chars(&out).iter().map(|(c, _)| *c).collect();
            assert_eq!(text, letters[..n].concat(), "{seq:?} -> {out:?}");
            // No literal delimiter may survive.
            assert!(!out.contains('\\'), "{seq:?} -> {out:?}");
        }
    }
}

/// Compact structure of the parsed document, for pinning how output re-reads.
fn shape(md: &str) -> String {
    let mut s = String::new();
    for e in parse(md) {
        match e {
            Event::Start(Tag::Paragraph) => s.push_str("[P]"),
            Event::Start(Tag::Heading { level, .. }) => s.push_str(&format!("[H{}]", level as u8)),
            Event::Start(Tag::List(_)) => s.push_str("[L]"),
            Event::Start(Tag::Item) => s.push_str("[I]"),
            Event::Start(Tag::CodeBlock(_)) => s.push_str("[CODE]"),
            Event::Start(Tag::Strong) => s.push_str("<b>"),
            Event::End(TagEnd::Strong) => s.push_str("</b>"),
            Event::Start(Tag::Emphasis) => s.push_str("<i>"),
            Event::End(TagEnd::Emphasis) => s.push_str("</i>"),
            Event::Start(Tag::Strikethrough) => s.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => s.push_str("</s>"),
            Event::End(_) => s.push_str("[/]"),
            Event::Text(t) => s.push_str(&t),
            Event::Code(t) => s.push_str(&format!("<c>{t}</c>")),
            Event::HardBreak => s.push_str("<br>"),
            Event::SoftBreak => s.push('\n'),
            other => s.push_str(&format!("{{{other:?}}}")),
        }
    }
    s
}

#[test]
fn overlap_is_written_without_merged_delimiter_runs() {
    let (b, i, s) = (1, 2, 4);
    let out = md(vec![pieces(vec![
        ("a", combo(b)),
        ("b", combo(b | i)),
        ("c", combo(i)),
    ])]);
    assert_eq!(out, "**a*b***_c_\n");
    assert_eq!(shape(&out), "[P]<b>a<i>b</i></b><i>c</i>[/]");

    // Outer closes while an inner one stays open, other combinations.
    let out = md(vec![pieces(vec![
        ("a", combo(b | i)),
        ("b", combo(i)),
        ("c", combo(b)),
        ("d", combo(s)),
    ])]);
    assert_eq!(
        marked_chars(&out),
        vec![
            ('a', [true, true, false]),
            ('b', [false, true, false]),
            ('c', [true, false, false]),
            ('d', [false, false, true]),
        ],
        "{out:?}"
    );
}

#[test]
fn marks_that_cannot_be_read_back_are_dropped_but_text_is_kept() {
    // Strike next to bold directly before a letter: the closing run would
    // not be right-flanking.
    let out = md(vec![pieces(vec![("a", combo(5)), ("b", Marks::default())])]);
    assert_eq!(out, "**a**b\n");
    // A reopened `_` closer directly before a letter would be intraword.
    let out = md(vec![pieces(vec![
        ("a", combo(1)),
        ("b", combo(3)),
        ("c", combo(2)),
        ("d", Marks::default()),
    ])]);
    assert_eq!(marked_chars(&out).len(), 4, "{out:?}");
    assert!(!out.contains('\\'), "{out:?}");
}

#[test]
fn punctuation_at_a_marked_edge_next_to_a_letter_leaves_the_mark() {
    let bold = combo(1);
    let it = combo(2);
    let plain = Marks::default();
    // Bold on "(b)" between letters shrinks to "b".
    let out = md(vec![pieces(vec![
        ("x", plain),
        ("(b)", bold),
        ("y", plain),
    ])]);
    assert_eq!(out, "x(**b**)y\n");
    assert_eq!(shape(&out), "[P]x(<b>b</b>)y[/]");
    // Italic "foo." before a letter: the period stays outside.
    let out = md(vec![pieces(vec![
        ("a", plain),
        ("foo.", it),
        ("Bar", plain),
    ])]);
    assert_eq!(out, "a*foo*.Bar\n");
    assert_eq!(shape(&out), "[P]a<i>foo</i>.Bar[/]");
    // Nothing left to mark: the mark is dropped, the text stays.
    let out = md(vec![pieces(vec![("a", plain), ("(", bold), ("b", plain)])]);
    assert_eq!(out, "a(b\n");
    // A code span cannot shrink, so it loses the mark instead.
    let out = md(vec![pieces(vec![
        ("a", plain),
        ("x", mk(true, false, false, true)),
        ("b", plain),
    ])]);
    assert_eq!(out, "a`x`b\n");
    assert_eq!(shape(&out), "[P]a<c>x</c>b[/]");
    // Away from letters nothing changes.
    let out = md(vec![pieces(vec![
        ("a ", plain),
        ("(b)", bold),
        (" c", plain),
    ])]);
    assert_eq!(out, "a **(b)** c\n");
    assert_eq!(shape(&out), "[P]a <b>(b)</b> c[/]");
}

#[test]
fn leading_blanks_survive_as_text() {
    assert_eq!(shape(&md(vec![line("    code")])), "[P]    code[/]");
    assert_eq!(md(vec![line("    code")]), "&#32;   code\n");
    assert_eq!(md(vec![line("\tx")]), "&#9;x\n");
    // After a list the blanks must not continue the item.
    assert_eq!(
        shape(&md(vec![bullet("a"), line("  b")])),
        "[L][I]a[/][/][P]  b[/]"
    );
    // After a hard break, and as list content.
    assert_eq!(shape(&md(vec![line("a\u{2028}  b")])), "[P]a<br>  b[/]");
    assert_eq!(shape(&md(vec![bullet("    x")])), "[L][I]    x[/][/]");
    // A blank not at the start of a line is untouched.
    assert_eq!(md(vec![line("a  b")]), "a  b\n");
}

#[test]
fn equals_at_line_start_is_not_a_setext_underline() {
    let out = md(vec![line("a\u{2028}===")]);
    assert_eq!(out, "a  \n\\===\n");
    assert_eq!(shape(&out), "[P]a<br>===[/]");
    assert_eq!(shape(&md(vec![line("a\u{2028}---")])), "[P]a<br>---[/]");
}

#[test]
fn empty_nested_item_below_text_stays_an_item() {
    // Right below the parent's text, `-` would be a setext underline and
    // `1.` more paragraph text: a blank line ends the paragraph first.
    let out = md(vec![bullet("a"), bullet("").indent(1)]);
    assert_eq!(out, "- a\n\n  -\n");
    assert_eq!(shape(&out), "[L][I][P]a[/][L][I][/][/][/][/]");
    let out = md(vec![bullet("a"), ordered("").indent(1)]);
    assert_eq!(out, "- a\n\n  1.\n");
    assert_eq!(shape(&out), "[L][I][P]a[/][L][I][/][/][/][/]");
    // Other empty items need no blank line.
    assert_eq!(
        md(vec![
            bullet(""),
            bullet("").indent(1),
            line("").kind(BlockKind::Task { checked: false }).indent(2),
            bullet("b"),
            bullet(""),
        ]),
        "-\n  -\n    - [ ] \n- b\n-\n"
    );
}

#[test]
fn pipes_in_text_never_form_a_table() {
    let out = md(vec![line("|a|\u{2028}|-|")]);
    assert_eq!(shape(&out), "[P]|a|<br>|-|[/]");
    let out = md(vec![line("x\u{2028}| a | b |\u{2028}|---|---|")]);
    assert_eq!(shape(&out), "[P]x<br>| a | b |<br>|---|---|[/]");
    assert_eq!(md(vec![line("a | b")]), "a \\| b\n");
}

// ---- Loading ----

use veil_doc::{load_markdown, suggested_filename, Block, BlockAttrs, Span};

fn loaded(source: &str) -> VeilDoc {
    let d = VeilDoc::new();
    load_markdown(&d, source, "");
    d
}

/// `(text, attrs)` of every block.
fn lines_of(d: &VeilDoc) -> Vec<(String, BlockAttrs)> {
    d.snapshot()
        .into_iter()
        .map(|b: Block| {
            let text: String = b.spans.iter().map(|s| s.text.as_str()).collect();
            (text, b.attrs)
        })
        .collect()
}

fn attrs(kind: BlockKind, indent: u8, quote: bool) -> BlockAttrs {
    BlockAttrs {
        kind,
        indent,
        quote,
    }
}

const ROUND_TRIP_SOURCE: &str = "# Réunion 日本語\n\n## Agenda\n\n**Bold** and *italic*, ~~strike~~, `inline`.\n\n- Item\n  - Nested\n\n1. First\n2. Second\n\n- [x] Done\n  - [ ] Follow up\n\n> Quoted\n\n```ts\nconst value = \"<example>\";\n```\n\n---\n\n### End\n";

#[test]
fn round_trips_supported_formatting() {
    let first = loaded(ROUND_TRIP_SOURCE);
    assert_eq!(first.title(), "Réunion 日本語");
    let saved = save_markdown(&first);
    assert!(saved.contains("- [x]"), "{saved:?}");
    assert!(saved.contains("const value = \"<example>\";"), "{saved:?}");
    let second = loaded(&saved);
    assert_eq!(second.fingerprint(), first.fingerprint());
    // The source is already in the writer's canonical form.
    assert_eq!(saved, ROUND_TRIP_SOURCE);
}

#[test]
fn keeps_unsupported_constructs_visible() {
    let d = loaded("# Title\n\n[Link](https://example.com) ![Image](https://example.com/a.png)\n\nText <script>alert(\"kept\")</script> end\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n[ref]: https://example.com\n\n#### Deeper heading\n");
    let text = d.text();
    for value in [
        "https://example.com",
        "a.png",
        "script",
        "alert",
        "| A | B |",
        "[ref]:",
        "#### Deeper heading",
    ] {
        assert!(text.contains(value), "{value:?} missing from {text:?}");
    }
    assert_eq!(d.title(), "Title");
}

#[test]
fn bom_crlf_and_filename_title() {
    let d = VeilDoc::new();
    load_markdown(
        &d,
        "\u{FEFF}## Notes\r\n\r\nHello\r\n",
        "C:\\My notes\\Plan.md",
    );
    assert_eq!(d.title(), "Plan");
    let saved = save_markdown(&d);
    assert!(saved.contains("## Notes"), "{saved:?}");
    assert_eq!(saved, "# Plan\n\n## Notes\n\nHello\n");
}

#[test]
fn filename_stem_rules() {
    for (name, title) in [
        ("notes.MD", "notes"),
        ("dir/sub/a.b.md", "a.b"),
        ("plain", "plain"),
        ("日本.md", "日本"),
        ("é", "é"),
        ("x.markdown", "x.markdown"),
        ("", ""),
    ] {
        let d = VeilDoc::new();
        load_markdown(&d, "text\n", name);
        assert_eq!(d.title(), title, "{name:?}");
    }
}

#[test]
fn empty_source_equals_fresh_doc() {
    assert_eq!(loaded("").fingerprint(), VeilDoc::new().fingerprint());
    assert_eq!(
        loaded("\u{FEFF}\r\n\n").fingerprint(),
        VeilDoc::new().fingerprint()
    );
    // A body holding only its line ending is an empty document too.
    let d = VeilDoc::new();
    d.insert(0, "x", Marks::default()).unwrap();
    d.delete(0..1).unwrap();
    assert_eq!(d.text(), "\n");
    assert_eq!(d.fingerprint(), VeilDoc::new().fingerprint());
    assert_ne!(loaded("a\n").fingerprint(), VeilDoc::new().fingerprint());
}

#[test]
fn escaped_title_round_trips() {
    let d = VeilDoc::new();
    d.set_title("A *literal* [title]");
    let reopened = loaded(&save_markdown(&d));
    assert_eq!(reopened.title(), "A *literal* [title]");
}

#[test]
fn flattens_code_block_in_list_without_losing_text() {
    let d = loaded("- item\n\n  ```\n  code\n  ```\n");
    assert_eq!(
        lines_of(&d),
        vec![
            ("item".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            (
                "code".to_owned(),
                attrs(
                    BlockKind::CodeBlock {
                        language: String::new()
                    },
                    1,
                    false
                )
            ),
        ]
    );
}

#[test]
fn heading_in_quote_flattened() {
    let d = loaded("> ## Hi\n");
    assert_eq!(
        lines_of(&d),
        vec![("Hi".to_owned(), attrs(BlockKind::Heading(2), 0, true))]
    );
}

#[test]
fn suggested_filenames() {
    assert_eq!(suggested_filename("CON"), "_CON.md");
    assert_eq!(suggested_filename("A/B: C?"), "A-B- C-.md");
    assert_eq!(suggested_filename(""), "Untitled.md");
    assert_eq!(suggested_filename("lpt1.txt"), "_lpt1.txt.md");
    assert_eq!(suggested_filename("console"), "console.md");
    assert_eq!(suggested_filename("com0"), "com0.md");
    assert_eq!(suggested_filename("a\tb\u{1}"), "a-b-.md");
    assert_eq!(suggested_filename("  x. . "), "x.md");
    assert_eq!(suggested_filename("..."), "Untitled.md");
    assert_eq!(
        suggested_filename(&"é".repeat(150)),
        format!("{}.md", "é".repeat(100))
    );
}

#[test]
fn loose_bullet_then_task_list_rereads_as_two_items() {
    let d = build(
        "",
        vec![
            bullet("a"),
            line("b").kind(BlockKind::Task { checked: true }),
        ],
    );
    let out = save_markdown(&d);
    assert_eq!(out, "- a\n\n- [x] b\n");
    let r = loaded(&out);
    assert_eq!(
        lines_of(&r),
        vec![
            ("a".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            (
                "b".to_owned(),
                attrs(BlockKind::Task { checked: true }, 0, false)
            ),
        ]
    );
}

#[test]
fn loading_is_not_undoable() {
    let d = loaded("# T\n\nHello\n");
    assert!(!d.undo());
    assert_eq!(d.text(), "Hello\n");
    assert_eq!(d.title(), "T");
    // An edit right after loading undoes back to the loaded text, not to
    // an empty document.
    d.insert(5, "!", Marks::default()).unwrap();
    assert!(d.undo());
    assert_eq!(d.text(), "Hello\n");
    assert_eq!(d.title(), "T");
    assert!(!d.undo());
}

#[test]
fn loading_into_a_used_doc_writes_nothing() {
    let d = VeilDoc::new();
    d.insert(0, "kept", Marks::default()).unwrap();
    load_markdown(&d, "# New\n\nother\n", "");
    assert_eq!(d.text(), "kept\n");
    assert_eq!(d.title(), "");

    let d = VeilDoc::new();
    d.set_title("Mine");
    load_markdown(&d, "other\n", "x.md");
    assert_eq!(d.text(), "");
    assert_eq!(d.title(), "Mine");
}

#[test]
fn loaded_text_carries_exact_marks() {
    let d = loaded("**a**b *c* `d` ~~e~~\n\n## h\n\nplain\n");
    let blocks = d.snapshot();
    assert_eq!(
        blocks[0].spans,
        vec![
            Span {
                text: "a".into(),
                marks: mk(true, false, false, false)
            },
            Span {
                text: "b ".into(),
                marks: Marks::default()
            },
            Span {
                text: "c".into(),
                marks: mk(false, true, false, false)
            },
            Span {
                text: " ".into(),
                marks: Marks::default()
            },
            Span {
                text: "d".into(),
                marks: mk(false, false, false, true)
            },
            Span {
                text: " ".into(),
                marks: Marks::default()
            },
            Span {
                text: "e".into(),
                marks: mk(false, false, true, false)
            },
        ]
    );
    // Heading attributes stay on their own line.
    assert_eq!(blocks[1].attrs, attrs(BlockKind::Heading(2), 0, false));
    assert_eq!(blocks[2].attrs, BlockAttrs::default());
    assert_eq!(blocks[2].spans[0].marks, Marks::default());
}

#[test]
fn nested_lists_quotes_and_breaks() {
    let d = loaded("- a\n  1. b\n     - [ ] c\n- d  \n  e\n\n> x\n> > y\n>\n> - z\n\nsoft\nwrap\n");
    assert_eq!(
        lines_of(&d),
        vec![
            ("a".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            ("b".to_owned(), attrs(BlockKind::Ordered, 1, false)),
            (
                "c".to_owned(),
                attrs(BlockKind::Task { checked: false }, 2, false)
            ),
            ("d\u{2028}e".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            ("x".to_owned(), attrs(BlockKind::Paragraph, 0, true)),
            ("y".to_owned(), attrs(BlockKind::Paragraph, 0, true)),
            ("z".to_owned(), attrs(BlockKind::Bullet, 0, true)),
            ("soft wrap".to_owned(), BlockAttrs::default()),
        ]
    );
}

#[test]
fn list_items_with_other_content_flatten() {
    let code = |l: &str| BlockKind::CodeBlock {
        language: l.to_owned(),
    };
    let d = loaded("- first\n\n  second\n\n  > quoted\n- ```rs\n  x\n  y\n  ```\n-\n- ## h\n");
    assert_eq!(
        lines_of(&d),
        vec![
            ("first".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            ("second".to_owned(), attrs(BlockKind::Paragraph, 1, false)),
            ("quoted".to_owned(), attrs(BlockKind::Paragraph, 1, true)),
            // An item whose content is not a paragraph keeps an empty line
            // of its own, so the item is not lost.
            (String::new(), attrs(BlockKind::Bullet, 0, false)),
            ("x".to_owned(), attrs(code("rs"), 1, false)),
            ("y".to_owned(), attrs(code("rs"), 1, false)),
            (String::new(), attrs(BlockKind::Bullet, 0, false)),
            (String::new(), attrs(BlockKind::Bullet, 0, false)),
            ("h".to_owned(), attrs(BlockKind::Heading(2), 1, false)),
        ]
    );
}

#[test]
fn code_rules_and_empty_fences() {
    let d = loaded("```\n```\n\n---\n\n    indented\n\n~~~py extra\na\n\nb\n~~~\n");
    let code = |l: &str| BlockKind::CodeBlock {
        language: l.to_owned(),
    };
    assert_eq!(
        lines_of(&d),
        vec![
            (String::new(), attrs(code(""), 0, false)),
            (String::new(), attrs(BlockKind::Rule, 0, false)),
            ("indented".to_owned(), attrs(code(""), 0, false)),
            ("a".to_owned(), attrs(code("py"), 0, false)),
            (String::new(), attrs(code("py"), 0, false)),
            ("b".to_owned(), attrs(code("py"), 0, false)),
        ]
    );
}

#[test]
fn only_a_leading_top_level_h1_is_the_title() {
    let d = loaded("para\n\n# Late\n");
    assert_eq!(d.title(), "");
    assert_eq!(
        lines_of(&d)[1],
        ("Late".to_owned(), attrs(BlockKind::Heading(1), 0, false))
    );

    let d = loaded("> # Quoted\n");
    assert_eq!(d.title(), "");

    let d = loaded("# **Bold** `code` [l](u) \\*x\\*\n\nbody\n");
    assert_eq!(d.title(), "Bold code [l](u) *x*");
    assert_eq!(d.text(), "body\n");

    let d = loaded("Setext\n======\n");
    assert_eq!(d.title(), "Setext");
    assert_eq!(d.text(), "");
}

#[test]
fn every_character_of_unsupported_markdown_stays_visible() {
    let d = loaded(concat!(
        "<div>\n<b>html</b>\n</div>\n\n",
        "- [ref1]: /one\n\n",
        "> [ref2]: /two \"title\"\n\n",
        "[dup]: /first\n[dup]: /second\n\n",
        "> | q | r |\n> |---|---|\n\n",
        "- ##### five\n\n",
        "text with <span\nclass=\"x\">inline</span> html\n\n",
        "[multi\nline](/u)\n",
    ));
    let text = d.text();
    for value in [
        "<div>",
        "<b>html</b>",
        "</div>",
        "[ref1]: /one",
        "[ref2]: /two \"title\"",
        "[dup]: /first",
        "[dup]: /second",
        "| q | r |",
        "##### five",
        "<span",
        "class=\"x\">",
        "inline",
        "</span>",
        "[multi",
        "line](/u)",
    ] {
        assert!(text.contains(value), "{value:?} missing from {text:?}");
    }
    // Recovered definitions keep their place and container.
    let lines = lines_of(&d);
    assert!(lines
        .iter()
        .any(|(t, a)| t == "[ref2]: /two \"title\"" && a.quote));
}

#[test]
fn empty_nested_item_below_text_rereads_as_an_item() {
    // Right below the parent's text, `-` would be a setext underline and
    // `1.` more paragraph text.
    for (child, written) in [(bullet(""), "- a\n\n  -\n"), (ordered(""), "- a\n\n  1.\n")] {
        let kind = child.kind.clone();
        let out = md(vec![bullet("a"), child.indent(1)]);
        assert_eq!(out, written);
        assert_eq!(
            lines_of(&loaded(&out)),
            vec![
                ("a".to_owned(), attrs(BlockKind::Bullet, 0, false)),
                (String::new(), attrs(kind, 1, false)),
            ]
        );
    }
    // Other empty items need no blank line.
    assert_eq!(
        md(vec![
            bullet(""),
            bullet("").indent(1),
            line("").kind(BlockKind::Task { checked: false }).indent(2),
            bullet("b"),
            bullet(""),
        ]),
        "-\n  -\n    - [ ] \n- b\n-\n"
    );
}

#[test]
fn pipes_in_text_never_reread_as_a_table() {
    for text in [
        "|a|\u{2028}|-|",
        "x\u{2028}| a | b |\u{2028}|---|---|",
        "a | b\u{2028}:-: | -",
    ] {
        let d = build("", vec![line(text)]);
        let out = save_markdown(&d);
        let r = loaded(&out);
        assert_eq!(r.fingerprint(), d.fingerprint(), "{out:?}");
    }
    assert_eq!(md(vec![line("a | b")]), "a \\| b\n");
}

#[test]
fn deep_nesting_clamps_to_the_deepest_indent() {
    let mut source = String::new();
    for depth in 0..11 {
        source.push_str(&format!("{}- l{depth}\n", "  ".repeat(depth)));
    }
    let indents: Vec<u8> = loaded(&source)
        .snapshot()
        .iter()
        .map(|b| b.attrs.indent)
        .collect();
    assert_eq!(indents, vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 8]);
}

#[test]
fn reference_definitions_keep_their_place_and_container() {
    let p = |q: bool, i: u8| attrs(BlockKind::Paragraph, i, q);
    let s = |t: &str| t.to_owned();
    assert_eq!(
        lines_of(&loaded("[d]: /1\n[d]: /2\npara\n")),
        vec![
            (s("[d]: /1"), p(false, 0)),
            (s("[d]: /2"), p(false, 0)),
            (s("para"), p(false, 0))
        ]
    );
    // Duplicate labels inside containers are kept too.
    assert_eq!(
        lines_of(&loaded("> [d]: /1\n> [d]: /2\n>\n> para\n")),
        vec![
            (s("[d]: /1"), p(true, 0)),
            (s("[d]: /2"), p(true, 0)),
            (s("para"), p(true, 0))
        ]
    );
    assert_eq!(
        lines_of(&loaded("- [f]: /1\n  [f]: /2\n- b\n")),
        vec![
            (String::new(), attrs(BlockKind::Bullet, 0, false)),
            (s("[f]: /1"), p(false, 1)),
            (s("[f]: /2"), p(false, 1)),
            (s("b"), attrs(BlockKind::Bullet, 0, false)),
        ]
    );
    // A definition before a leading H1 keeps it from being the title.
    let d = loaded("[d]: /1\n\n# T\n");
    assert_eq!(d.title(), "");
    assert_eq!(
        lines_of(&d),
        vec![
            (s("[d]: /1"), p(false, 0)),
            (s("T"), attrs(BlockKind::Heading(1), 0, false))
        ]
    );
    // Container syntax alone adds nothing.
    assert_eq!(
        lines_of(&loaded("> a\n>\n> > b\n\n-\n1.\n- [ ]\n")),
        vec![
            (s("a"), p(true, 0)),
            (s("b"), p(true, 0)),
            (String::new(), attrs(BlockKind::Bullet, 0, false)),
            (String::new(), attrs(BlockKind::Ordered, 0, false)),
            (
                String::new(),
                attrs(BlockKind::Task { checked: false }, 0, false)
            ),
        ]
    );
}

#[test]
fn code_spans_left_touching_by_a_dropped_mark_are_one_span() {
    // Strike cannot be written around the first code span here and is
    // dropped; the two code spans then share their marks and must not be
    // written as two touching fences (``a`x````a`x``).
    let out = md(vec![pieces(vec![
        ("a", combo(1)),
        ("a", combo(7)),
        ("a`x", mk(true, false, true, true)),
        ("a`x", mk(true, false, false, true)),
    ])]);
    let text: String = marked_chars(&out).iter().map(|(c, _)| *c).collect();
    assert_eq!(text, "aaa`xa`x", "{out:?}");
}

/// Loading holds the undo lock (blocking sync), so it must scale linearly:
/// doubling the input must cost less than 3x (best of two runs each, to
/// absorb noise from parallel tests), with a generous absolute cap. Before
/// the fix 40k blocks took over two minutes.
#[test]
fn loading_a_large_file_is_fast() {
    use std::time::{Duration, Instant};
    fn best_load(source: &str, blocks: usize) -> Duration {
        (0..2)
            .map(|_| {
                let d = VeilDoc::new();
                let started = Instant::now();
                load_markdown(&d, source, "");
                let elapsed = started.elapsed();
                assert_eq!(d.snapshot().len(), blocks);
                elapsed
            })
            .min()
            .unwrap_or_default()
    }
    let blocks = |n: usize| "x\n\ny *z*\n\n".repeat(n);
    let definitions = |n: usize| {
        (0..n)
            .map(|i| format!("[r{i}]: /u{i}\n"))
            .collect::<String>()
    };
    for (name, small, large) in [
        (
            "blocks",
            best_load(&blocks(10_000), 20_000),
            best_load(&blocks(20_000), 40_000),
        ),
        (
            "definitions",
            best_load(&definitions(10_000), 10_000),
            best_load(&definitions(20_000), 20_000),
        ),
    ] {
        println!("{name}: {small:?} -> {large:?} at twice the size");
        assert!(large < small * 3, "{name}: {small:?} -> {large:?}");
        assert!(large < Duration::from_secs(10), "{name}: {large:?}");
    }
}

// ---- Applying edited source ----

use veil_doc::apply_markdown;

/// Full-state exchange from `from` to `to` through the public sync API.
fn sync_into(from: &VeilDoc, to: &VeilDoc) {
    let update = from.export_since(&to.version()).unwrap();
    to.import(&update).unwrap();
}

#[test]
fn applies_edited_source() {
    let d = loaded("# Plan\n\nFirst\n");
    apply_markdown(&d, "# Renamed\n\n## Agenda\n\nFirst and *more*\n");
    assert_eq!(d.title(), "Renamed");
    assert_eq!(
        save_markdown(&d),
        "# Renamed\n\n## Agenda\n\nFirst and *more*\n"
    );
    apply_markdown(&d, "No heading\n");
    assert_eq!(d.title(), "");
    assert_eq!(save_markdown(&d), "No heading\n");
}

#[test]
fn keeps_concurrent_edit_elsewhere() {
    let editor = loaded("# Notes\n\nFirst\n\nSecond\n");
    let collaborator = VeilDoc::new();
    sync_into(&editor, &collaborator);
    apply_markdown(&editor, "# Notes\n\nFirst changed\n\nSecond\n");
    let at = collaborator.text().find("Second").unwrap() + "Second".len();
    collaborator.insert(at, " too", Marks::default()).unwrap();
    sync_into(&editor, &collaborator);
    sync_into(&collaborator, &editor);
    assert_eq!(
        save_markdown(&editor),
        "# Notes\n\nFirst changed\n\nSecond too\n"
    );
    assert_eq!(save_markdown(&collaborator), save_markdown(&editor));
}

#[test]
fn apply_is_one_undo_step() {
    let d = loaded("# Plan\n\nFirst **bold**\n\n- item\n");
    let before = save_markdown(&d);
    apply_markdown(
        &d,
        "# Other\n\n## First *bold*\n\n1. item two\n\nNew line\n",
    );
    assert_eq!(
        save_markdown(&d),
        "# Other\n\n## First *bold*\n\n1. item two\n\nNew line\n"
    );
    assert!(d.undo());
    assert_eq!(save_markdown(&d), before);
    assert!(!d.undo(), "loading is not an undo step");
    assert!(d.redo());
    assert_eq!(
        save_markdown(&d),
        "# Other\n\n## First *bold*\n\n1. item two\n\nNew line\n"
    );
}

/// Typing right before (or after) an apply is never merged into its undo
/// step, even within the capture timeout.
#[test]
fn apply_never_merges_with_adjacent_typing() {
    let d = loaded("Hello\n");
    d.insert(5, "!", Marks::default()).unwrap();
    apply_markdown(&d, "Hello! there\n");
    d.insert(0, ">", Marks::default()).unwrap();
    assert!(d.undo());
    assert_eq!(save_markdown(&d), "Hello! there\n");
    assert!(d.undo());
    assert_eq!(save_markdown(&d), "Hello!\n");
    assert!(d.undo());
    assert_eq!(save_markdown(&d), "Hello\n");
}

#[test]
fn applying_unchanged_source_changes_nothing() {
    let source = "# Plan\n\nFirst **bold**\n\n- item\n";
    let d = loaded(source);
    let sv = d.version();
    apply_markdown(&d, source);
    assert_eq!(d.version(), sv, "nothing was written");
    assert!(!d.undo());
}

#[test]
fn inserted_text_carries_exactly_its_own_formatting() {
    let d = loaded("## **Bold** end\n");
    apply_markdown(&d, "## **Bold**plain\n\n- x\n");
    let blocks = d.snapshot();
    assert_eq!(blocks[0].attrs.kind, BlockKind::Heading(2));
    assert_eq!(
        blocks[0].spans,
        vec![
            Span {
                text: "Bold".into(),
                marks: mk(true, false, false, false)
            },
            Span {
                text: "plain".into(),
                marks: Marks::default()
            },
        ]
    );
    assert_eq!(blocks[1].attrs.kind, BlockKind::Bullet);
    // Later typing at the end of the bold run inherits nothing either.
    d.insert(4, "z", Marks::default()).unwrap();
    assert_eq!(d.snapshot()[0].spans[1].text, "zplain");
}

#[test]
fn formatting_only_changes_are_applied() {
    let d = loaded("a b c\n\nline\n");
    apply_markdown(&d, "a **b** ~~c~~\n\n> - [x] line\n");
    assert_eq!(save_markdown(&d), "a **b** ~~c~~\n\n> - [x] line\n");
    apply_markdown(&d, "a b c\n\n```rs\nline\n```\n");
    assert_eq!(save_markdown(&d), "a b c\n\n```rs\nline\n```\n");
    assert_eq!(d.text(), "a b c\nline\n");
}

#[test]
fn applies_multibyte_edits() {
    let d = loaded("# é日\n\nRéunion 日本語 😀\n");
    apply_markdown(&d, "# é日本\n\nRéunions 日語 😀😀 *é*\n");
    assert_eq!(d.title(), "é日本");
    assert_eq!(save_markdown(&d), "# é日本\n\nRéunions 日語 😀😀 *é*\n");
}

#[test]
fn applies_to_a_fresh_or_emptied_document() {
    let d = VeilDoc::new();
    apply_markdown(&d, "# T\n\nBody\n");
    assert_eq!(save_markdown(&d), "# T\n\nBody\n");
    apply_markdown(&d, "");
    assert_eq!(save_markdown(&d), "");
    assert_eq!(d.text(), "\n", "the final line ending stays");
}

/// Timing guard (absolute): applying a one-character change to a ~2 000-line
/// document must stay well under one keystroke's budget, even in debug.
#[test]
fn applying_a_small_edit_to_a_large_document_is_fast() {
    use std::time::{Duration, Instant};
    let source: String = (0..500)
        .map(|i| {
            format!(
                "## Part {i}\n\nSome **bold** and *italic* text {i}.\n\n- item {i}\n- second\n\n"
            )
        })
        .collect();
    // The writer's canonical form ends with a single line break.
    let source = format!("{}\n", source.trim_end());
    let d = loaded(&source);
    assert!(d.snapshot().len() >= 2_000);
    let edited = source.replacen("text 250.", "text 250!.", 1);
    let best = (0..3)
        .map(|k| {
            let next = if k % 2 == 0 { &edited } else { &source };
            let started = Instant::now();
            apply_markdown(&d, next);
            let elapsed = started.elapsed();
            assert_eq!(save_markdown(&d), *next);
            elapsed
        })
        .min()
        .unwrap_or_default();
    println!("one-char apply on a 2 000-line document: {best:?}");
    assert!(best < Duration::from_millis(200), "{best:?}");
}

#[test]
fn no_op_apply_emits_nothing_and_keeps_undo_group() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let doc = VeilDoc::new();
    doc.insert(0, "one", Marks::default()).unwrap();
    let updates = Arc::new(AtomicUsize::new(0));
    let observed = updates.clone();
    let _subscription = doc.observe_local_updates(move |_| {
        observed.fetch_add(1, Ordering::Relaxed);
    });
    apply_markdown(&doc, "one");
    assert_eq!(updates.load(Ordering::Relaxed), 0);
    doc.insert(3, " two", Marks::default()).unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), "\n");
}

#[test]
fn scattered_edit_stays_minimal() {
    let source: String = (0..3_000)
        .map(|line| {
            format!(
                "{line:04} old {} keep tail\n\n",
                "remaining words ".repeat(20)
            )
        })
        .collect();
    let edited = source.replace(" old ", " new ");
    let doc = VeilDoc::new();
    load_markdown(&doc, &source, "scatter.md");
    let peer = VeilDoc::new();
    peer.import(&doc.export_snapshot()).unwrap();
    let version = doc.version();
    let line = peer.blocks(1_500..1_501).pop().unwrap();
    let word = peer.text()[line.start..line.end].find("keep ").unwrap() + line.start;
    peer.delete(word..word + "keep ".len()).unwrap();
    apply_markdown(&doc, &edited);
    let update = doc.export_since(&version).unwrap();
    assert!(
        update.len() < source.len() / 10,
        "edit update was {} bytes",
        update.len()
    );
    peer.import(&update).unwrap();
    doc.import(&peer.export_since(&doc.version()).unwrap())
        .unwrap();
    assert_eq!(doc.snapshot(), peer.snapshot());
    let line = doc.blocks(1_500..1_501).pop().unwrap();
    let text = doc.text();
    assert!(!text[line.start..line.end].contains("keep "));
    assert!(text[line.start..line.end].contains(" new "));
}

#[test]
fn isolated_source_edits_follow_cached_offsets_and_undo_separately() {
    let source = "# Title\n\n## **First** line\n\nA second line\n\nA third line\n";
    let doc = VeilDoc::new();
    load_markdown(&doc, source, "cache.md");
    let one = source.replace("First", "Beginning");
    apply_markdown(&doc, &one);
    let two = one.replace("third", "last");
    apply_markdown(&doc, &two);
    assert_eq!(doc.snapshot()[0].spans[0].text, "Beginning");
    assert!(doc.snapshot()[0].spans[0].marks.bold);
    assert!(doc.text().contains("A last line"));
    assert!(doc.undo());
    assert!(doc.text().contains("A third line"));
    assert!(doc.text().contains("Beginning"));
    assert!(doc.undo());
    assert!(doc.text().contains("First"));
}
