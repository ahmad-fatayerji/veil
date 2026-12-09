use std::time::{Duration, Instant};

use veil_doc::{apply_markdown, load_markdown, Mark, Marks, VeilDoc};

const SAMPLES: usize = 21;

fn source(lines: usize) -> String {
    let mut source = String::new();
    for line in 0..lines {
        match line % 5 {
            0 => source.push_str("## "),
            1 => source.push_str("- "),
            _ => {}
        }
        source.push_str(&format!(
            "Paragraph {line:06} with **bold** and plain words here.\n\n"
        ));
    }
    source
}

fn document(markdown: &str) -> VeilDoc {
    let doc = VeilDoc::new();
    load_markdown(&doc, markdown, "bench.md");
    doc
}

fn median(mut sample: impl FnMut() -> Duration) -> Duration {
    let mut samples: Vec<_> = (0..SAMPLES).map(|_| sample()).collect();
    samples.sort_unstable();
    samples[SAMPLES / 2]
}

fn timed(op: impl FnOnce()) -> Duration {
    let start = Instant::now();
    op();
    start.elapsed()
}

fn budget(name: &str, observed: Duration, target: Duration) {
    eprintln!("{name}: {observed:?}");
    assert!(
        observed <= target * 3,
        "{name}: {observed:?} exceeded {:?} with CI headroom",
        target * 3
    );
}

fn edit_measurements(doc: &VeilDoc) -> [Duration; 7] {
    let typing = median(|| {
        let duration = timed(|| doc.insert(2, "x", Marks::default()).unwrap());
        doc.delete(2..3).unwrap();
        duration
    });
    let deletion = median(|| {
        doc.insert(2, "x", Marks::default()).unwrap();
        timed(|| doc.delete(2..3).unwrap())
    });
    let split = median(|| {
        doc.stop_capturing();
        let duration = timed(|| {
            doc.split_block(2).unwrap();
        });
        doc.stop_capturing();
        doc.undo();
        doc.stop_capturing();
        duration
    });
    let join = median(|| {
        doc.stop_capturing();
        let line = doc.split_block(2).unwrap();
        doc.stop_capturing();
        let duration = timed(|| {
            doc.join_backward(line).unwrap();
        });
        doc.stop_capturing();
        doc.undo();
        doc.undo();
        doc.stop_capturing();
        duration
    });
    let toggle = median(|| timed(|| doc.toggle_mark(2..4, Mark::Italic).unwrap()));
    let marks = median(|| {
        timed(|| {
            std::hint::black_box(doc.marks_at(2));
        })
    });
    let block = median(|| {
        timed(|| {
            std::hint::black_box(doc.block_at(2));
        })
    });
    [typing, deletion, split, join, toggle, marks, block]
}

#[test]
#[ignore = "release performance budget"]
fn editing_budgets_and_scaling() {
    let small_source = source(10_000);
    let large_source = source(100_000);
    let small = document(&small_source);
    let large = document(&large_source);
    assert_eq!(large.line_count(), 100_000);

    let names = [
        "typing", "delete", "split", "join", "toggle", "marks_at", "block_at",
    ];
    let small_times = edit_measurements(&small);
    let large_times = edit_measurements(&large);
    for (i, name) in names.into_iter().enumerate() {
        let limit = if i < 5 {
            Duration::from_millis(1)
        } else {
            Duration::from_micros(50)
        };
        budget(name, large_times[i], limit);
        eprintln!("  10k: {:?}", small_times[i]);
        assert!(
            large_times[i] < small_times[i] * 3,
            "{name}: 10k {:?}, 100k {:?}",
            small_times[i],
            large_times[i]
        );
    }

    let peer = VeilDoc::new();
    peer.import(&large.export_snapshot()).unwrap();
    let remote = median(|| {
        let version = large.version();
        peer.insert(2, "x", Marks::default()).unwrap();
        let update = peer.export_since(&version).unwrap();
        timed(|| large.import(&update).unwrap())
    });
    budget("remote keystroke", remote, Duration::from_millis(2));
}

#[test]
#[ignore = "release performance budget"]
fn markdown_budgets() {
    let markdown = source(100_000);
    let doc = document(&markdown);
    let edited = markdown.replacen("Paragraph 050000", "Edited 050000", 1);
    let mut changed = false;
    let apply = median(|| {
        let next = if changed { &markdown } else { &edited };
        changed = !changed;
        timed(|| apply_markdown(&doc, next))
    });
    eprintln!("Markdown apply: {apply:?}");
    let load = median(|| {
        let start = Instant::now();
        let doc = document(&markdown);
        let elapsed = start.elapsed();
        std::hint::black_box(doc);
        elapsed
    });
    eprintln!("Markdown load: {load:?}");
    budget("Markdown apply", apply, Duration::from_millis(20));
    budget("Markdown load", load, Duration::from_secs(1));
}
