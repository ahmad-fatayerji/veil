use veil_doc::{DocError, Mark, Marks, Span, VeilDoc};

fn bold() -> Marks {
    Marks {
        bold: true,
        ..Default::default()
    }
}

#[test]
fn insert_with_marks_and_toggle() {
    let d = VeilDoc::new();
    d.insert(0, "Hello world", Marks::default()).unwrap();
    d.toggle_mark(0..5, Mark::Bold).unwrap();
    let s = &d.snapshot()[0].spans;
    assert_eq!(
        s[0],
        Span {
            text: "Hello".into(),
            marks: Marks {
                bold: true,
                ..Default::default()
            }
        }
    );
    assert_eq!(s[1].text, " world");
    d.toggle_mark(0..5, Mark::Bold).unwrap();
    assert_eq!(d.snapshot()[0].spans.len(), 1);
}

#[test]
fn mid_char_offset_is_an_error() {
    let d = VeilDoc::new();
    d.insert(0, "é😀", Marks::default()).unwrap();
    assert_eq!(d.insert(1, "x", Marks::default()), Err(DocError::Boundary));
    assert_eq!(d.delete(3..4), Err(DocError::Boundary));
    assert_eq!(d.text(), "é😀\n");
}

#[test]
fn delete_everything_leaves_empty_paragraph() {
    let d = VeilDoc::new();
    d.insert(0, "abc", Marks::default()).unwrap();
    d.delete(0..d.len()).unwrap();
    assert_eq!(d.text(), "\n");
}

#[test]
fn newline_insert_rejected() {
    let d = VeilDoc::new();
    assert!(d.insert(0, "a\nb", Marks::default()).is_err());
}

#[test]
fn marks_at_inherits_previous_char() {
    let d = VeilDoc::new();
    d.insert(
        0,
        "ab",
        Marks {
            italic: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(d.marks_at(2).italic);
}

#[test]
fn newline_insert_is_the_newline_error_and_leaves_the_doc_untouched() {
    let d = VeilDoc::new();
    assert_eq!(
        d.insert(0, "a\nb", Marks::default()),
        Err(DocError::Newline)
    );
    assert_eq!(d.text(), "");
}

#[test]
fn insert_carries_exactly_the_requested_marks() {
    let d = VeilDoc::new();
    d.insert(0, "ab", bold()).unwrap();
    // A plain insert after bold text would inherit bold; ours must not.
    d.insert(2, "cd", Marks::default()).unwrap();
    d.insert(
        4,
        "ef",
        Marks {
            italic: true,
            code: true,
            ..Default::default()
        },
    )
    .unwrap();
    let spans = &d.snapshot()[0].spans;
    assert_eq!(spans.len(), 3);
    assert_eq!(spans[0].marks, bold());
    assert_eq!(spans[1].marks, Marks::default());
    assert_eq!(
        spans[2].marks,
        Marks {
            italic: true,
            code: true,
            ..Default::default()
        }
    );
}

#[test]
fn insert_in_the_middle_of_bold_text_can_be_plain() {
    let d = VeilDoc::new();
    d.insert(0, "abcd", bold()).unwrap();
    d.insert(2, "X", Marks::default()).unwrap();
    let spans = &d.snapshot()[0].spans;
    assert_eq!(d.text(), "abXcd\n");
    assert_eq!(spans.len(), 3);
    assert_eq!(spans[1].text, "X");
    assert_eq!(spans[1].marks, Marks::default());
}

#[test]
fn insert_at_len_clamps_before_the_final_newline() {
    let d = VeilDoc::new();
    d.insert(0, "ab", Marks::default()).unwrap();
    d.insert(d.len(), "c", Marks::default()).unwrap();
    assert_eq!(d.text(), "abc\n");
}

#[test]
fn ops_on_an_empty_doc_materialize_the_trailing_newline() {
    let d = VeilDoc::new();
    d.insert(0, "", Marks::default()).unwrap();
    assert_eq!(d.text(), "\n");

    let d = VeilDoc::new();
    d.delete(0..0).unwrap();
    assert_eq!(d.text(), "\n");

    let d = VeilDoc::new();
    d.toggle_mark(0..0, Mark::Bold).unwrap();
    assert_eq!(d.text(), "\n");
}

#[test]
fn range_errors_never_touch_the_doc() {
    let d = VeilDoc::new();
    assert_eq!(d.insert(1, "x", Marks::default()), Err(DocError::Range));
    assert_eq!(d.delete(0..1), Err(DocError::Range));
    assert_eq!(d.text(), "");

    d.insert(0, "abc", Marks::default()).unwrap();
    assert_eq!(d.insert(99, "x", Marks::default()), Err(DocError::Range));
    assert_eq!(d.delete(0..99), Err(DocError::Range));
    let reversed = std::ops::Range { start: 2, end: 1 };
    assert_eq!(d.delete(reversed.clone()), Err(DocError::Range));
    assert_eq!(d.toggle_mark(0..99, Mark::Bold), Err(DocError::Range));
    assert_eq!(d.toggle_mark(reversed, Mark::Bold), Err(DocError::Range));
    assert_eq!(d.text(), "abc\n");
}

#[test]
fn multibyte_offsets_never_panic_or_corrupt() {
    let d = VeilDoc::new();
    d.insert(0, "日本é😀", Marks::default()).unwrap();
    for at in 0..=d.len() {
        let _ = d.insert(at, "x", Marks::default());
        let _ = d.delete(at..at + 1);
        let _ = d.toggle_mark(at..at + 2, Mark::Italic);
        let _ = d.marks_at(at);
        assert!(d.text().is_char_boundary(0));
    }
    assert!(d.text().ends_with('\n'));
    // Mid-character delete/toggle are errors.
    let d = VeilDoc::new();
    d.insert(0, "日", Marks::default()).unwrap();
    assert_eq!(d.delete(1..3), Err(DocError::Boundary));
    assert_eq!(d.toggle_mark(0..2, Mark::Bold), Err(DocError::Boundary));
    assert_eq!(d.text(), "日\n");
}

#[test]
fn delete_removes_only_the_range_and_keeps_other_marks() {
    let d = VeilDoc::new();
    d.insert(0, "abcdef", bold()).unwrap();
    d.delete(1..4).unwrap();
    assert_eq!(d.text(), "aef\n");
    let spans = &d.snapshot()[0].spans;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].marks, bold());
}

#[test]
fn delete_never_removes_the_final_newline() {
    let d = VeilDoc::new();
    d.insert(0, "abc", Marks::default()).unwrap();
    d.delete(1..d.len()).unwrap();
    assert_eq!(d.text(), "a\n");
    d.delete(1..2).unwrap();
    assert_eq!(d.text(), "a\n");
}

#[test]
fn toggle_turns_on_when_any_char_lacks_the_mark() {
    let d = VeilDoc::new();
    d.insert(0, "abcd", Marks::default()).unwrap();
    d.toggle_mark(0..2, Mark::Bold).unwrap();
    // "ab" bold, "cd" not: toggling the whole word turns it on everywhere.
    d.toggle_mark(0..4, Mark::Bold).unwrap();
    let spans = &d.snapshot()[0].spans;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].marks, bold());
    // Now all bold: toggling turns it off.
    d.toggle_mark(0..4, Mark::Bold).unwrap();
    assert_eq!(d.snapshot()[0].spans[0].marks, Marks::default());
}

#[test]
fn toggle_preserves_other_marks() {
    let d = VeilDoc::new();
    d.insert(
        0,
        "abc",
        Marks {
            italic: true,
            ..Default::default()
        },
    )
    .unwrap();
    d.toggle_mark(0..3, Mark::Bold).unwrap();
    d.toggle_mark(0..3, Mark::Strike).unwrap();
    d.toggle_mark(0..3, Mark::Bold).unwrap();
    assert_eq!(
        d.snapshot()[0].spans[0].marks,
        Marks {
            italic: true,
            strike: true,
            ..Default::default()
        }
    );
}

#[test]
fn toggle_covering_the_final_newline_leaves_it_unmarked() {
    let d = VeilDoc::new();
    d.insert(0, "ab", Marks::default()).unwrap();
    d.toggle_mark(0..d.len(), Mark::Code).unwrap();
    let blocks = d.snapshot();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].spans.len(), 1);
    assert!(blocks[0].spans[0].marks.code);
    assert_eq!(blocks[0].attrs, Default::default());
}

#[test]
fn marks_at_reads_previous_char_and_falls_back_at_line_start() {
    let d = VeilDoc::new();
    d.insert(0, "ab", bold()).unwrap();
    d.insert(2, "cd", Marks::default()).unwrap();
    assert!(d.marks_at(1).bold);
    assert!(d.marks_at(2).bold);
    assert!(!d.marks_at(3).bold);
    // Start of line: the char after.
    assert!(d.marks_at(0).bold);
    // Out of range / mid-character / empty: default, never a panic.
    assert_eq!(d.marks_at(99), Marks::default());
    assert_eq!(VeilDoc::new().marks_at(0), Marks::default());
    let m = VeilDoc::new();
    m.insert(0, "é", bold()).unwrap();
    assert_eq!(m.marks_at(1), Marks::default());
}
