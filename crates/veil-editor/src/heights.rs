//! Per-line heights with running totals, so y ↔ line lookups and splices stay
//! O(log n) on very long documents.

use std::ops::Range;

use std::cmp::Ordering;

use sum_tree::{Bias, ContextLessSummary, Item, SeekTarget, SumTree};

#[derive(Clone, Copy, Debug)]
struct Line {
    height: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Totals {
    lines: usize,
    height: f32,
}

impl ContextLessSummary for Totals {
    fn zero() -> Self {
        Self::default()
    }

    fn add_summary(&mut self, other: &Self) {
        self.lines += other.lines;
        self.height += other.height;
    }
}

impl Item for Line {
    type Summary = Totals;

    fn summary(&self, (): ()) -> Totals {
        Totals {
            lines: 1,
            height: self.height,
        }
    }
}

/// Seek target: a line count.
#[derive(Clone, Copy, Debug)]
struct LineCount(usize);

/// Seek target: a height.
#[derive(Clone, Copy, Debug)]
struct Height(f32);

impl SeekTarget<'_, Totals, Totals> for LineCount {
    fn cmp(&self, cursor: &Totals, (): ()) -> Ordering {
        self.0.cmp(&cursor.lines)
    }
}

impl SeekTarget<'_, Totals, Totals> for Height {
    fn cmp(&self, cursor: &Totals, (): ()) -> Ordering {
        self.0.total_cmp(&cursor.height)
    }
}

/// Heights of every document line, in pixels (as `f32`).
pub(crate) struct LineHeights {
    tree: SumTree<Line>,
}

impl LineHeights {
    pub(crate) fn new(lines: usize, estimate: f32) -> Self {
        Self {
            tree: SumTree::from_iter((0..lines).map(|_| Line { height: estimate }), ()),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.tree.summary().lines
    }

    pub(crate) fn total(&self) -> f32 {
        self.tree.summary().height
    }

    /// Replaces `lines` with `new_count` lines of height `estimate`.
    pub(crate) fn splice(&mut self, lines: Range<usize>, new_count: usize, estimate: f32) {
        let mut cursor = self.tree.cursor::<Totals>(());
        let mut tree = cursor.slice(&LineCount(lines.start), Bias::Right);
        tree.extend((0..new_count).map(|_| Line { height: estimate }), ());
        cursor.seek_forward(&LineCount(lines.end), Bias::Right);
        tree.append(cursor.suffix(), ());
        drop(cursor);
        self.tree = tree;
    }

    pub(crate) fn height(&self, line: usize) -> f32 {
        let mut cursor = self.tree.cursor::<Totals>(());
        cursor.seek(&LineCount(line), Bias::Right);
        cursor.item().map_or(0., |item| item.height)
    }

    pub(crate) fn set(&mut self, line: usize, height: f32) {
        if line < self.len() && self.height(line) != height {
            self.splice(line..line + 1, 1, height);
        }
    }

    /// Top of `line`; `len()` gives the total height.
    pub(crate) fn y_of(&self, line: usize) -> f32 {
        let mut cursor = self.tree.cursor::<Totals>(());
        cursor.seek(&LineCount(line), Bias::Right);
        cursor.start().height
    }

    /// The line containing `y`, clamped to the document.
    pub(crate) fn line_at(&self, y: f32) -> usize {
        let len = self.len();
        if len == 0 || y <= 0. {
            return 0;
        }
        let mut cursor = self.tree.cursor::<Totals>(());
        cursor.seek(&Height(y), Bias::Right);
        cursor.start().lines.min(len - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn y_and_line_lookups_use_running_totals() {
        let mut heights = LineHeights::new(5, 10.);
        heights.set(2, 30.);
        assert_eq!(heights.total(), 70.);
        assert_eq!(heights.y_of(0), 0.);
        assert_eq!(heights.y_of(3), 50.);
        assert_eq!(heights.y_of(5), 70.);
        assert_eq!(heights.line_at(0.), 0);
        assert_eq!(heights.line_at(19.9), 1);
        assert_eq!(heights.line_at(20.), 2);
        assert_eq!(heights.line_at(49.), 2);
        assert_eq!(heights.line_at(50.), 3);
        assert_eq!(heights.line_at(1000.), 4);
    }

    #[test]
    fn splice_replaces_a_range() {
        let mut heights = LineHeights::new(4, 10.);
        heights.set(3, 40.);
        heights.splice(1..3, 3, 5.);
        assert_eq!(heights.len(), 5);
        assert_eq!(heights.total(), 10. + 15. + 40.);
        assert_eq!(heights.height(4), 40.);
        heights.splice(0..5, 0, 5.);
        assert_eq!(heights.len(), 0);
        assert_eq!(heights.line_at(10.), 0);
    }
}
