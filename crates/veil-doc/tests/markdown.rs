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
