use veil_doc::{Block, BlockAttrs, BlockKind, VeilDoc};

#[test]
fn new_doc_is_one_empty_paragraph() {
    let d = VeilDoc::new();
    assert_eq!(d.text(), "\n");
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
