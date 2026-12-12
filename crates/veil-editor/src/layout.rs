//! Block layout: shapes the blocks around the viewport, keeps every line's
//! height in a [`LineHeights`] tree, and answers hit-testing and caret
//! geometry for the laid-out window.
//!
//! Positions are in document space: `(0, 0)` is the editor's top-left corner
//! when scrolled to the top, so they include the style's padding.

use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    ops::Range,
    sync::{Arc, Mutex},
};

use gpui::{
    point, px, size, Bounds, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString,
    StrikethroughStyle, TextRun, WindowTextSystem, WrappedLine,
};
use veil_doc::{
    Block, BlockAttrs, BlockKind, ChangedLines, Marks, UpdateSubscription, VeilDoc, HARD_BREAK,
};

use crate::{heights::LineHeights, style::EditorStyle};

/// List indentation per level: document.css:216 `padding-left: 1.5em` at the
/// 16 px body size.
pub(crate) const LIST_INDENT: f32 = 24.;
/// Quote bar width and the gap after it: document.css:260-261.
pub(crate) const QUOTE_BAR: f32 = 3.;
const QUOTE_GAP_EM: f32 = 1.;
/// Code block padding: document.css:272 `var(--space-3) var(--space-4)`.
pub(crate) const CODE_PAD_Y: f32 = 12.;
pub(crate) const CODE_PAD_X: f32 = 16.;
/// Lines fetched from the document per request while filling the window.
const CHUNK: usize = 32;
const LEVELS: usize = 9;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Marker {
    None,
    /// Bullet at an effective list level.
    Bullet(u8),
    Number(u32),
    Checkbox(bool),
    QuoteBar,
    Rule,
}

/// Where a code block line sits in its group of consecutive code lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CodeEdges {
    pub first: bool,
    pub last: bool,
}

#[derive(Clone)]
pub(crate) struct BlockLayout {
    /// This frame's block, with current absolute offsets.
    pub block: Block,
    /// Document line index.
    #[cfg_attr(not(test), allow(dead_code))]
    pub line: usize,
    /// Top of the block's box (after the gap above it).
    pub origin_y: Pixels,
    pub height: Pixels,
    /// One wrapped line per hard-break segment.
    pub lines: Arc<Vec<WrappedLine>>,
    /// Byte start of each segment, relative to `block.start`.
    pub segments: Arc<Vec<usize>>,
    pub marker: Marker,
    /// Area of the list marker or checkbox square.
    pub marker_bounds: Option<Bounds<Pixels>>,
    /// Top-left of the first text row.
    pub text_origin: Point<Pixels>,
    pub line_height: Pixels,
    pub font_size: Pixels,
    pub wrap_width: Pixels,
    pub code: Option<CodeEdges>,
}

#[derive(Clone, Default)]
pub(crate) struct DocumentLayout {
    /// The laid-out window, top to bottom.
    pub blocks: Vec<BlockLayout>,
    #[allow(dead_code)] // Plan interface; the app reads it for its own layout.
    pub width: Pixels,
    /// Height of the whole document, padding included.
    pub height: Pixels,
}

impl BlockLayout {
    fn rows(line: &WrappedLine) -> usize {
        line.wrap_boundaries().len() + 1
    }

    /// Top of segment `k`.
    pub(crate) fn segment_top(&self, k: usize) -> Pixels {
        let rows: usize = self.lines[..k].iter().map(Self::rows).sum();
        self.text_origin.y + self.line_height * rows as f32
    }

    /// Segment holding `rel` (bytes from `block.start`).
    fn segment_of(&self, rel: usize) -> usize {
        self.segments.iter().rposition(|&s| s <= rel).unwrap_or(0)
    }

    pub fn offset_for_point(&self, p: Point<Pixels>) -> usize {
        if self.marker == Marker::Rule {
            return self.block.start;
        }
        let last = self.lines.len().saturating_sub(1);
        let mut top = self.text_origin.y;
        for (k, line) in self.lines.iter().enumerate() {
            let height = self.line_height * Self::rows(line) as f32;
            if p.y < top + height || k == last {
                let y = f32::from(p.y - top).clamp(0., f32::from(height) - 0.5);
                let local = point(p.x - self.text_origin.x, px(y));
                let mut index = match line.closest_index_for_position(local, self.line_height) {
                    Ok(i) | Err(i) => i,
                }
                .min(line.len());
                // gpui answers the line's end for any x past the last glyph's
                // start; the last character's start may be nearer.
                if index == line.len() {
                    if let Some((last, _)) = line.text.char_indices().next_back() {
                        let before = line.position_for_index(last, self.line_height);
                        let after = line.position_for_index(index, self.line_height);
                        if let (Some(before), Some(after)) = (before, after) {
                            if before.y == after.y && local.x - before.x < after.x - local.x {
                                index = last;
                            }
                        }
                    }
                }
                return self.block.start + self.segments[k] + index;
            }
            top += height;
        }
        self.block.start
    }

    /// Position of the caret before byte `rel` of this block.
    fn caret_point(&self, rel: usize) -> Point<Pixels> {
        if self.lines.is_empty() || self.marker == Marker::Rule {
            return self.text_origin;
        }
        let k = self.segment_of(rel);
        let line = &self.lines[k];
        let index = (rel - self.segments[k]).min(line.len());
        let local = line
            .position_for_index(index, self.line_height)
            .unwrap_or_else(|| point(line.width(), px(0.)));
        point(self.text_origin.x + local.x, self.segment_top(k) + local.y)
    }

    fn row_right(&self) -> Pixels {
        self.text_origin.x + self.wrap_width
    }

    /// Bottom of the last text row.
    fn text_bottom(&self) -> Pixels {
        if self.marker == Marker::Rule {
            return self.origin_y + self.height;
        }
        let rows: usize = self.lines.iter().map(Self::rows).sum();
        self.text_origin.y + self.line_height * rows.max(1) as f32
    }

    fn first_row_center(&self) -> Pixels {
        self.text_origin.y + self.line_height / 2.
    }

    fn last_row_center(&self) -> Pixels {
        self.text_bottom() - self.line_height / 2.
    }
}

impl DocumentLayout {
    fn block_for_y(&self, y: Pixels) -> Option<&BlockLayout> {
        let mut prev: Option<&BlockLayout> = None;
        for block in &self.blocks {
            if y < block.origin_y {
                // In the gap above `block`: the nearer of the two.
                return Some(match prev {
                    Some(p) if y - (p.origin_y + p.height) < block.origin_y - y => p,
                    _ => block,
                });
            }
            if y < block.origin_y + block.height {
                return Some(block);
            }
            prev = Some(block);
        }
        prev
    }

    fn block_for_offset(&self, offset: usize) -> Option<&BlockLayout> {
        let first = self.blocks.first()?;
        let last = self.blocks.last()?;
        Some(
            self.blocks
                .iter()
                .find(|b| b.block.start <= offset && offset <= b.block.end)
                .unwrap_or(if offset < first.block.start {
                    first
                } else {
                    last
                }),
        )
    }

    /// Byte offset in the body nearest to `p`.
    pub fn offset_for_point(&self, p: Point<Pixels>) -> usize {
        self.block_for_y(p.y)
            .map_or(0, |block| block.offset_for_point(p))
    }

    /// Caret rectangle before `offset`. Offsets outside the laid-out window
    /// clamp to its first or last block.
    pub fn caret_bounds(&self, offset: usize) -> Bounds<Pixels> {
        let Some(block) = self.block_for_offset(offset) else {
            return Bounds::default();
        };
        let rel = offset.clamp(block.block.start, block.block.end) - block.block.start;
        Bounds::new(block.caret_point(rel), size(px(2.), block.line_height))
    }

    /// The caret as drawn: 1.2 times the font size tall (Monkeytype's
    /// caret), centred on its line. [`Self::caret_bounds`] keeps the whole
    /// line for scrolling and input.
    pub fn caret_bar(&self, offset: usize) -> Bounds<Pixels> {
        let line = self.caret_bounds(offset);
        let Some(block) = self.block_for_offset(offset) else {
            return line;
        };
        let height = (block.font_size * 1.2).min(line.size.height);
        let top = line.top() + (line.size.height - height) / 2.;
        Bounds::new(point(line.left(), top), size(line.size.width, height))
    }

    /// Highlight rectangles for `range`, including a sliver for each selected
    /// line break.
    pub fn selection_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut rects = Vec::new();
        if range.is_empty() {
            return rects;
        }
        for block in &self.blocks {
            let (start, end) = (block.block.start, block.block.end);
            if range.end < start || range.start > end {
                continue;
            }
            let lh = block.line_height;
            if block.marker == Marker::Rule {
                rects.push(Bounds::new(
                    point(block.text_origin.x, block.origin_y),
                    size(block.wrap_width, block.height),
                ));
                continue;
            }
            let (s, e) = (range.start.max(start) - start, range.end.min(end) - start);
            for k in 0..block.lines.len() {
                let seg_start = block.segments[k];
                let seg_end = seg_start + block.lines[k].len();
                if e < seg_start || s > seg_end || (s == e && s != seg_start) {
                    continue;
                }
                let a = block.caret_point(s.max(seg_start));
                let b = block.caret_point(e.min(seg_end));
                if a.y == b.y {
                    rects.push(Bounds::from_corners(a, point(b.x, b.y + lh)));
                } else {
                    rects.push(Bounds::from_corners(a, point(block.row_right(), a.y + lh)));
                    if b.y > a.y + lh {
                        rects.push(Bounds::from_corners(
                            point(block.text_origin.x, a.y + lh),
                            point(block.row_right(), b.y),
                        ));
                    }
                    rects.push(Bounds::from_corners(
                        point(block.text_origin.x, b.y),
                        point(b.x, b.y + lh),
                    ));
                }
            }
            if range.end > end {
                let at = block.caret_point(end - start);
                rects.push(Bounds::new(at, size(block.font_size * 0.4, lh)));
            }
        }
        rects
    }

    fn index_of(&self, offset: usize) -> Option<usize> {
        self.blocks
            .iter()
            .position(|b| b.block.start <= offset && offset <= b.block.end)
    }

    /// Whether `offset` lies in a laid-out block.
    pub fn contains(&self, offset: usize) -> bool {
        self.index_of(offset).is_some()
    }

    /// The offset one visual row above or below `offset`, nearest to `goal_x`.
    /// `None` at the edge of the laid-out window.
    pub fn vertical(&self, offset: usize, goal_x: Pixels, down: bool) -> Option<usize> {
        let i = self.index_of(offset)?;
        let block = &self.blocks[i];
        let caret = block.caret_point(offset - block.block.start);
        let lh = block.line_height;
        if down {
            if caret.y + lh < block.text_bottom() - px(0.5) {
                return Some(block.offset_for_point(point(goal_x, caret.y + lh * 1.5)));
            }
            let next = self.blocks.get(i + 1)?;
            Some(next.offset_for_point(point(goal_x, next.first_row_center())))
        } else {
            if caret.y > block.text_origin.y + px(0.5) {
                return Some(block.offset_for_point(point(goal_x, caret.y - lh * 0.5)));
            }
            let prev = self.blocks.get(i.checked_sub(1)?)?;
            Some(prev.offset_for_point(point(goal_x, prev.last_row_center())))
        }
    }

    /// Start and end offsets of the visual row holding `offset`.
    pub fn row_edges(&self, offset: usize) -> Option<(usize, usize)> {
        let block = &self.blocks[self.index_of(offset)?];
        let caret = block.caret_point(offset - block.block.start);
        let y = caret.y + block.line_height / 2.;
        Some((
            block.offset_for_point(point(block.text_origin.x - px(10_000.), y)),
            block.offset_for_point(point(block.row_right() + px(10_000.), y)),
        ))
    }

    /// Start offset of the task line whose checkbox contains `p`.
    pub fn checkbox_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.blocks.iter().find_map(|block| {
            let square = block.marker_bounds?;
            (matches!(block.marker, Marker::Checkbox(_)) && square.contains(&p))
                .then_some(block.block.start)
        })
    }
}

fn is_list(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Bullet | BlockKind::Ordered | BlockKind::Task { .. }
    )
}

/// The Markdown writer drops blank paragraphs and headings (write.rs `is_blank`).
fn is_blank(block: &Block) -> bool {
    matches!(
        block.attrs.kind,
        BlockKind::Paragraph | BlockKind::Heading(_)
    ) && block
        .spans
        .iter()
        .all(|s| s.text.chars().all(|c| c.is_whitespace() || c == HARD_BREAK))
}

/// List levels and numbers, following veil-doc's `write_list`.
#[derive(Default)]
struct ListState {
    active: bool,
    quote: bool,
    prev_level: Option<usize>,
    numbers: [u32; LEVELS],
}

impl ListState {
    /// The block's effective level and, for ordered items, its number.
    fn feed(&mut self, block: &Block) -> (u8, Option<u32>) {
        if is_blank(block) {
            return (0, None);
        }
        if !is_list(&block.attrs.kind) {
            self.active = false;
            return (0, None);
        }
        if !self.active || self.quote != block.attrs.quote {
            *self = Self {
                active: true,
                quote: block.attrs.quote,
                ..Self::default()
            };
        }
        let level = match self.prev_level {
            None => 0,
            Some(p) => usize::from(block.attrs.indent).min(p + 1).min(LEVELS - 1),
        };
        self.prev_level = Some(level);
        self.numbers[level + 1..].fill(0);
        let number = if block.attrs.kind == BlockKind::Ordered {
            self.numbers[level] += 1;
            Some(self.numbers[level])
        } else {
            self.numbers[level] = 0;
            None
        };
        (level as u8, number)
    }
}

fn same_code(a: &BlockAttrs, b: &BlockAttrs) -> bool {
    matches!((&a.kind, &b.kind), (BlockKind::CodeBlock { language: x }, BlockKind::CodeBlock { language: y }) if x == y)
        && a.quote == b.quote
}

/// Space above `cur`, in pixels (document.css margins).
fn gap_before(prev: Option<&BlockAttrs>, cur: &BlockAttrs, em: f32) -> f32 {
    let Some(prev) = prev else {
        return 0.;
    };
    match (&prev.kind, &cur.kind) {
        // :201 headings after the first child.
        (_, BlockKind::Heading(_)) => 1.4 * em,
        // :290 `margin-block: 0.75em` on rules.
        (BlockKind::Rule, _) | (_, BlockKind::Rule) => 0.75 * em,
        // :204 right after a heading.
        (BlockKind::Heading(_), _) => 0.4 * em,
        _ if same_code(prev, cur) => 0.,
        // :222 `li + li`.
        (p, c) if is_list(p) && is_list(c) && prev.quote == cur.quote => 0.2 * em,
        // :182 `> * + *`.
        _ => 0.7 * em,
    }
}

/// Typography of one block.
#[derive(Clone)]
struct BlockStyle {
    family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
    color: Hsla,
    heading: bool,
    mono: bool,
    strike: bool,
}

impl BlockStyle {
    fn new(attrs: &BlockAttrs, style: &EditorStyle) -> Self {
        let mut color = style.text;
        let mut strike = false;
        if attrs.quote {
            // :262 quotes use the muted color.
            color = style.muted;
        }
        let (family, font_size, line_height, heading, mono) = match &attrs.kind {
            BlockKind::Heading(level) => {
                let size =
                    style.font_size * style.heading_scale[usize::from(*level).clamp(1, 3) - 1];
                // :189 `line-height: 1.3`.
                (style.font_family.clone(), size, size * 1.3, true, false)
            }
            BlockKind::CodeBlock { .. } => {
                // :276-277 `font-size: 0.85em; line-height: 1.55`.
                let size = style.font_size * 0.85;
                (style.mono_family.clone(), size, size * 1.55, false, true)
            }
            kind => {
                if let BlockKind::Task { checked: true } = kind {
                    // :254-256 checked items are muted and struck through.
                    color = style.muted;
                    strike = true;
                }
                (
                    style.font_family.clone(),
                    style.font_size,
                    style.line_height_for(style.font_size),
                    false,
                    false,
                )
            }
        };
        Self {
            family,
            font_size,
            line_height,
            color: color.opacity(style.text_opacity),
            heading,
            mono,
            strike,
        }
    }

    fn run(&self, len: usize, marks: Marks, style: &EditorStyle) -> TextRun {
        let mono = self.mono || marks.code;
        let mut font = gpui::font(if mono {
            style.mono_family.clone()
        } else {
            self.family.clone()
        });
        // :207 `strong` is semibold; inside a heading bold goes one step up.
        font.weight = match (marks.bold, self.heading) {
            (true, true) => FontWeight::BOLD,
            (true, false) | (false, true) => FontWeight::SEMIBOLD,
            (false, false) => FontWeight::NORMAL,
        };
        if marks.italic {
            font.style = FontStyle::Italic;
        }
        TextRun {
            len,
            font,
            color: self.color,
            background_color: (marks.code && !self.mono).then_some(style.code_background),
            underline: None,
            strikethrough: (marks.strike || self.strike).then_some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(self.color),
            }),
        }
    }

    /// Cache key part: everything above that changes shaping or decoration.
    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.family.hash(&mut hasher);
        f32::from(self.font_size).to_bits().hash(&mut hasher);
        format!("{:?}", self.color).hash(&mut hasher);
        (self.heading, self.mono, self.strike).hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    runs: Vec<(usize, Marks)>,
    block_style: u64,
    wrap_width: u32,
}

struct Shaped {
    lines: Arc<Vec<WrappedLine>>,
    segments: Arc<Vec<usize>>,
}

struct CacheEntry {
    shaped: Shaped,
    frame: u64,
}

fn shape(
    block: &Block,
    block_style: &BlockStyle,
    style: &EditorStyle,
    wrap_width: Pixels,
    text_system: &WindowTextSystem,
) -> Shaped {
    let text: String = block.spans.iter().map(|s| s.text.as_str()).collect();
    let mut segments = vec![0];
    segments.extend(
        text.char_indices()
            .filter(|&(_, c)| c == HARD_BREAK)
            .map(|(i, c)| i + c.len_utf8()),
    );
    let mut lines = Vec::with_capacity(segments.len());
    for (k, &seg_start) in segments.iter().enumerate() {
        let seg_end = segments
            .get(k + 1)
            .map_or(text.len(), |next| next - HARD_BREAK.len_utf8());
        let mut runs = Vec::new();
        let mut at = 0;
        for span in &block.spans {
            let (a, b) = (at, at + span.text.len());
            at = b;
            let (a, b) = (a.max(seg_start), b.min(seg_end));
            if a < b {
                runs.push(block_style.run(b - a, span.marks, style));
            }
        }
        let segment: SharedString = text[seg_start..seg_end].to_owned().into();
        let mut shaped = text_system
            .shape_text(
                segment,
                block_style.font_size,
                &runs,
                Some(wrap_width),
                None,
            )
            .unwrap_or_default();
        lines.push(if shaped.is_empty() {
            WrappedLine::default()
        } else {
            shaped.swap_remove(0)
        });
    }
    Shaped {
        lines: Arc::new(lines),
        segments: Arc::new(segments),
    }
}

fn shape_key(block: &Block, block_style: &BlockStyle, wrap_width: Pixels) -> ShapeKey {
    ShapeKey {
        text: block.spans.iter().map(|s| s.text.as_str()).collect(),
        runs: block
            .spans
            .iter()
            .map(|s| (s.text.len(), s.marks))
            .collect(),
        block_style: block_style.key(),
        wrap_width: f32::from(wrap_width).to_bits(),
    }
}

/// Layout state that persists across frames: line heights, the shape cache
/// and the scroll position.
pub(crate) struct LayoutState {
    heights: LineHeights,
    cache: HashMap<ShapeKey, CacheEntry>,
    frame: u64,
    pending: Arc<Mutex<Vec<ChangedLines>>>,
    _changes: UpdateSubscription,
    style: EditorStyle,
    /// Top line and pixel offset into it: refining heights above the viewport
    /// never moves the text on screen.
    anchor: (usize, f32),
    /// Blocks shaped because the cache missed (for tests and profiling).
    pub shaped_blocks: usize,
}

fn estimate(style: &EditorStyle) -> f32 {
    f32::from(style.line_height_for(style.font_size)) + 0.7 * f32::from(style.font_size)
}

impl LayoutState {
    pub fn new(doc: &VeilDoc, style: &EditorStyle) -> Self {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let sink = pending.clone();
        let changes = doc.observe_changes(move |changes| {
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(changes);
        });
        Self {
            heights: LineHeights::new(doc.line_count(), estimate(style)),
            cache: HashMap::new(),
            frame: 0,
            pending,
            _changes: changes,
            style: style.clone(),
            anchor: (0, 0.),
            shaped_blocks: 0,
        }
    }

    /// Splices queued document changes into the height tree.
    fn apply_changes(&mut self, doc: &VeilDoc) {
        let changes = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        let guess = estimate(&self.style);
        for change in changes {
            let old = change.start..change.start + change.old_count;
            if old.end > self.heights.len() {
                break;
            }
            self.heights.splice(old.clone(), change.new_count, guess);
            let (line, offset) = self.anchor;
            if line >= old.end {
                self.anchor.0 = line + change.new_count - change.old_count;
            } else if line >= old.start {
                self.anchor = (old.start, if line == old.start { offset } else { 0. });
            }
        }
        let lines = doc.line_count();
        if self.heights.len() != lines {
            // A change raced the drain (imports run off the UI thread).
            self.heights = LineHeights::new(lines, guess);
        }
        self.anchor.0 = self.anchor.0.min(lines.saturating_sub(1));
    }

    fn set_style(&mut self, style: &EditorStyle, lines: usize) {
        if *style != self.style {
            self.style = style.clone();
            self.cache.clear();
            self.heights = LineHeights::new(lines, estimate(style));
        }
    }

    /// Scroll position: top of the viewport in document space.
    pub fn scroll_top(&self) -> Pixels {
        px(self.heights.y_of(self.anchor.0) + self.anchor.1)
    }

    /// The document's height with its padding, unshaped lines estimated.
    pub fn content_height(&self) -> Pixels {
        let padding = &self.style.padding;
        padding.top + padding.bottom + px(self.heights.total())
    }

    /// Scrolls so the viewport's top is `y` (document space), clamped.
    pub fn scroll_to(&mut self, y: Pixels, viewport: Pixels) {
        let content = f32::from(self.content_height());
        let y = f32::from(y).clamp(0., (content - f32::from(viewport)).max(0.));
        let line = self.heights.line_at(y);
        self.anchor = (line, y - self.heights.y_of(line));
    }

    /// The top line and the pixel offset into it.
    pub fn anchor(&self) -> (usize, f32) {
        self.anchor
    }

    /// Scrolls so `line` is at the top, `offset` pixels into it.
    pub fn set_anchor(&mut self, line: usize, offset: f32) {
        self.anchor = (
            line.min(self.heights.len().saturating_sub(1)),
            offset.max(0.),
        );
    }

    pub fn scroll_to_line(&mut self, line: usize) {
        self.anchor = (line.min(self.heights.len().saturating_sub(1)), 0.);
    }

    /// List state just before `line`: walks back over its list run.
    fn list_state_before(&self, doc: &VeilDoc, line: usize) -> ListState {
        let mut start = line;
        let mut quote = None;
        'walk: while start > 0 {
            let from = start.saturating_sub(CHUNK);
            for block in doc.blocks(from..start).iter().rev() {
                if is_blank(block) {
                    start -= 1;
                    continue;
                }
                if !is_list(&block.attrs.kind) || quote.is_some_and(|q| q != block.attrs.quote) {
                    break 'walk;
                }
                quote = Some(block.attrs.quote);
                start -= 1;
            }
        }
        let mut state = ListState::default();
        let mut at = start;
        while at < line {
            let end = (at + CHUNK * 4).min(line);
            for block in doc.blocks(at..end) {
                state.feed(&block);
            }
            at = end;
        }
        state
    }

    /// Lays out the viewport (plus one screen above and below) for an editor
    /// `width` wide and `viewport` tall.
    pub fn layout(
        &mut self,
        doc: &VeilDoc,
        style: &EditorStyle,
        width: Pixels,
        viewport: Pixels,
        text_system: &WindowTextSystem,
    ) -> DocumentLayout {
        self.apply_changes(doc);
        let lines = doc.line_count();
        self.set_style(style, lines);
        self.frame += 1;

        let em = f32::from(style.font_size);
        let pad = style.padding;
        let left = pad.left;
        let right = (width - pad.right).max(left + px(1.));
        let top = self.heights.y_of(self.anchor.0) + self.anchor.1;
        let overscan = f32::from(viewport);
        let first = self.heights.line_at(top - overscan);
        let bottom = top + f32::from(viewport) + overscan;

        let mut list = self.list_state_before(doc, first);
        let mut prev: Option<BlockAttrs> =
            (first > 0).then(|| doc.blocks(first - 1..first).remove(0).attrs);
        let mut queue: VecDeque<Block> = VecDeque::new();
        let mut fetched = first;
        let mut y = self.heights.y_of(first);
        let mut blocks = Vec::new();

        for line in first..lines {
            while queue.len() < 2 && fetched < lines {
                let end = (fetched + CHUNK).min(lines);
                queue.extend(doc.blocks(fetched..end));
                fetched = end;
            }
            let Some(block) = queue.pop_front() else {
                break;
            };
            let next = queue.front().map(|b| &b.attrs);
            let (level, number) = list.feed(&block);
            let attrs = &block.attrs;
            let block_style = BlockStyle::new(attrs, style);
            let lh = block_style.line_height;

            let gap = if style.source {
                0.
            } else {
                gap_before(prev.as_ref(), attrs, em)
            };
            let origin_y = pad.top + px(y + gap);
            let code = matches!(attrs.kind, BlockKind::CodeBlock { .. }).then(|| CodeEdges {
                first: !prev.as_ref().is_some_and(|p| same_code(p, attrs)),
                last: !next.is_some_and(|n| same_code(attrs, n)),
            });

            let mut x = left;
            if attrs.quote {
                x += px(QUOTE_BAR + QUOTE_GAP_EM * em);
            }
            let text_top = origin_y
                + px(if code.is_some_and(|c| c.first) {
                    CODE_PAD_Y
                } else {
                    0.
                });
            let (marker, marker_bounds, text_x) = match &attrs.kind {
                BlockKind::Bullet | BlockKind::Ordered => {
                    let marker_x = x + px(LIST_INDENT * f32::from(level));
                    let text_x = marker_x + px(LIST_INDENT);
                    let marker = number.map_or(Marker::Bullet(level), Marker::Number);
                    let bounds = Bounds::new(point(marker_x, text_top), size(px(LIST_INDENT), lh));
                    (marker, Some(bounds), text_x)
                }
                BlockKind::Task { checked } => {
                    // :228 `padding-left: 0.15em`, :234 `gap: 0.55em`, :244 1em square.
                    let square_x = x + px(LIST_INDENT * f32::from(level) + 0.15 * em);
                    let square_y = text_top + (lh - px(em)) / 2.;
                    let bounds = Bounds::new(point(square_x, square_y), size(px(em), px(em)));
                    (
                        Marker::Checkbox(*checked),
                        Some(bounds),
                        square_x + px(1.55 * em),
                    )
                }
                BlockKind::CodeBlock { .. } => (Marker::None, None, x + px(CODE_PAD_X)),
                BlockKind::Rule => (Marker::Rule, None, x),
                _ if attrs.quote => (Marker::QuoteBar, None, x),
                _ => (Marker::None, None, x),
            };
            let code_right = if code.is_some() {
                px(CODE_PAD_X)
            } else {
                px(0.)
            };
            let wrap_width = (right - text_x - code_right).max(px(20.));

            let (shaped_lines, segments, box_height) = if attrs.kind == BlockKind::Rule {
                // :289 a 1.5em band.
                (Arc::new(Vec::new()), Arc::new(vec![0]), 1.5 * em)
            } else {
                let key = shape_key(&block, &block_style, wrap_width);
                let frame = self.frame;
                let entry = match self.cache.get_mut(&key) {
                    Some(entry) => entry,
                    None => {
                        self.shaped_blocks += 1;
                        let shaped = shape(&block, &block_style, style, wrap_width, text_system);
                        self.cache
                            .entry(key)
                            .or_insert(CacheEntry { shaped, frame })
                    }
                };
                entry.frame = frame;
                let rows: usize = entry.shaped.lines.iter().map(BlockLayout::rows).sum();
                let pads = code.map_or(0., |c| {
                    CODE_PAD_Y * (f32::from(c.first) + f32::from(c.last))
                });
                (
                    entry.shaped.lines.clone(),
                    entry.shaped.segments.clone(),
                    f32::from(lh) * rows.max(1) as f32 + pads,
                )
            };

            self.heights.set(line, gap + box_height);
            blocks.push(BlockLayout {
                line,
                origin_y,
                height: px(box_height),
                lines: shaped_lines,
                segments,
                marker,
                marker_bounds,
                text_origin: point(text_x, text_top),
                line_height: lh,
                font_size: block_style.font_size,
                wrap_width,
                code,
                block,
            });
            y += gap + box_height;
            prev = Some(blocks.last().expect("just pushed").block.attrs.clone());
            if y >= bottom {
                break;
            }
        }

        let frame = self.frame;
        self.cache.retain(|_, entry| entry.frame == frame);
        DocumentLayout {
            blocks,
            width,
            height: pad.top + px(self.heights.total()) + pad.bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{hsla, point, px, size, TestAppContext, VisualTestContext};
    use veil_doc::{load_markdown, Marks, VeilDoc, HARD_BREAK};

    fn style() -> EditorStyle {
        EditorStyle::document(false, hsla(0.6, 0.8, 0.45, 1.0))
    }

    /// Lays `doc` out in an 800×600 viewport scrolled to the top.
    fn lay_out(
        cx: &mut VisualTestContext,
        state: &mut LayoutState,
        doc: &VeilDoc,
    ) -> DocumentLayout {
        cx.update(|window, _| state.layout(doc, &style(), px(800.), px(600.), window.text_system()))
    }

    fn markdown(source: &str) -> VeilDoc {
        let doc = VeilDoc::new();
        load_markdown(&doc, source, "test.md");
        doc
    }

    fn char_boundaries(text: &str, start: usize) -> Vec<usize> {
        text.char_indices()
            .map(|(i, _)| start + i)
            .chain([start + text.len()])
            .collect()
    }

    #[gpui::test]
    fn hit_test_round_trip(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let doc = markdown("## Title\n\nHello *wor*ld é😀\n\n- item `x`\n");
        // A hard break inside the last block: two segments.
        let end = doc.blocks(2..3)[0].end;
        doc.insert(end, &format!("{HARD_BREAK}next"), Marks::default())
            .unwrap();
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);
        assert_eq!(layout.blocks.len(), 3);

        for block in &layout.blocks {
            let text: String = block.block.spans.iter().map(|s| s.text.as_str()).collect();
            for offset in char_boundaries(&text, block.block.start) {
                let caret = layout.caret_bounds(offset);
                assert!(caret.size.height > px(0.), "caret at {offset}");
                assert_eq!(
                    layout.offset_for_point(caret.center()),
                    offset,
                    "round trip at {offset} in {text:?}"
                );
            }
        }
        // The two segments of the hard-broken block sit on different rows.
        let last = &layout.blocks[2];
        let before_break = last.block.end - "next".len() - HARD_BREAK.len_utf8();
        assert!(
            layout.caret_bounds(last.block.end).top() > layout.caret_bounds(before_break).top()
        );
    }

    #[gpui::test]
    fn checkbox_hit(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let doc = markdown("Intro\n\n- [ ] todo\n- [x] done\n");
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);

        let done = &layout.blocks[2];
        assert_eq!(done.marker, Marker::Checkbox(true));
        let square = done.marker_bounds.expect("checkbox bounds");
        assert_eq!(layout.checkbox_at(square.center()), Some(done.block.start));

        let todo = &layout.blocks[1];
        assert_eq!(todo.marker, Marker::Checkbox(false));
        assert_eq!(
            layout.checkbox_at(todo.marker_bounds.unwrap().center()),
            Some(todo.block.start)
        );
        // Text and paragraphs are not checkboxes.
        assert_eq!(
            layout.checkbox_at(layout.caret_bounds(done.block.end).center()),
            None
        );
        assert_eq!(layout.checkbox_at(layout.caret_bounds(0).center()), None);
    }

    #[gpui::test]
    fn ordered_numbering_restarts_after_paragraph(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let doc = markdown("1. a\n2. b\n   1. nested\n3. c\n\nBreak\n\n1. again\n");
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);
        let markers: Vec<_> = layout.blocks.iter().map(|b| b.marker.clone()).collect();
        assert_eq!(
            markers,
            [
                Marker::Number(1),
                Marker::Number(2),
                Marker::Number(1),
                Marker::Number(3),
                Marker::None,
                Marker::Number(1),
            ]
        );
    }

    #[gpui::test]
    fn blank_paragraph_keeps_numbering_like_the_markdown_writer(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let doc = markdown("1. a\n2. b\n");
        // An empty paragraph between items is dropped on save, so the list
        // continues there; the view must agree.
        let at = doc.blocks(0..1)[0].end;
        let new_line = doc.split_block(at).unwrap();
        doc.set_block_kind(new_line..new_line, BlockKind::Paragraph)
            .unwrap();
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);
        let markers: Vec<_> = layout.blocks.iter().map(|b| b.marker.clone()).collect();
        assert_eq!(
            markers,
            [Marker::Number(1), Marker::None, Marker::Number(2)]
        );
    }

    #[gpui::test]
    fn numbering_counts_items_above_the_window(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let source: String = (1..=400).map(|n| format!("{n}. item\n")).collect();
        let doc = markdown(&source);
        let mut state = LayoutState::new(&doc, &style());
        lay_out(cx, &mut state, &doc);
        state.scroll_to_line(300);
        let layout = lay_out(cx, &mut state, &doc);
        let first = &layout.blocks[0];
        assert!(first.line > 0, "the window starts below the top");
        assert_eq!(first.marker, Marker::Number(first.line as u32 + 1));
    }

    #[gpui::test]
    fn relayout_reuses_unchanged_blocks(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let source: String = (0..5_000).map(|n| format!("Line {n}\n\n")).collect();
        let doc = markdown(&source);
        assert_eq!(doc.line_count(), 5_000);
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);
        assert!(layout.blocks.len() < 200, "only the window is laid out");
        let shaped = state.shaped_blocks;

        // Typing inside the window reshapes exactly that block.
        let at = layout.blocks[3].block.end;
        doc.insert(at, "x", Marks::default()).unwrap();
        lay_out(cx, &mut state, &doc);
        assert_eq!(state.shaped_blocks, shaped + 1);

        // Typing far below the window reshapes nothing.
        let far = doc.blocks(2_500..2_501)[0].end;
        doc.insert(far, "y", Marks::default()).unwrap();
        lay_out(cx, &mut state, &doc);
        assert_eq!(state.shaped_blocks, shaped + 1);

        // Inserting lines above shifts offsets without reshaping.
        let first = doc.split_block(0).unwrap();
        assert_eq!(first, 1);
        let layout = lay_out(cx, &mut state, &doc);
        assert_eq!(state.shaped_blocks, shaped + 2, "only the new empty line");
        assert_eq!(layout.blocks[1].block.start, 1);
    }

    #[gpui::test]
    fn caret_bounds_stay_inside_the_layout_size(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let doc = markdown("Text\n\n---\n\n```\ncode\n```\n\n> quote\n");
        let mut state = LayoutState::new(&doc, &style());
        let layout = lay_out(cx, &mut state, &doc);
        let kinds: Vec<_> = layout.blocks.iter().map(|b| b.marker.clone()).collect();
        assert_eq!(
            kinds,
            [Marker::None, Marker::Rule, Marker::None, Marker::QuoteBar]
        );
        let bounds = gpui::Bounds::new(point(px(0.), px(0.)), size(px(800.), layout.height));
        for block in &layout.blocks {
            assert!(bounds.contains(&layout.caret_bounds(block.block.start).center()));
        }
        // Blocks stack top to bottom without overlapping.
        for pair in layout.blocks.windows(2) {
            assert!(pair[0].origin_y + pair[0].height <= pair[1].origin_y);
        }
    }
}
