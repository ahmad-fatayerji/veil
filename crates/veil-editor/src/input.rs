//! Platform text input (`EntityInputHandler`). Platform ranges are UTF-16
//! offsets into the document's body text; veil-doc takes UTF-8 offsets.

use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use crate::{editor::Editor, selection::Selection};

/// UTF-8 offset of a UTF-16 offset in `text` (clamped to the end).
pub(crate) fn utf8_offset(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

/// UTF-16 offset of a UTF-8 offset in `text`.
pub(crate) fn utf16_offset(text: &str, utf8: usize) -> usize {
    text[..utf8.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum()
}

fn to_utf8(text: &str, range: Range<usize>) -> Range<usize> {
    utf8_offset(text, range.start)..utf8_offset(text, range.end)
}

fn to_utf16(text: &str, range: Range<usize>) -> Range<usize> {
    utf16_offset(text, range.start)..utf16_offset(text, range.end)
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.doc.text();
        let range = to_utf8(&text, range);
        *adjusted_range = Some(to_utf16(&text, range.clone()));
        Some(text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.doc.text();
        let selection = self.selection();
        Some(UTF16Selection {
            range: to_utf16(&text, selection.range()),
            reversed: selection.head < selection.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let range = self.marked_range()?;
        Some(to_utf16(&self.doc.text(), range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A commit replaces the composition, keeping its marks.
        let composed = self.marked_range();
        let marks = self.marked.take().map(|m| m.marks);
        let target = match range {
            Some(range) => Some(to_utf8(&self.doc.text(), range)),
            None => composed,
        };
        if let Some(range) = target {
            self.select(
                Selection {
                    anchor: range.start,
                    head: range.end,
                },
                cx,
            );
        }
        self.type_text_with(text, marks, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marks = match &self.marked {
            Some(m) => m.marks,
            None => self.typing_marks(),
        };
        let target = match range {
            Some(range) => to_utf8(&self.doc.text(), range),
            None => self
                .marked_range()
                .unwrap_or_else(|| self.selection().range()),
        };
        if !target.is_empty() {
            let _ = self.doc.delete(target.clone());
        }
        // A composition never contains a line break.
        let text = new_text.replace('\n', "");
        let start = target.start;
        if !text.is_empty() {
            let _ = self.doc.insert(start, &text, marks);
        }
        let selection = match new_selected_range {
            Some(r) => Selection {
                anchor: start + utf8_offset(&text, r.start),
                head: start + utf8_offset(&text, r.end),
            },
            None => Selection::caret(start + text.len()),
        };
        self.select(selection, cx);
        if text.is_empty() {
            self.marked = None;
        } else {
            self.set_marked(start..start + text.len(), marks);
        }
        self.edited(true, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = to_utf8(&self.doc.text(), range_utf16);
        let caret = self.last_layout.caret_bounds(range.start);
        Some(Bounds::new(
            caret.origin + element_bounds.origin
                - gpui::point(gpui::px(0.), self.layout_state.scroll_top()),
            caret.size,
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.last_layout.offset_for_point(self.doc_point(point));
        Some(utf16_offset(&self.doc.text(), offset))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip() {
        let text = "a👍é\nb";
        assert_eq!(utf8_offset(text, 1), 1);
        assert_eq!(utf8_offset(text, 3), 5);
        assert_eq!(utf8_offset(text, 4), 7);
        assert_eq!(utf16_offset(text, 7), 4);
        assert_eq!(utf8_offset(text, 99), text.len());
    }
}
