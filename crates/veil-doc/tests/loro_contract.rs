use loro::{ExpandType, ExportMode, LoroDoc, LoroText, StyleConfig, StyleConfigMap, TextDelta};
use veil_doc::DOCUMENT_TEXT;

fn document(extra_key: Option<&str>) -> LoroDoc {
    let mut styles = StyleConfigMap::new();
    for key in ["bold", "italic", "strike"] {
        styles.insert(key.into(), StyleConfig::new().expand(ExpandType::After));
    }
    for key in [
        "code",
        "header",
        "list",
        "indent",
        "blockquote",
        "code-block",
        "rule",
    ]
    .into_iter()
    .chain(extra_key)
    {
        styles.insert(key.into(), StyleConfig::new().expand(ExpandType::None));
    }
    let doc = LoroDoc::new();
    doc.config_text_style(styles);
    doc
}

fn has_mark(text: &LoroText, at: usize, key: &str) -> bool {
    text.slice_delta(at, at + 1, loro::cursor::PosType::Bytes)
        .unwrap()
        .iter()
        .any(|delta| {
            matches!(
                delta,
                TextDelta::Insert { attributes: Some(attrs), .. } if attrs.contains_key(key)
            )
        })
}

#[test]
fn expand_rules_match_config() {
    let doc = document(None);
    let text = doc.get_text(DOCUMENT_TEXT);
    text.insert_utf8(0, "a b\n").unwrap();
    text.mark_utf8(0..1, "bold", true).unwrap();
    text.mark_utf8(2..3, "code", true).unwrap();
    text.mark_utf8(3..4, "header", 2_i64).unwrap();
    doc.commit();

    text.insert_utf8(3, "y").unwrap();
    text.insert_utf8(1, "x").unwrap();

    assert_eq!(text.to_string(), "ax by\n");
    assert!(has_mark(&text, 1, "bold"));
    assert!(!has_mark(&text, 4, "code"));
    assert!(!has_mark(&text, 4, "header"));
    assert!(has_mark(&text, 5, "header"));
}

#[test]
fn unknown_mark_survives_import_and_known_mark_edit() {
    let foreign = document(Some("comment"));
    let text = foreign.get_text(DOCUMENT_TEXT);
    text.insert_utf8(0, "ab\n").unwrap();
    text.mark_utf8(0..2, "comment", "note").unwrap();
    let snapshot = foreign.export(ExportMode::Snapshot).unwrap();

    let local = document(None);
    local.import(&snapshot).unwrap();
    let text = local.get_text(DOCUMENT_TEXT);
    text.mark_utf8(0..2, "bold", true).unwrap();
    text.insert_utf8(0, "x").unwrap();
    let snapshot = local.export(ExportMode::Snapshot).unwrap();

    foreign.import(&snapshot).unwrap();
    let text = foreign.get_text(DOCUMENT_TEXT);
    assert_eq!(text.to_string(), "xab\n");
    assert!(has_mark(&text, 1, "comment"));
    assert!(has_mark(&text, 2, "comment"));
    assert!(has_mark(&text, 1, "bold"));
}

#[test]
fn concurrent_bold_and_typing_at_edge() {
    let source = document(None);
    source
        .get_text(DOCUMENT_TEXT)
        .insert_utf8(0, "abcd\n")
        .unwrap();
    let base = source.export(ExportMode::Snapshot).unwrap();

    let peers = [document(None), document(None), document(None)];
    for (index, peer) in peers.iter().enumerate() {
        peer.set_peer_id([2, 3, 1][index]).unwrap();
    }
    for peer in &peers {
        peer.import(&base).unwrap();
    }

    peers[0]
        .get_text(DOCUMENT_TEXT)
        .mark_utf8(0..3, "bold", true)
        .unwrap();
    peers[1]
        .get_text(DOCUMENT_TEXT)
        .mark_utf8(1..3, "bold", true)
        .unwrap();
    peers[2]
        .get_text(DOCUMENT_TEXT)
        .insert_utf8(3, "x")
        .unwrap();

    let snapshots = peers
        .each_ref()
        .map(|peer| peer.export(ExportMode::Snapshot).unwrap());
    for peer in &peers {
        for snapshot in &snapshots {
            peer.import(snapshot).unwrap();
        }
        let text = peer.get_text(DOCUMENT_TEXT);
        assert_eq!(text.to_string(), "abcxd\n");
        assert!(has_mark(&text, 3, "bold"));
        assert!(!has_mark(&text, 4, "bold"));
    }
}

#[test]
fn native_text_events_count_unicode_scalars() {
    use loro::{event::Diff, ContainerTrait};
    use std::sync::mpsc;

    let doc = document(None);
    let text = doc.get_text(DOCUMENT_TEXT);
    text.insert_utf8(0, "é😀\n").unwrap();
    doc.commit();

    let (send, receive) = mpsc::channel();
    let _subscription = doc.subscribe(
        &text.id(),
        std::sync::Arc::new(move |event| {
            for change in event.events {
                if let Diff::Text(delta) = change.diff {
                    send.send(delta).unwrap();
                }
            }
        }),
    );
    text.insert_utf8(6, "x").unwrap();
    doc.commit();

    let delta = receive.try_recv().unwrap();
    assert!(matches!(
        delta.as_slice(),
        [TextDelta::Retain { retain: 2, .. }, TextDelta::Insert { insert, .. }] if insert == "x"
    ));
}
