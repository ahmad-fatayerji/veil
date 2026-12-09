//! Task 4: undo, sync helpers and convergence between peers.

use proptest::prelude::*;
use std::sync::{Arc, Mutex};
use veil_doc::{BlockKind, Mark, Marks, VeilDoc};

/// Sends everything `to` is missing from `from`.
fn sync(from: &VeilDoc, to: &VeilDoc) {
    let diff = from.export_since(&to.version()).unwrap();
    to.import(&diff).unwrap();
}

fn sync_both(a: &VeilDoc, b: &VeilDoc) {
    sync(a, b);
    sync(b, a);
}

/// Every character of `text` other than line breaks, sorted.
fn sorted_chars(text: &str) -> Vec<char> {
    let mut chars: Vec<char> = text.chars().filter(|&c| c != '\n').collect();
    chars.sort_unstable();
    chars
}

#[test]
fn undo_only_reverts_local_edits() {
    let a = VeilDoc::new();
    let b = VeilDoc::new();
    a.insert(0, "mine", Marks::default()).unwrap();
    a.stop_capturing();
    sync(&a, &b);
    b.insert(b.len(), " theirs", Marks::default()).unwrap();
    sync(&b, &a);
    assert_eq!(a.text(), "mine theirs\n");

    assert!(a.undo());
    assert_eq!(a.text(), " theirs\n");
    assert!(a.redo());
    assert_eq!(a.text(), "mine theirs\n");

    // The collaborator's edit is never on A's undo stack.
    assert!(a.undo());
    assert!(!a.undo());
    assert_eq!(a.text(), " theirs\n");
}

#[test]
fn undo_and_redo_with_nothing_to_do_return_false() {
    let d = VeilDoc::new();
    assert!(!d.undo());
    assert!(!d.redo());
}

#[test]
fn stop_capturing_separates_undo_steps() {
    let d = VeilDoc::new();
    d.insert(0, "ab", Marks::default()).unwrap();
    d.stop_capturing();
    d.insert(2, "cd", Marks::default()).unwrap();
    assert!(d.undo());
    assert_eq!(d.text(), "ab\n");
    assert!(d.undo());
    assert_eq!(d.text(), "\n");
}

#[test]
fn edits_within_the_capture_window_undo_together() {
    let d = VeilDoc::new();
    d.insert(0, "ab", Marks::default()).unwrap();
    d.insert(2, "cd", Marks::default()).unwrap();
    assert!(d.undo());
    assert_eq!(d.text(), "\n");
}

#[test]
fn title_edits_are_undoable() {
    let d = VeilDoc::new();
    d.set_title("Plan");
    d.stop_capturing();
    d.set_title("Plans");
    assert!(d.undo());
    assert_eq!(d.title(), "Plan");
    assert!(d.redo());
    assert_eq!(d.title(), "Plans");
}

#[test]
fn applying_a_bad_update_is_an_error() {
    let d = VeilDoc::new();
    assert!(d.import(&[0xff, 0xff, 0xff]).is_err());
    assert!(d.export_since(&[0xff, 0xff, 0xff]).is_err());
}

#[test]
fn observed_updates_replay_onto_a_peer() {
    let a = VeilDoc::new();
    let b = Arc::new(VeilDoc::new());
    let seen = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = seen.clone();
    let sub = a.observe_local_updates(move |u| sink.lock().unwrap().push(u.to_vec()));

    a.insert(0, "hé", Marks::default()).unwrap();
    a.set_title("T");
    let local_count = seen.lock().unwrap().len();
    let other = VeilDoc::new();
    sync(&a, &other);
    other.insert(other.len(), "!", Marks::default()).unwrap();
    sync(&other, &a);

    let updates = seen.lock().unwrap().clone();
    assert!(updates.len() >= 3);
    assert_eq!(updates.len(), local_count);
    for u in &updates {
        b.import(u).unwrap();
    }
    assert_eq!(b.text(), "hé\n");
    assert_eq!(a.text(), "hé!\n");
    assert_eq!(b.title(), "T");

    drop(sub);
    let before = seen.lock().unwrap().len();
    a.insert(0, "x", Marks::default()).unwrap();
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[test]
fn peer_id_is_the_loro_peer_id() {
    let d = VeilDoc::with_peer_id(42);
    assert_eq!(d.peer_id(), 42);
    let awareness_doc = loro::LoroDoc::new();
    awareness_doc.set_peer_id(d.peer_id()).unwrap();
    assert_eq!(awareness_doc.peer_id(), 42);

    let fresh = VeilDoc::new();
    awareness_doc.set_peer_id(fresh.peer_id()).unwrap();
    assert_eq!(awareness_doc.peer_id(), fresh.peer_id());
}

#[test]
fn concurrent_enter_same_line_converges() {
    let a = VeilDoc::new();
    a.insert(0, "abcd", Marks::default()).unwrap();
    let b = VeilDoc::new();
    sync(&a, &b);

    a.split_block(2).unwrap();
    b.split_block(2).unwrap();
    sync_both(&a, &b);

    assert_eq!(a.text(), b.text());
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(sorted_chars(&a.text()), vec!['a', 'b', 'c', 'd']);
    assert!(a.text().ends_with('\n'));
}

#[test]
fn concurrent_backspace_same_line_converges() {
    let a = VeilDoc::new();
    a.insert(0, "abcd", Marks::default()).unwrap();
    a.split_block(2).unwrap();
    let b = VeilDoc::new();
    sync(&a, &b);

    assert_eq!(a.join_backward(3).unwrap(), 2);
    assert_eq!(b.join_backward(3).unwrap(), 2);
    sync_both(&a, &b);

    assert_eq!(a.text(), "abcd\n");
    assert_eq!(a.snapshot(), b.snapshot());
}

#[test]
fn concurrent_join_and_format_converge() {
    let a = VeilDoc::new();
    a.insert(0, "one", Marks::default()).unwrap();
    a.split_block(3).unwrap();
    a.insert(4, "two", Marks::default()).unwrap();
    let b = VeilDoc::new();
    sync(&a, &b);
    assert_eq!(b.text(), "one\ntwo\n");

    a.join_backward(4).unwrap();
    b.set_block_kind(4..4, BlockKind::Bullet).unwrap();
    sync_both(&a, &b);

    assert_eq!(a.text(), b.text());
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(sorted_chars(&a.text()), sorted_chars("onetwo"));
}

#[test]
fn fresh_docs_editing_before_sync_converge() {
    let a = VeilDoc::new();
    let b = VeilDoc::new();
    a.insert(0, "a", Marks::default()).unwrap();
    b.insert(0, "b", Marks::default()).unwrap();
    sync_both(&a, &b);
    assert_eq!(a.snapshot(), b.snapshot());
    // Each peer materialized its own line ending: two lines, nothing lost.
    assert_eq!(a.snapshot().len(), 2);
    assert_eq!(sorted_chars(&a.text()), vec!['a', 'b']);
}

#[test]
fn remote_body_without_final_newline_is_tolerated_not_repaired() {
    let raw = loro::LoroDoc::new();
    raw.get_text(veil_doc::DOCUMENT_TEXT)
        .insert_utf8(0, "ab\ncd")
        .unwrap();

    let d = VeilDoc::new();
    let update = raw.export(loro::ExportMode::Snapshot).unwrap();
    d.import(&update).unwrap();
    assert_eq!(d.text(), "ab\ncd"); // applying never repairs remote state
    let blocks = d.snapshot();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[1].spans[0].text, "cd");
    assert_eq!((blocks[1].start, blocks[1].end), (3, 5));

    // Local ops on such a body still work and never panic.
    d.insert(d.len(), "!", Marks::default()).unwrap();
    d.split_block(d.len()).unwrap();
    d.set_block_kind(0..d.len(), BlockKind::Bullet).unwrap();
    d.join_backward(3).unwrap();
    d.snapshot();
}

/// One thread applies a peer's updates while another edits, undoes, redoes
/// and ends undo steps locally on the same doc. No panic, no deadlock, and
/// the two docs converge.
#[test]
fn import_during_local_op_never_panics() {
    use std::sync::mpsc;
    use std::thread;

    let shared = Arc::new(VeilDoc::new());
    shared.insert(0, "start", Marks::default()).unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let sub = shared.observe_local_updates(move |u| {
        let _ = tx.send(u.to_vec());
    });

    let remote = {
        let shared = shared.clone();
        thread::spawn(move || {
            let peer = VeilDoc::new();
            sync(&shared, &peer);
            for i in 0..300 {
                peer.insert(peer.len(), "R", Marks::default()).unwrap();
                if i % 7 == 0 {
                    peer.split_block(peer.len()).unwrap();
                }
                sync(&peer, &shared);
                if i % 5 == 0 {
                    sync(&shared, &peer);
                }
            }
            peer
        })
    };
    let local = {
        let shared = shared.clone();
        thread::spawn(move || {
            for i in 0..300 {
                shared.insert(0, "l", Marks::default()).unwrap();
                match i % 4 {
                    0 => shared.stop_capturing(),
                    1 => {
                        shared.undo();
                    }
                    2 => {
                        shared.redo();
                    }
                    _ => shared.set_title(&format!("t{i}")),
                }
            }
        })
    };
    local.join().expect("local thread panicked");
    let peer = remote.join().expect("remote thread panicked");
    drop(sub);

    sync_both(&shared, &peer);
    assert_eq!(shared.text(), peer.text());
    assert_eq!(shared.snapshot(), peer.snapshot());
    assert_eq!(shared.title(), peer.title());
    assert!(shared.text().ends_with('\n'));
    assert_eq!(peer.text().matches('R').count(), 300);
    // Every observed update replays into an equal doc.
    let replay = VeilDoc::new();
    for u in rx.try_iter() {
        replay.import(&u).unwrap();
    }
    // Updates written before subscribing ("start") are missing; send them.
    sync(&shared, &replay);
    assert_eq!(replay.text(), shared.text());
}

// ------------------------------------------------------------ proptest

#[derive(Clone, Debug)]
enum Op {
    Insert { at: usize, text: String, bold: bool },
    Delete { a: usize, b: usize },
    ToggleMark { a: usize, b: usize, mark: Mark },
    SetBlockKind { a: usize, b: usize, kind: BlockKind },
    SplitBlock { at: usize },
    JoinBackward { line: usize },
    ToggleTask { at: usize },
    Indent { at: usize },
    Quote { at: usize },
    Rule { at: usize },
    Undo,
    Redo,
}

fn op() -> impl Strategy<Value = Op> {
    let sel = any::<usize>();
    let mark = prop_oneof![
        Just(Mark::Bold),
        Just(Mark::Italic),
        Just(Mark::Strike),
        Just(Mark::Code)
    ];
    let kind = prop_oneof![
        Just(BlockKind::Paragraph),
        (1u8..=3).prop_map(BlockKind::Heading),
        Just(BlockKind::Bullet),
        Just(BlockKind::Ordered),
        any::<bool>().prop_map(|checked| BlockKind::Task { checked }),
        Just(BlockKind::CodeBlock {
            language: "rs".into()
        }),
    ];
    prop_oneof![
        4 => (sel, "[a-c é日😀\u{2028}]{1,3}", any::<bool>())
            .prop_map(|(at, text, bold)| Op::Insert { at, text, bold }),
        2 => (sel, sel).prop_map(|(a, b)| Op::Delete { a, b }),
        1 => (sel, sel, mark).prop_map(|(a, b, mark)| Op::ToggleMark { a, b, mark }),
        2 => (sel, sel, kind).prop_map(|(a, b, kind)| Op::SetBlockKind { a, b, kind }),
        3 => sel.prop_map(|at| Op::SplitBlock { at }),
        3 => sel.prop_map(|line| Op::JoinBackward { line }),
        1 => sel.prop_map(|at| Op::ToggleTask { at }),
        1 => sel.prop_map(|at| Op::Indent { at }),
        1 => sel.prop_map(|at| Op::Quote { at }),
        1 => sel.prop_map(|at| Op::Rule { at }),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

/// One local op on a peer, optionally followed by a one-way sync `(from, to)`.
type Step = (usize, Op, Option<(usize, usize)>);

/// 200 ops for each of the 3 peers in random order, each optionally
/// followed by a one-way sync between two random peers.
fn schedule() -> impl Strategy<Value = Vec<Step>> {
    let peers = Just((0..600).map(|i| i % 3).collect::<Vec<usize>>()).prop_shuffle();
    let sync = prop_oneof![
        7 => Just(None),
        1 => (0usize..3, 0usize..3).prop_map(Some),
    ];
    let ops = prop::collection::vec((op(), sync), 600);
    (peers, ops).prop_map(|(peers, ops)| {
        peers
            .into_iter()
            .zip(ops)
            .map(|(peer, (op, sync))| (peer, op, sync))
            .collect()
    })
}

/// Maps a selector onto one of the char boundaries `0..=len` of `s`.
fn boundary(s: &str, sel: usize) -> usize {
    let mut bounds: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    bounds.push(s.len());
    bounds[sel % bounds.len()]
}

fn range(s: &str, a: usize, b: usize) -> std::ops::Range<usize> {
    let (a, b) = (boundary(s, a), boundary(s, b));
    a.min(b)..a.max(b)
}

fn apply(d: &VeilDoc, op: &Op) {
    let s = d.text();
    match op {
        Op::Insert { at, text, bold } => {
            let marks = Marks {
                bold: *bold,
                ..Default::default()
            };
            d.insert(boundary(&s, *at), text, marks).unwrap();
        }
        Op::Delete { a, b } => d.delete(range(&s, *a, *b)).unwrap(),
        Op::ToggleMark { a, b, mark } => d.toggle_mark(range(&s, *a, *b), *mark).unwrap(),
        Op::SetBlockKind { a, b, kind } => {
            d.set_block_kind(range(&s, *a, *b), kind.clone()).unwrap()
        }
        Op::SplitBlock { at } => {
            d.split_block(boundary(&s, *at)).unwrap();
        }
        Op::JoinBackward { line } => {
            let blocks = d.snapshot();
            let start = blocks[line % blocks.len()].start;
            d.join_backward(start).unwrap();
        }
        Op::ToggleTask { at } => d.toggle_task(boundary(&s, *at)).unwrap(),
        Op::Indent { at } => {
            let at = boundary(&s, *at);
            d.indent(at..at, 1).unwrap();
        }
        Op::Quote { at } => {
            let at = boundary(&s, *at);
            d.toggle_quote(at..at).unwrap();
        }
        Op::Rule { at } => {
            d.insert_rule(boundary(&s, *at)).unwrap();
        }
        Op::Undo => {
            d.undo();
        }
        Op::Redo => {
            d.redo();
        }
    }
}

fn assert_index_matches(doc: &VeilDoc) -> Result<(), TestCaseError> {
    let snapshot = doc.snapshot();
    prop_assert_eq!(doc.blocks(0..doc.line_count()), &snapshot[..]);
    let text = doc.text();
    for block in &snapshot {
        let spans: String = block.spans.iter().map(|span| span.text.as_str()).collect();
        prop_assert_eq!(text.get(block.start..block.end), Some(spans.as_str()));
        if block.end < text.len() {
            prop_assert_eq!(text.as_bytes()[block.end], b'\n');
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        max_shrink_iters: 2_000,
        failure_persistence: None,
        // Fixed inputs and peer IDs keep failures reproducible.
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x7665_696c),
        ..ProptestConfig::default()
    })]

    #[test]
    fn random_ops_converge(steps in schedule()) {
        let docs = [
            VeilDoc::with_peer_id(1),
            VeilDoc::with_peer_id(2),
            VeilDoc::with_peer_id(3),
        ];
        for (peer, op, link) in &steps {
            apply(&docs[*peer], op);
            assert_index_matches(&docs[*peer])?;
            if let Some((from, to)) = *link {
                if from != to {
                    sync(&docs[from], &docs[to]);
                    assert_index_matches(&docs[to])?;
                }
            }
        }
        // Full mesh, twice: every doc ends up with every update.
        for _ in 0..2 {
            for from in 0..3 {
                for to in 0..3 {
                    if from != to {
                        sync(&docs[from], &docs[to]);
                    }
                }
            }
        }
        let text = docs[0].text();
        let snapshot = docs[0].snapshot();
        for d in &docs[1..] {
            prop_assert_eq!(&d.text(), &text);
            prop_assert_eq!(&d.snapshot(), &snapshot);
        }
        prop_assert!(text.is_empty() || text.ends_with('\n'), "body lost its final line break");
    }
}

#[test]
fn veil_doc_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<VeilDoc>();
}

#[test]
fn blocks_range_matches_snapshot_slice() {
    let doc = VeilDoc::new();
    veil_doc::load_markdown(&doc, "first\n\n## **middle**\n\n> last", "example.md");
    let full = doc.snapshot();
    assert_eq!(doc.blocks(1..3), full[1..3]);
    assert_eq!(doc.blocks(2..usize::MAX), full[2..]);
}

#[test]
fn cursor_survives_remote_insert_before_it() {
    let a = VeilDoc::new();
    let b = VeilDoc::new();
    a.insert(0, "\u{00e9}abc", Marks::default()).unwrap();
    sync(&a, &b);
    let cursor = a.cursor_at(3, true);
    assert_eq!(a.resolve_cursor(&cursor), Some(3));

    b.insert(0, "\u{1f600}", Marks::default()).unwrap();
    sync(&b, &a);
    assert_eq!(a.resolve_cursor(&cursor), Some(7));
    assert_eq!(a.resolve_cursor(&[255]), None);
}

#[test]
fn observe_changes_reports_exact_lines() {
    let local = VeilDoc::new();
    let remote = VeilDoc::new();
    local.insert(0, "abcd", Marks::default()).unwrap();
    sync(&local, &remote);
    let changes = Arc::new(Mutex::new(Vec::new()));
    let sink = changes.clone();
    let _subscription = local.observe_changes(move |changes| {
        sink.lock().unwrap().extend_from_slice(changes);
    });

    local.insert(2, "X", Marks::default()).unwrap();
    local.split_block(2).unwrap();
    local.join_backward(3).unwrap();
    sync(&local, &remote);
    remote.insert(1, "Y", Marks::default()).unwrap();
    sync(&remote, &local);

    use veil_doc::ChangedLines;
    assert_eq!(
        *changes.lock().unwrap(),
        [
            ChangedLines {
                start: 0,
                old_count: 1,
                new_count: 1
            },
            ChangedLines {
                start: 0,
                old_count: 1,
                new_count: 2
            },
            ChangedLines {
                start: 0,
                old_count: 2,
                new_count: 1
            },
            ChangedLines {
                start: 0,
                old_count: 1,
                new_count: 1
            },
        ]
    );
}

#[test]
fn cursor_affinity_at_remote_insertion() {
    let a = VeilDoc::new();
    let b = VeilDoc::new();
    a.insert(0, "abcd", Marks::default()).unwrap();
    sync(&a, &b);
    let left = a.cursor_at(2, false);
    let right = a.cursor_at(2, true);
    assert_eq!(a.resolve_cursor(&left), Some(2));
    assert_eq!(a.resolve_cursor(&right), Some(2));
    b.insert(2, "X", Marks::default()).unwrap();
    sync(&b, &a);
    assert_eq!(a.resolve_cursor(&left), Some(2));
    assert_eq!(a.resolve_cursor(&right), Some(3));
}

#[test]
fn concurrent_bold_and_typing_at_edge() {
    // When the insert and mark anchors are concurrent, Loro orders
    // them deterministically. Exercise both sides of that order.
    for (a_id, b_id, c_id, expected) in [(2, 3, 1, "abcx"), (1, 2, 3, "abc")] {
        let a = VeilDoc::with_peer_id(a_id);
        let b = VeilDoc::with_peer_id(b_id);
        let c = VeilDoc::with_peer_id(c_id);
        a.insert(0, "abcd", Marks::default()).unwrap();
        sync(&a, &b);
        sync(&a, &c);

        a.toggle_mark(0..3, Mark::Bold).unwrap();
        b.toggle_mark(1..3, Mark::Bold).unwrap();
        c.insert(3, "x", Marks::default()).unwrap();
        sync_both(&a, &b);
        sync_both(&a, &c);
        sync(&a, &b);

        let blocks = a.snapshot();
        assert_eq!(a.text(), "abcxd\n");
        assert_eq!(blocks[0].spans[0].text, expected);
        assert!(blocks[0].spans[0].marks.bold);
        assert_eq!(b.snapshot(), blocks);
        assert_eq!(c.snapshot(), blocks);
    }
}
