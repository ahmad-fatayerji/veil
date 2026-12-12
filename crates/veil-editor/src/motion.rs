//! Caret motion, selection extension and mouse selection.

use std::sync::Arc;

use gpui::{point, px, Context, Pixels, Point, Window};
use veil_doc::Block;

use crate::{
    actions::*,
    editor::Editor,
    layout::DocumentLayout,
    selection::{next_grapheme, next_word, prev_grapheme, prev_word, word_at, Selection},
};

fn block_text(block: &Block) -> String {
    block.spans.iter().map(|s| s.text.as_str()).collect()
}

/// How a mouse drag extends the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drag {
    None,
    Chars,
}

impl Editor {
    /// Lays out again for geometry-dependent motions, so a key pressed right
    /// after an edit never uses stale positions.
    pub(crate) fn fresh_layout(&mut self, window: &Window) -> Arc<DocumentLayout> {
        let Some(bounds) = self.last_bounds else {
            return self.last_layout.clone();
        };
        let layout = Arc::new(self.layout_state.layout(
            &self.doc,
            &self.view_style(),
            bounds.size.width,
            bounds.size.height,
            window.text_system(),
        ));
        self.last_layout = layout.clone();
        layout
    }

    fn doc_end(&self) -> usize {
        let lines = self.doc.line_count();
        self.doc
            .blocks(lines.saturating_sub(1)..lines)
            .first()
            .map_or(0, |b| b.end)
    }

    fn char_right(&self, at: usize) -> usize {
        let (line, block) = self.doc.block_at(at);
        let text = block_text(&block);
        match next_grapheme(&text, at - block.start) {
            Some(rel) => block.start + rel,
            None if line + 1 < self.doc.line_count() => block.end + 1,
            None => at,
        }
    }

    fn char_left(&self, at: usize) -> usize {
        let (line, block) = self.doc.block_at(at);
        let text = block_text(&block);
        match prev_grapheme(&text, at - block.start) {
            Some(rel) => block.start + rel,
            None if line > 0 => block.start - 1,
            None => at,
        }
    }

    pub(crate) fn word_right_of(&self, at: usize) -> usize {
        let (line, block) = self.doc.block_at(at);
        let text = block_text(&block);
        let rel = at - block.start;
        if rel >= text.len() {
            return if line + 1 < self.doc.line_count() {
                block.end + 1
            } else {
                at
            };
        }
        block.start + next_word(&text, rel)
    }

    pub(crate) fn word_left_of(&self, at: usize) -> usize {
        let (line, block) = self.doc.block_at(at);
        let rel = at - block.start;
        if rel == 0 {
            return if line > 0 { block.start - 1 } else { at };
        }
        block.start + prev_word(&block_text(&block), rel)
    }

    /// Moves the head to `head`, keeping the anchor when `extend`.
    fn move_head(&mut self, head: usize, extend: bool, cx: &mut Context<Self>) {
        let current = self.selection();
        let selection = if extend {
            Selection {
                anchor: current.anchor,
                head,
            }
        } else {
            Selection::caret(head)
        };
        self.select(selection, cx);
        self.autoscroll = true;
    }

    fn horizontal(&mut self, extend: bool, right: bool, word: bool, cx: &mut Context<Self>) {
        self.goal_x = None;
        let current = self.selection();
        if !extend && !word && !current.is_caret() {
            let range = current.range();
            let at = if right { range.end } else { range.start };
            return self.move_head(at, false, cx);
        }
        let head = match (right, word) {
            (true, false) => self.char_right(current.head),
            (false, false) => self.char_left(current.head),
            (true, true) => self.word_right_of(current.head),
            (false, true) => self.word_left_of(current.head),
        };
        self.move_head(head, extend, cx);
    }

    fn line_edge(&mut self, end: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let head = self.selection().head;
        let layout = self.fresh_layout(window);
        let at = match layout.row_edges(head) {
            Some((start, stop)) => {
                if end {
                    stop
                } else {
                    start
                }
            }
            None => {
                let (_, block) = self.doc.block_at(head);
                if end {
                    block.end
                } else {
                    block.start
                }
            }
        };
        self.move_head(at, extend, cx);
    }

    fn vertical(&mut self, down: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let head = self.selection().head;
        let layout = self.fresh_layout(window);
        let goal = *self
            .goal_x
            .get_or_insert_with(|| layout.caret_bounds(head).left());
        let row = layout.vertical(head, goal, down);
        // Past the first or last row the caret jumps to the document's edge,
        // which sets its column like a horizontal move.
        let goal = row.is_some().then_some(goal);
        let at = row.unwrap_or_else(|| if down { self.doc_end() } else { 0 });
        self.move_head(at, extend, cx);
        self.goal_x = goal;
    }

    fn page(&mut self, down: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.last_bounds else {
            return;
        };
        let viewport = bounds.size.height;
        let head = self.selection().head;
        let layout = self.fresh_layout(window);
        let caret = layout.caret_bounds(head);
        let goal = *self.goal_x.get_or_insert(caret.left());
        let y = caret.center().y + if down { viewport } else { -viewport };
        let at = if y < px(0.) {
            0
        } else if y > layout.height {
            self.doc_end()
        } else {
            layout.offset_for_point(point(goal, y))
        };
        let top = self.layout_state.scroll_top() + if down { viewport } else { -viewport };
        self.layout_state.scroll_to(top, viewport);
        let goal = self.goal_x;
        self.move_head(at, extend, cx);
        self.goal_x = goal;
    }

    fn doc_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        self.goal_x = None;
        let at = if end { self.doc_end() } else { 0 };
        self.move_head(at, extend, cx);
    }

    pub(crate) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_everything(cx);
    }

    /// Selects the whole document, as Ctrl+A does.
    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.goal_x = None;
        let end = self.doc_end();
        self.select(
            Selection {
                anchor: 0,
                head: end,
            },
            cx,
        );
    }

    /// Document-space point under a window position.
    pub(crate) fn doc_point(&self, position: Point<Pixels>) -> Point<Pixels> {
        let origin = self.last_bounds.map_or(Point::default(), |b| b.origin);
        position - origin + point(px(0.), self.layout_state.scroll_top())
    }

    /// Window position of the caret before `offset`, from the last paint.
    pub fn window_point_for_offset(&self, offset: usize) -> Point<Pixels> {
        let origin = self.last_bounds.map_or(Point::default(), |b| b.origin);
        self.last_layout.caret_bounds(offset).origin + origin
            - point(px(0.), self.layout_state.scroll_top())
    }

    /// A right click: the caret moves there unless the click is inside the
    /// selection, so the context menu acts on what was clicked.
    pub(crate) fn context_click(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let layout = self.fresh_layout(window);
        let at = layout.offset_for_point(self.doc_point(position));
        let range = self.selection().range();
        let inside = !range.is_empty() && (range.start..=range.end).contains(&at);
        if !inside {
            self.goal_x = None;
            self.move_head(at, false, cx);
        }
    }

    pub(crate) fn mouse_down(
        &mut self,
        position: Point<Pixels>,
        click_count: usize,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if click_count <= 1 && !shift && self.click_checkbox(position, cx) {
            self.drag = Drag::None;
            return;
        }
        self.goal_x = None;
        let layout = self.fresh_layout(window);
        let at = layout.offset_for_point(self.doc_point(position));
        match click_count {
            0 | 1 => {
                self.drag = Drag::Chars;
                self.move_head(at, shift, cx);
            }
            2 => {
                self.drag = Drag::None;
                let (_, block) = self.doc.block_at(at);
                let word = word_at(&block_text(&block), at - block.start);
                self.select(
                    Selection {
                        anchor: block.start + word.start,
                        head: block.start + word.end,
                    },
                    cx,
                );
            }
            _ => {
                self.drag = Drag::None;
                let (_, block) = self.doc.block_at(at);
                self.select(
                    Selection {
                        anchor: block.start,
                        head: block.end,
                    },
                    cx,
                );
            }
        }
    }

    pub(crate) fn mouse_drag(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag == Drag::None {
            return;
        }
        let layout = self.fresh_layout(window);
        let at = layout.offset_for_point(self.doc_point(position));
        if at != self.selection().head {
            self.move_head(at, true, cx);
        }
    }

    pub(crate) fn mouse_up(&mut self) {
        self.drag = Drag::None;
    }
}

macro_rules! motion_actions {
    ($($action:ident => |$this:ident, $window:ident, $cx:ident| $body:expr;)*) => {
        impl Editor {
            /// Registers every motion action on the editor's root element.
            pub(crate) fn motion_listeners(
                div: gpui::Div,
                cx: &mut Context<Self>,
            ) -> gpui::Div {
                use gpui::InteractiveElement;
                div $(.on_action(cx.listener(|$this: &mut Self, _: &$action, $window: &mut Window, $cx: &mut Context<Self>| {
                    let _ = &$window;
                    $body
                })))*
                .on_action(cx.listener(Self::select_all))
            }
        }
    };
}

motion_actions! {
    MoveLeft => |this, window, cx| this.horizontal(false, false, false, cx);
    MoveRight => |this, window, cx| this.horizontal(false, true, false, cx);
    MoveWordLeft => |this, window, cx| this.horizontal(false, false, true, cx);
    MoveWordRight => |this, window, cx| this.horizontal(false, true, true, cx);
    SelectLeft => |this, window, cx| this.horizontal(true, false, false, cx);
    SelectRight => |this, window, cx| this.horizontal(true, true, false, cx);
    SelectWordLeft => |this, window, cx| this.horizontal(true, false, true, cx);
    SelectWordRight => |this, window, cx| this.horizontal(true, true, true, cx);
    MoveUp => |this, window, cx| this.vertical(false, false, window, cx);
    MoveDown => |this, window, cx| this.vertical(true, false, window, cx);
    SelectUp => |this, window, cx| this.vertical(false, true, window, cx);
    SelectDown => |this, window, cx| this.vertical(true, true, window, cx);
    MoveLineStart => |this, window, cx| this.line_edge(false, false, window, cx);
    MoveLineEnd => |this, window, cx| this.line_edge(true, false, window, cx);
    SelectLineStart => |this, window, cx| this.line_edge(false, true, window, cx);
    SelectLineEnd => |this, window, cx| this.line_edge(true, true, window, cx);
    MoveDocStart => |this, window, cx| this.doc_edge(false, false, cx);
    MoveDocEnd => |this, window, cx| this.doc_edge(true, false, cx);
    SelectDocStart => |this, window, cx| this.doc_edge(false, true, cx);
    SelectDocEnd => |this, window, cx| this.doc_edge(true, true, cx);
    MovePageUp => |this, window, cx| this.page(false, false, window, cx);
    MovePageDown => |this, window, cx| this.page(true, false, window, cx);
    SelectPageUp => |this, window, cx| this.page(false, true, window, cx);
    SelectPageDown => |this, window, cx| this.page(true, true, window, cx);
}
