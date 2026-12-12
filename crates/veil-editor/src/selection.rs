//! Local selection and the text motions over one block's text.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// A selection in body byte offsets. `head` is where the caret is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }
}

/// Next grapheme boundary after `at` in `text`, if any.
pub(crate) fn next_grapheme(text: &str, at: usize) -> Option<usize> {
    text.grapheme_indices(true)
        .map(|(i, g)| i + g.len())
        .find(|&end| end > at)
}

/// Previous grapheme boundary before `at` in `text`, if any.
pub(crate) fn prev_grapheme(text: &str, at: usize) -> Option<usize> {
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&start| start < at)
        .last()
}

fn is_space(segment: &str) -> bool {
    segment.chars().all(char::is_whitespace)
}

/// Start of the next word after `at` (Windows Ctrl+Right), or the text's end.
pub(crate) fn next_word(text: &str, at: usize) -> usize {
    text.split_word_bound_indices()
        .find(|&(i, w)| i > at && !is_space(w))
        .map_or(text.len(), |(i, _)| i)
}

/// Start of the word before `at` (Ctrl+Left), or 0.
pub(crate) fn prev_word(text: &str, at: usize) -> usize {
    text.split_word_bound_indices()
        .rev()
        .find(|&(i, w)| i < at && !is_space(w))
        .map_or(0, |(i, _)| i)
}

/// The word (or whitespace run) around `at`, for double-click.
pub(crate) fn word_at(text: &str, at: usize) -> Range<usize> {
    let all: Vec<Range<usize>> = text
        .split_word_bound_indices()
        .map(|(i, w)| i..i + w.len())
        .collect();
    let word = |r: &&Range<usize>| !is_space(&text[(*r).clone()]);
    // Prefer a word over the whitespace it touches.
    all.iter()
        .filter(word)
        .find(|r| r.contains(&at))
        .or_else(|| all.iter().filter(word).find(|r| r.end == at))
        .or_else(|| all.iter().find(|r| r.contains(&at)))
        .cloned()
        .unwrap_or(at..at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes_include_combining_marks_and_modifiers() {
        let text = "e\u{301}👍🏽x";
        assert_eq!(next_grapheme(text, 0), Some(3));
        assert_eq!(next_grapheme(text, 3), Some(11));
        assert_eq!(next_grapheme(text, 12), None);
        assert_eq!(prev_grapheme(text, 11), Some(3));
        assert_eq!(prev_grapheme(text, 0), None);
    }

    #[test]
    fn words_skip_whitespace_and_punctuation_stops() {
        let text = "hello, big world";
        assert_eq!(next_word(text, 0), 5);
        assert_eq!(next_word(text, 5), 7);
        assert_eq!(prev_word(text, 16), 11);
        assert_eq!(prev_word(text, 7), 5);
        assert_eq!(word_at(text, 8), 7..10);
        assert_eq!(word_at(text, 10), 7..10);
        assert_eq!(word_at("a  b", 2), 1..3);
    }
}
