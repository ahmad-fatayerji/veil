//! What the editor relies on from veil-doc's change notifications.

use std::sync::{Arc, Mutex};

use veil_doc::{BlockKind, ChangedLines, Mark, Marks, VeilDoc};

fn recorder(doc: &VeilDoc) -> (Arc<Mutex<Vec<ChangedLines>>>, veil_doc::UpdateSubscription) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let subscription =
        doc.observe_changes(move |changes| sink.lock().unwrap().extend_from_slice(changes));
    (seen, subscription)
}

/// Some reported change spans `line` in the document it was reported for.
fn covers(changes: &[ChangedLines], line: usize) -> bool {
    changes
        .iter()
        .any(|c| (c.start..c.start + c.new_count.max(1)).contains(&line))
}

fn doc_with_lines() -> VeilDoc {
    let doc = VeilDoc::new();
    doc.insert(0, "one", Marks::default()).unwrap();
    let at = doc.split_block(3).unwrap();
    doc.insert(at, "two", Marks::default()).unwrap();
    doc
}

#[test]
fn attribute_only_local_edits_report_their_line() {
    let doc = doc_with_lines();
    let (seen, _sub) = recorder(&doc);
    let second = doc.blocks(1..2)[0].start;

    doc.set_block_kind(second..second, BlockKind::Task { checked: false })
        .unwrap();
    doc.toggle_task(second).unwrap();
    doc.toggle_mark(0..3, Mark::Bold).unwrap();

    let seen = seen.lock().unwrap();
    assert!(covers(&seen, 1), "{seen:?}");
    assert!(covers(&seen, 0), "{seen:?}");
}

#[test]
fn attribute_only_imported_edits_report_their_line() {
    let host = doc_with_lines();
    let guest = VeilDoc::new();
    guest.import(&host.export_snapshot()).unwrap();
    let (seen, _sub) = recorder(&guest);
    let before = guest.version();

    let second = host.blocks(1..2)[0].start;
    host.set_block_kind(second..second, BlockKind::Task { checked: false })
        .unwrap();
    host.toggle_task(second).unwrap();
    host.toggle_mark(0..3, Mark::Italic).unwrap();
    guest.import(&host.export_since(&before).unwrap()).unwrap();

    let seen = seen.lock().unwrap();
    assert!(covers(&seen, 1), "{seen:?}");
    assert!(covers(&seen, 0), "{seen:?}");
}
