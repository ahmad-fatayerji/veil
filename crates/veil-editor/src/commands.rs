//! Formatting commands, editing keys and rich-mode input rules.

use std::ops::Range;

use gpui::{Context, Keystroke, Pixels, Point, Window};
use veil_doc::{Block, BlockAttrs, BlockKind, Mark, Marks, HARD_BREAK};

use crate::{
    actions::*,
    editor::{Editor, EditorEvent},
    selection::{next_grapheme, prev_grapheme, Selection},
    shortcut_key::shortcut_letter,
};

/// A formatting or history command, for shortcuts and plan 4's toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    ToggleMark(Mark),
    SetBlock(BlockKind),
    ToggleQuote,
    Indent,
    Outdent,
    InsertRule,
    Undo,
    Redo,
}

/// The formatting at the selection, for toolbar state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveFormat {
    pub marks: Marks,
    pub block: BlockAttrs,
}

/// The command a key press means, following the active keyboard layout for
/// letters (see [`shortcut_letter`]) and the physical key for the number row.
pub fn command_for(keystroke: &Keystroke) -> Option<Command> {
    let m = &keystroke.modifiers;
    if m.platform || m.function {
        return None;
    }
    let (ctrl, alt, shift) = (m.control, m.alt, m.shift);
    if keystroke.key == "tab" && !ctrl && !alt {
        return Some(if shift {
            Command::Outdent
        } else {
            Command::Indent
        });
    }
    if !ctrl {
        return None;
    }
    let mut key = keystroke.key.chars();
    let (first, rest) = (key.next(), key.next());
    if let (Some(digit), None) = (first.filter(char::is_ascii_digit), rest) {
        return match (shift, alt, digit) {
            (true, false, '7') => Some(Command::SetBlock(BlockKind::Ordered)),
            (true, false, '8') => Some(Command::SetBlock(BlockKind::Bullet)),
            (true, false, '9') => Some(Command::SetBlock(BlockKind::Task { checked: false })),
            (false, true, '0') => Some(Command::SetBlock(BlockKind::Paragraph)),
            (false, true, '1'..='3') => {
                Some(Command::SetBlock(BlockKind::Heading(digit as u8 - b'0')))
            }
            _ => None,
        };
    }
    let virtual_letter = first.filter(|_| rest.is_none());
    let letter = shortcut_letter(keystroke.key_char.as_deref(), virtual_letter, ctrl, alt)?;
    match (shift, alt, letter) {
        (false, false, 'B') => Some(Command::ToggleMark(Mark::Bold)),
        (false, false, 'I') => Some(Command::ToggleMark(Mark::Italic)),
        (false, false, 'E') => Some(Command::ToggleMark(Mark::Code)),
        (true, false, 'X') => Some(Command::ToggleMark(Mark::Strike)),
        (true, false, 'B') => Some(Command::ToggleQuote),
        (false, true, 'C') => Some(Command::SetBlock(BlockKind::CodeBlock {
            language: String::new(),
        })),
        (false, false, 'Z') => Some(Command::Undo),
        (false, false, 'Y') | (true, false, 'Z') => Some(Command::Redo),
        _ => None,
    }
}

fn block_text(block: &Block) -> String {
    block.spans.iter().map(|s| s.text.as_str()).collect()
}

fn toggle(marks: &mut Marks, mark: Mark) {
    let flag = match mark {
        Mark::Bold => &mut marks.bold,
        Mark::Italic => &mut marks.italic,
        Mark::Strike => &mut marks.strike,
        Mark::Code => &mut marks.code,
    };
    *flag = !*flag;
}

/// The block a typed marker turns a paragraph into: (kind, quote).
fn input_rule(marker: &str) -> Option<(BlockKind, bool)> {
    Some(match marker {
        "#" => (BlockKind::Heading(1), false),
        "##" => (BlockKind::Heading(2), false),
        "###" => (BlockKind::Heading(3), false),
        "-" | "*" | "+" => (BlockKind::Bullet, false),
        "1." => (BlockKind::Ordered, false),
        "[ ]" | "- [ ]" => (BlockKind::Task { checked: false }, false),
        "[x]" | "[X]" | "- [x]" => (BlockKind::Task { checked: true }, false),
        ">" => (BlockKind::Paragraph, true),
        _ => return None,
    })
}

impl Editor {
    /// Runs a formatting or history command on the selection.
    pub fn run(&mut self, command: Command, _window: &mut Window, cx: &mut Context<Self>) {
        if self.run_in_source(&command, cx) {
            return;
        }
        let selection = self.selection();
        let range = selection.range();
        let doc = self.doc.clone();
        let result = match command {
            Command::ToggleMark(mark) if selection.is_caret() => {
                let mut marks = self.typing_marks();
                toggle(&mut marks, mark);
                self.pending_marks = Some((selection.head, marks));
                cx.notify();
                return;
            }
            Command::ToggleMark(mark) => doc.toggle_mark(range, mark),
            Command::SetBlock(kind) => doc.set_block_kind(range, kind),
            Command::ToggleQuote => doc.toggle_quote(range),
            Command::Indent => doc.indent(range, 1),
            Command::Outdent => doc.indent(range, -1),
            Command::InsertRule => match doc.insert_rule(selection.head) {
                Ok(at) => {
                    self.select(Selection::caret(at), cx);
                    Ok(())
                }
                Err(e) => Err(e),
            },
            Command::Undo | Command::Redo => {
                doc.stop_capturing();
                let changed = if command == Command::Undo {
                    doc.undo()
                } else {
                    doc.redo()
                };
                if changed {
                    self.edited(false, cx);
                }
                return;
            }
        };
        if result.is_ok() {
            self.edited(false, cx);
        }
    }

    /// The formatting at the selection.
    pub fn active_format(&self) -> ActiveFormat {
        let selection = self.selection();
        let (_, block) = self.doc.block_at(selection.head);
        let marks = if selection.is_caret() {
            self.typing_marks()
        } else {
            self.common_marks(selection.range())
        };
        ActiveFormat {
            marks,
            block: block.attrs,
        }
    }

    /// Marks shared by every character in `range`.
    fn common_marks(&self, range: Range<usize>) -> Marks {
        let first = self.doc.line_of(range.start);
        let last = self.doc.line_of(range.end);
        let mut common: Option<Marks> = None;
        for block in self.doc.blocks(first..last + 1) {
            let mut at = block.start;
            for span in &block.spans {
                let end = at + span.text.len();
                if end > range.start && at < range.end {
                    let m = common.get_or_insert(span.marks);
                    m.bold &= span.marks.bold;
                    m.italic &= span.marks.italic;
                    m.strike &= span.marks.strike;
                    m.code &= span.marks.code;
                }
                at = end;
            }
        }
        common.unwrap_or_default()
    }

    /// Marks for text typed at the caret.
    pub(crate) fn typing_marks(&self) -> Marks {
        let selection = self.selection();
        match self.pending_marks {
            Some((at, marks)) if selection.is_caret() && selection.head == at => marks,
            _ => self.doc.marks_at(selection.range().start),
        }
    }

    /// Emits the events for a local edit and schedules a repaint.
    pub(crate) fn edited(&mut self, typing: bool, cx: &mut Context<Self>) {
        self.sync_to_rich();
        self.autoscroll = true;
        self.caret_visible = true;
        cx.emit(EditorEvent::Edited);
        if typing {
            cx.emit(EditorEvent::Activity(veil_net::Activity::Typing));
        }
        cx.notify();
    }

    /// Deletes the selection, if any; returns the caret.
    fn delete_selection(&mut self) -> usize {
        let range = self.selection().range();
        if !range.is_empty() {
            let _ = self.doc.delete(range.clone());
        }
        range.start
    }

    /// Replaces the selection with typed text and applies input rules.
    /// `marks` (a committed composition's) replace the marks at the caret
    /// and stay pending afterwards.
    pub(crate) fn type_text_with(
        &mut self,
        text: &str,
        marks: Option<Marks>,
        cx: &mut Context<Self>,
    ) {
        let pending = marks.is_some()
            || self.pending_marks.is_some_and(|(at, _)| {
                let s = self.selection();
                s.is_caret() && s.head == at
            });
        let marks = marks.unwrap_or_else(|| self.typing_marks());
        let mut at = self.delete_selection();
        // Lines are blocks: typed line breaks split them.
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                at = self.doc.split_block(at).unwrap_or(at);
            }
            if !line.is_empty() && self.doc.insert(at, line, marks).is_ok() {
                at += line.len();
            }
        }
        self.select(Selection::caret(at), cx);
        if pending {
            self.pending_marks = Some((at, marks));
        }
        if text == " " && self.source.is_none() {
            self.space_rule(at);
        }
        self.edited(true, cx);
    }

    /// `# `, `- `, `1. `, `[ ] `, `> `… at the start of a paragraph.
    fn space_rule(&mut self, at: usize) {
        let (_, block) = self.doc.block_at(at);
        if block.attrs.kind != BlockKind::Paragraph || block.attrs.quote {
            return;
        }
        let text = block_text(&block);
        let typed = at - block.start;
        let Some((kind, quote)) = text[..typed].strip_suffix(' ').and_then(input_rule) else {
            return;
        };
        // Its own undo step, so undo brings the marker back as text.
        self.doc.stop_capturing();
        let _ = self.doc.delete(block.start..at);
        let range = block.start..block.start;
        if quote {
            let _ = self.doc.toggle_quote(range);
        } else {
            let _ = self.doc.set_block_kind(range.clone(), kind.clone());
            if let BlockKind::Task { checked: true } = kind {
                // set_block_kind starts tasks unchecked.
                if !matches!(
                    self.doc.block_at(block.start).1.attrs.kind,
                    BlockKind::Task { checked: true }
                ) {
                    let _ = self.doc.toggle_task(block.start);
                }
            }
        }
        self.doc.stop_capturing();
    }

    /// ```` ```lang ```` and `---` on Enter in a paragraph.
    fn enter_rule(&mut self, at: usize) -> Option<usize> {
        let (_, block) = self.doc.block_at(at);
        if block.attrs.kind != BlockKind::Paragraph || block.attrs.quote || at != block.end {
            return None;
        }
        let text = block_text(&block);
        let range = block.start..block.end;
        if let Some(language) = text.strip_prefix("```") {
            let language = language.trim();
            if language.contains('`') {
                return None;
            }
            let language = language.to_owned();
            self.doc.stop_capturing();
            let _ = self.doc.delete(range);
            let _ = self
                .doc
                .set_block_kind(block.start..block.start, BlockKind::CodeBlock { language });
            self.doc.stop_capturing();
            return Some(block.start);
        }
        if text == "---" {
            self.doc.stop_capturing();
            let _ = self.doc.delete(range);
            let _ = self
                .doc
                .set_block_kind(block.start..block.start, BlockKind::Rule);
            let caret = self.doc.split_block(block.start).ok();
            self.doc.stop_capturing();
            return caret;
        }
        None
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.delete_selection();
        let rule = if self.source.is_some() {
            None
        } else {
            self.enter_rule(at)
        };
        let caret = match rule {
            Some(caret) => caret,
            None => self.doc.split_block(at).unwrap_or(at),
        };
        self.select(Selection::caret(caret), cx);
        self.edited(true, cx);
    }

    fn hard_break(&mut self, _: &HardBreak, _: &mut Window, cx: &mut Context<Self>) {
        let marks = self.typing_marks();
        let at = self.delete_selection();
        let mut buf = [0; 4];
        let text = HARD_BREAK.encode_utf8(&mut buf);
        let _ = self.doc.insert(at, text, marks);
        self.select(Selection::caret(at + text.len()), cx);
        self.edited(true, cx);
    }

    fn delete_range_or(
        &mut self,
        range: impl FnOnce(&Self, usize) -> Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let selection = self.selection();
        let range = if selection.is_caret() {
            range(self, selection.head)
        } else {
            selection.range()
        };
        if range.is_empty() {
            return;
        }
        let _ = self.doc.delete(range.clone());
        self.select(Selection::caret(range.start), cx);
        self.edited(true, cx);
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection();
        if selection.is_caret() {
            let (_, block) = self.doc.block_at(selection.head);
            if selection.head == block.start {
                let caret = self
                    .doc
                    .join_backward(selection.head)
                    .unwrap_or(selection.head);
                self.select(Selection::caret(caret), cx);
                self.edited(true, cx);
                return;
            }
        }
        self.delete_range_or(
            |this, at| {
                let (_, block) = this.doc.block_at(at);
                let prev = prev_grapheme(&block_text(&block), at - block.start)
                    .map_or(at, |rel| block.start + rel);
                prev..at
            },
            cx,
        );
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_range_or(
            |this, at| {
                let (line, block) = this.doc.block_at(at);
                match next_grapheme(&block_text(&block), at - block.start) {
                    Some(rel) => at..block.start + rel,
                    None if line + 1 < this.doc.line_count() => at..at + 1,
                    None => at..at,
                }
            },
            cx,
        );
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_range_or(|this, at| this.word_left_of(at)..at, cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_range_or(|this, at| at..this.word_right_of(at), cx);
    }

    /// Toggles the task whose checkbox is under a window position.
    /// Returns whether there was one; the caret does not move.
    pub(crate) fn click_checkbox(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(start) = self.last_layout.checkbox_at(self.doc_point(position)) else {
            return false;
        };
        if self.doc.toggle_task(start).is_ok() {
            self.doc.stop_capturing();
            self.edited(false, cx);
        }
        true
    }

    /// Window position of the centre of the checkbox of the task line
    /// starting at `start`, from the last paint.
    pub fn checkbox_window_point(&self, start: usize) -> Option<Point<Pixels>> {
        let block = self
            .last_layout
            .blocks
            .iter()
            .find(|b| b.block.start == start)?;
        let origin = self.last_bounds.map_or(Point::default(), |b| b.origin);
        Some(
            block.marker_bounds?.center() + origin
                - gpui::point(gpui::px(0.), self.layout_state.scroll_top()),
        )
    }
}

macro_rules! editing_actions {
    ($($action:ident => $method:ident),* $(,)?) => {
        impl Editor {
            /// Registers editing actions and the shortcut key handler.
            pub(crate) fn editing_listeners(div: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
                use gpui::InteractiveElement;
                div $(.on_action(cx.listener(Self::$method)))*
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        if let Some(command) = command_for(&event.keystroke) {
                            this.run(command, window, cx);
                            cx.stop_propagation();
                        }
                    }))
            }
        }
    };
}

editing_actions! {
    Newline => newline,
    HardBreak => hard_break,
    Backspace => backspace,
    Delete => delete,
    DeleteWordLeft => delete_word_left,
    DeleteWordRight => delete_word_right,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_rule_markers() {
        assert_eq!(input_rule("##"), Some((BlockKind::Heading(2), false)));
        assert_eq!(
            input_rule("- [ ]"),
            Some((BlockKind::Task { checked: false }, false))
        );
        assert_eq!(input_rule(">"), Some((BlockKind::Paragraph, true)));
        assert_eq!(input_rule("####"), None);
        assert_eq!(input_rule("2."), None);
    }
}
