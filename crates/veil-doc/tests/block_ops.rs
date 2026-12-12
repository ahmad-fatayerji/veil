use veil_doc::{Block, BlockAttrs, BlockKind, VeilDoc};

#[test]
fn new_doc_is_one_empty_paragraph() {
    let d = VeilDoc::new();
    assert_eq!(d.text(), "");
    assert_eq!(
        d.snapshot(),
        vec![Block {
            attrs: BlockAttrs::default(),
            spans: vec![],
            start: 0,
            end: 0
        }]
    );
}

#[test]
fn attrs_round_trip_every_kind() {
    for kind in [
        BlockKind::Paragraph,
        BlockKind::Heading(2),
        BlockKind::Bullet,
        BlockKind::Ordered,
        BlockKind::Task { checked: true },
        BlockKind::CodeBlock {
            language: "ts".into(),
        },
        BlockKind::Rule,
    ] {
        let a = BlockAttrs {
            kind,
            indent: 3,
            quote: true,
        };
        assert_eq!(BlockAttrs::from_attrs(&a.to_attrs()), a);
    }
}

#[test]
fn title_round_trips() {
    let d = VeilDoc::new();
    d.set_title("Réunion 日本語");
    assert_eq!(d.title(), "Réunion 日本語");
}

// ---------------------------------------------------------------- Task 3

use std::ops::Range;
use veil_doc::{DocError, Marks};

fn attrs(kind: BlockKind, indent: u8, quote: bool) -> BlockAttrs {
    BlockAttrs {
        kind,
        indent,
        quote,
    }
}

fn para() -> BlockAttrs {
    BlockAttrs::default()
}

/// Builds a document through the public operations only: all the text first
/// (insert + split_block), then each line's attributes.
fn doc(lines: &[(&str, BlockAttrs)]) -> VeilDoc {
    let d = VeilDoc::new();
    let mut pos = 0;
    for (i, (text, _)) in lines.iter().enumerate() {
        d.insert(pos, text, Marks::default()).unwrap();
        pos += text.len();
        if i + 1 < lines.len() {
            pos = d.split_block(pos).unwrap();
        }
    }
    for (i, (_, a)) in lines.iter().enumerate() {
        let at = d.snapshot()[i].start;
        d.set_block_kind(at..at, a.kind.clone()).unwrap();
        if a.indent > 0 {
            d.indent(at..at, a.indent as i8).unwrap();
        }
        if a.quote {
            d.toggle_quote(at..at).unwrap();
        }
    }
    d
}

fn lines(d: &VeilDoc) -> Vec<(String, BlockAttrs)> {
    d.snapshot()
        .into_iter()
        .map(|b| {
            let text: String = b.spans.iter().map(|s| s.text.as_str()).collect();
            (text, b.attrs)
        })
        .collect()
}

#[test]
fn helper_builds_what_it_says() {
    let d = doc(&[
        ("a", para()),
        ("b", attrs(BlockKind::Bullet, 2, true)),
        ("", attrs(BlockKind::Heading(1), 0, false)),
    ]);
    assert_eq!(d.text(), "a\nb\n\n");
    assert_eq!(
        lines(&d),
        vec![
            ("a".to_owned(), para()),
            ("b".to_owned(), attrs(BlockKind::Bullet, 2, true)),
            (String::new(), attrs(BlockKind::Heading(1), 0, false)),
        ]
    );
}

#[test]
fn enter_in_heading_makes_paragraph() {
    let d = doc(&[("Title", attrs(BlockKind::Heading(1), 0, false))]);
    let caret = d.split_block(5).unwrap();
    assert_eq!(caret, 6);
    assert_eq!(
        lines(&d),
        vec![
            ("Title".to_owned(), attrs(BlockKind::Heading(1), 0, false)),
            (String::new(), para()),
        ]
    );
}

#[test]
fn enter_in_task_makes_unchecked_task() {
    let d = doc(&[("a", attrs(BlockKind::Task { checked: true }, 0, false))]);
    d.split_block(1).unwrap();
    let blocks = d.snapshot();
    assert_eq!(blocks[0].attrs.kind, BlockKind::Task { checked: true });
    assert_eq!(blocks[1].attrs.kind, BlockKind::Task { checked: false });
}

#[test]
fn enter_on_empty_bullet_exits_list() {
    let d = doc(&[("", attrs(BlockKind::Bullet, 0, false))]);
    assert_eq!(d.split_block(0).unwrap(), 0);
    assert_eq!(d.text(), "\n");
    assert_eq!(lines(&d), vec![(String::new(), para())]);
}

#[test]
fn enter_on_empty_nested_bullet_in_quote_clears_in_stages() {
    let d = doc(&[("", attrs(BlockKind::Ordered, 3, true))]);
    d.split_block(0).unwrap();
    assert_eq!(
        lines(&d),
        vec![(String::new(), attrs(BlockKind::Paragraph, 0, true))]
    );
    d.split_block(0).unwrap();
    assert_eq!(lines(&d), vec![(String::new(), para())]);
    // A plain empty paragraph splits normally.
    d.split_block(0).unwrap();
    assert_eq!(d.text(), "\n\n");
}

#[test]
fn enter_keeps_list_indent_quote_and_splits_text() {
    let d = doc(&[("abcd", attrs(BlockKind::Bullet, 2, true))]);
    assert_eq!(d.split_block(2).unwrap(), 3);
    assert_eq!(
        lines(&d),
        vec![
            ("ab".to_owned(), attrs(BlockKind::Bullet, 2, true)),
            ("cd".to_owned(), attrs(BlockKind::Bullet, 2, true)),
        ]
    );
}

#[test]
fn enter_at_start_of_heading_leaves_a_paragraph_above() {
    let d = doc(&[("Title", attrs(BlockKind::Heading(2), 0, false))]);
    assert_eq!(d.split_block(0).unwrap(), 1);
    assert_eq!(
        lines(&d),
        vec![
            (String::new(), para()),
            ("Title".to_owned(), attrs(BlockKind::Heading(2), 0, false)),
        ]
    );
}

#[test]
fn enter_at_start_of_list_task_and_code_leaves_a_plain_paragraph_above() {
    for kind in [
        BlockKind::Bullet,
        BlockKind::Ordered,
        BlockKind::Task { checked: true },
        BlockKind::CodeBlock {
            language: "rs".into(),
        },
    ] {
        let indent = if matches!(kind, BlockKind::CodeBlock { .. }) {
            0
        } else {
            2
        };
        let below = attrs(kind, indent, false);
        let d = doc(&[("item", below.clone())]);
        d.split_block(0).unwrap();
        assert_eq!(
            lines(&d),
            vec![(String::new(), para()), ("item".to_owned(), below)]
        );
    }
}

#[test]
fn enter_at_start_of_quoted_line_keeps_the_quote_above() {
    let d = doc(&[("x", attrs(BlockKind::Bullet, 1, true))]);
    d.split_block(0).unwrap();
    assert_eq!(
        lines(&d),
        vec![
            (String::new(), attrs(BlockKind::Paragraph, 0, true)),
            ("x".to_owned(), attrs(BlockKind::Bullet, 1, true)),
        ]
    );
}

#[test]
fn enter_on_a_rule_line_starts_a_paragraph() {
    let d = doc(&[("", attrs(BlockKind::Rule, 0, false))]);
    d.split_block(0).unwrap();
    assert_eq!(
        lines(&d),
        vec![
            (String::new(), attrs(BlockKind::Rule, 0, false)),
            (String::new(), para()),
        ]
    );
}

#[test]
fn split_does_not_inherit_inline_marks_onto_the_break() {
    let d = VeilDoc::new();
    let bold = Marks {
        bold: true,
        ..Default::default()
    };
    d.insert(0, "ab", bold).unwrap();
    d.split_block(2).unwrap();
    let blocks = d.snapshot();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].spans[0].marks, bold);
    assert!(blocks[1].spans.is_empty());
}

#[test]
fn backspace_outdents_then_unlists_then_joins() {
    let d = doc(&[("a", para()), ("b", attrs(BlockKind::Bullet, 1, false))]);
    assert_eq!(d.text(), "a\nb\n");
    assert_eq!(d.join_backward(2).unwrap(), 2);
    assert_eq!(lines(&d)[1].1, attrs(BlockKind::Bullet, 0, false));
    assert_eq!(d.join_backward(2).unwrap(), 2);
    assert_eq!(lines(&d)[1].1, para());
    assert_eq!(d.join_backward(2).unwrap(), 1);
    assert_eq!(d.text(), "ab\n");
    assert_eq!(lines(&d), vec![("ab".to_owned(), para())]);
}

#[test]
fn backspace_in_quoted_heading_becomes_plain_paragraph() {
    let d = doc(&[("x", attrs(BlockKind::Heading(1), 0, true))]);
    assert_eq!(d.join_backward(0).unwrap(), 0);
    assert_eq!(lines(&d), vec![("x".to_owned(), para())]);
    // Paragraph at offset 0: no-op.
    assert_eq!(d.join_backward(0).unwrap(), 0);
    assert_eq!(d.text(), "x\n");
}

#[test]
fn backspace_in_code_block_and_quote_becomes_paragraph() {
    let d = doc(&[
        (
            "c",
            attrs(
                BlockKind::CodeBlock {
                    language: "rs".into(),
                },
                0,
                false,
            ),
        ),
        ("q", attrs(BlockKind::Paragraph, 0, true)),
    ]);
    d.join_backward(2).unwrap();
    assert_eq!(lines(&d)[1].1, para());
    d.join_backward(0).unwrap();
    assert_eq!(lines(&d)[0].1, para());
}

#[test]
fn backspace_mid_line_is_a_no_op() {
    let d = doc(&[("ab", para()), ("cd", para())]);
    assert_eq!(d.join_backward(1).unwrap(), 1);
    assert_eq!(d.text(), "ab\ncd\n");
}

#[test]
fn backspace_join_into_empty_line_keeps_the_later_lines_attrs() {
    let d = doc(&[("", attrs(BlockKind::Bullet, 0, false)), ("b", para())]);
    assert_eq!(d.join_backward(1).unwrap(), 0);
    assert_eq!(lines(&d), vec![("b".to_owned(), para())]);
}

#[test]
fn set_kind_toggles_and_covers_selection() {
    let d = doc(&[("a", para()), ("b", para())]);
    d.set_block_kind(0..d.len(), BlockKind::Bullet).unwrap();
    assert!(d
        .snapshot()
        .iter()
        .all(|b| b.attrs.kind == BlockKind::Bullet));
    d.set_block_kind(0..d.len(), BlockKind::Bullet).unwrap();
    assert!(d
        .snapshot()
        .iter()
        .all(|b| b.attrs.kind == BlockKind::Paragraph));
}

#[test]
fn set_kind_mixed_selection_sets_all_and_range_ending_at_line_start_excludes_it() {
    let d = doc(&[
        ("a", attrs(BlockKind::Bullet, 0, false)),
        ("b", para()),
        ("c", para()),
    ]);
    // 0..4 ends exactly at the start of "c": "c" is untouched.
    d.set_block_kind(0..4, BlockKind::Bullet).unwrap();
    let kinds: Vec<_> = d.snapshot().into_iter().map(|b| b.attrs.kind).collect();
    assert_eq!(
        kinds,
        vec![BlockKind::Bullet, BlockKind::Bullet, BlockKind::Paragraph]
    );
}

#[test]
fn set_kind_replaces_stale_keys_and_resets_indent() {
    let d = doc(&[("a", attrs(BlockKind::Bullet, 3, true))]);
    d.set_block_kind(0..0, BlockKind::Heading(2)).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Heading(2), 0, true));
    d.set_block_kind(0..0, BlockKind::Ordered).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Ordered, 0, true));
    d.set_block_kind(0..0, BlockKind::Heading(1)).unwrap();
    d.set_block_kind(0..0, BlockKind::Heading(1)).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Paragraph, 0, true));
    d.set_block_kind(0..0, BlockKind::Rule).unwrap();
    assert_eq!(lines(&d)[0].1.kind, BlockKind::Rule);
}

#[test]
fn set_kind_keeps_indent_between_list_kinds_and_task_state() {
    let d = doc(&[("a", attrs(BlockKind::Bullet, 2, false))]);
    d.set_block_kind(0..0, BlockKind::Ordered).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Ordered, 2, false));

    let d = doc(&[("a", attrs(BlockKind::Task { checked: true }, 0, false))]);
    d.set_block_kind(0..0, BlockKind::Task { checked: false })
        .unwrap();
    // Same kind again toggles off, whatever the checked state.
    assert_eq!(lines(&d)[0].1.kind, BlockKind::Paragraph);
}

#[test]
fn toggle_task_flips() {
    let d = doc(&[
        ("a", attrs(BlockKind::Task { checked: false }, 0, false)),
        ("b", para()),
    ]);
    d.toggle_task(1).unwrap();
    assert_eq!(
        d.snapshot()[0].attrs.kind,
        BlockKind::Task { checked: true }
    );
    d.toggle_task(0).unwrap();
    assert_eq!(
        d.snapshot()[0].attrs.kind,
        BlockKind::Task { checked: false }
    );
    // Not a task: no-op.
    d.toggle_task(3).unwrap();
    assert_eq!(d.snapshot()[1].attrs, para());
    assert_eq!(d.toggle_task(99), Err(DocError::Range));
}

#[test]
fn indent_clamps_at_8() {
    let d = doc(&[("a", attrs(BlockKind::Bullet, 0, false)), ("b", para())]);
    for _ in 0..12 {
        d.indent(0..d.len(), 1).unwrap();
    }
    let blocks = d.snapshot();
    assert_eq!(blocks[0].attrs.indent, 8);
    assert_eq!(blocks[1].attrs.indent, 0, "paragraphs do not indent");
    for _ in 0..12 {
        d.indent(0..d.len(), -1).unwrap();
    }
    assert_eq!(d.snapshot()[0].attrs.indent, 0);
    d.indent(0..0, 100).unwrap();
    assert_eq!(d.snapshot()[0].attrs.indent, 8);
}

#[test]
fn quote_combines_with_list() {
    let d = doc(&[("a", attrs(BlockKind::Bullet, 1, false))]);
    d.toggle_quote(0..1).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Bullet, 1, true));
    d.toggle_quote(0..1).unwrap();
    assert_eq!(lines(&d)[0].1, attrs(BlockKind::Bullet, 1, false));
}

#[test]
fn quote_toggle_covers_selection_and_turns_on_when_mixed() {
    let d = doc(&[("a", attrs(BlockKind::Paragraph, 0, true)), ("b", para())]);
    d.toggle_quote(0..d.len()).unwrap();
    assert!(d.snapshot().iter().all(|b| b.attrs.quote));
    d.toggle_quote(0..d.len()).unwrap();
    assert!(d.snapshot().iter().all(|b| !b.attrs.quote));
}

#[test]
fn insert_rule_adds_rule_and_paragraph() {
    let d = doc(&[
        ("ab", attrs(BlockKind::Heading(1), 0, false)),
        ("z", para()),
    ]);
    let caret = d.insert_rule(1).unwrap();
    assert_eq!(d.text(), "ab\n\n\nz\n");
    assert_eq!(caret, 4);
    assert_eq!(
        lines(&d),
        vec![
            ("ab".to_owned(), attrs(BlockKind::Heading(1), 0, false)),
            (String::new(), attrs(BlockKind::Rule, 0, false)),
            (String::new(), para()),
            ("z".to_owned(), para()),
        ]
    );
    assert_eq!(d.block_at(caret).0, 2);
}

#[test]
fn insert_rule_on_the_last_line_and_in_an_empty_doc() {
    let d = doc(&[("a", attrs(BlockKind::Bullet, 0, false))]);
    let caret = d.insert_rule(1).unwrap();
    assert_eq!(d.text(), "a\n\n\n");
    assert_eq!(caret, 3);
    assert_eq!(
        lines(&d),
        vec![
            ("a".to_owned(), attrs(BlockKind::Bullet, 0, false)),
            (String::new(), attrs(BlockKind::Rule, 0, false)),
            (String::new(), para()),
        ]
    );

    let d = VeilDoc::new();
    assert_eq!(d.insert_rule(0).unwrap(), 2);
    assert_eq!(d.text(), "\n\n\n");
}

#[test]
fn block_at_finds_the_line_for_any_offset() {
    let d = doc(&[("ab", para()), ("", para()), ("cd", para())]);
    assert_eq!(d.text(), "ab\n\ncd\n");
    assert_eq!(d.block_at(0).0, 0);
    assert_eq!(d.block_at(2).0, 0); // on the line break
    assert_eq!(d.block_at(3).0, 1);
    assert_eq!(d.block_at(4).0, 2);
    assert_eq!(d.block_at(7).0, 2);
    assert_eq!(d.block_at(999).0, 2);
    assert_eq!(d.block_at(4).1.start, 4);
    assert_eq!(VeilDoc::new().block_at(0).0, 0);
}

#[test]
fn bad_offsets_error_without_touching_the_doc() {
    let d = doc(&[("é日", para()), ("x", para())]);
    let before = d.text();
    assert_eq!(d.split_block(1), Err(DocError::Boundary));
    assert_eq!(d.join_backward(1), Err(DocError::Boundary));
    assert_eq!(d.insert_rule(4), Err(DocError::Boundary));
    assert_eq!(d.toggle_task(3), Err(DocError::Boundary));
    assert_eq!(
        d.set_block_kind(1..2, BlockKind::Bullet),
        Err(DocError::Boundary)
    );
    assert_eq!(d.indent(0..99, 1), Err(DocError::Range));
    let reversed = Range { start: 3, end: 1 };
    assert_eq!(d.toggle_quote(reversed), Err(DocError::Range));
    assert_eq!(d.split_block(99), Err(DocError::Range));
    assert_eq!(d.text(), before);
}

#[test]
fn ops_on_an_empty_doc_materialize_the_trailing_newline() {
    let d = VeilDoc::new();
    d.set_block_kind(0..0, BlockKind::Bullet).unwrap();
    assert_eq!(d.text(), "\n");
    assert_eq!(d.snapshot()[0].attrs.kind, BlockKind::Bullet);

    let d = VeilDoc::new();
    assert_eq!(d.split_block(0).unwrap(), 1);
    assert_eq!(d.text(), "\n\n");

    let d = VeilDoc::new();
    assert_eq!(d.join_backward(0).unwrap(), 0);
}
