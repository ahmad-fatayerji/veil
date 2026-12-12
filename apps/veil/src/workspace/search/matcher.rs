//! Case-insensitive matching that keeps the original text's byte offsets,
//! loose matching for names, and the context snippets shown under a match.

use std::ops::Range;

/// Characters of context on each side of a match in a snippet.
pub const SNIPPET_RADIUS: usize = 20;

/// Text folded to lowercase, with a map back to the original byte offsets.
/// Folding can change byte lengths (`İ` is 2 bytes and folds to 3), so the
/// folded offsets cannot be used directly.
#[derive(Clone, Debug, Default)]
pub struct Folded {
    pub text: String,
    /// For each folded byte, the original byte range of the character it
    /// came from. Empty for ASCII text, whose offsets do not change.
    map: Vec<(u32, u32)>,
}

impl Folded {
    /// The original range covering folded bytes `range`, widened to whole
    /// original characters.
    fn original(&self, range: Range<usize>) -> Range<usize> {
        if self.map.is_empty() {
            return range;
        }
        let start = self.map[range.start].0 as usize;
        let end = self.map[range.end - 1].1 as usize;
        start..end
    }
}

pub fn fold(text: &str) -> Folded {
    // The common case: lowercasing ASCII keeps every offset.
    if text.is_ascii() {
        return Folded {
            text: text.to_ascii_lowercase(),
            map: Vec::new(),
        };
    }
    let mut folded = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len());
    for (start, c) in text.char_indices() {
        let end = start + c.len_utf8();
        let before = folded.len();
        folded.extend(c.to_lowercase());
        map.extend(std::iter::repeat_n(
            (start as u32, end as u32),
            folded.len() - before,
        ));
    }
    Folded { text: folded, map }
}

/// The query as [`find_all`] expects it.
pub fn fold_query(query: &str) -> String {
    query.chars().flat_map(char::to_lowercase).collect()
}

/// Every non-overlapping occurrence of the folded `query`, as original byte
/// ranges in order. Empty for an empty query.
pub fn find_all(folded: &Folded, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (at, hit) in folded.text.match_indices(query) {
        let range = folded.original(at..at + hit.len());
        // Widening to whole characters can make neighbours touch or overlap.
        if ranges.last().is_some_and(|last| range.start < last.end) {
            continue;
        }
        ranges.push(range);
    }
    ranges
}

/// A loose match of `query` against an action or tab name: each
/// whitespace-separated query word must appear, in order, as a subsequence
/// after the previous word. Higher is better; `None` is no match.
pub fn fuzzy_score(name: &str, query: &str) -> Option<u32> {
    let name: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let mut at = 0;
    let mut score = 0;
    let mut any = false;
    for word in query.split_whitespace() {
        let mut previous: Option<usize> = None;
        for q in word.chars().flat_map(char::to_lowercase) {
            let found = (at..name.len()).find(|&i| name[i] == q)?;
            score += 1;
            if found == 0 || !name[found - 1].is_alphanumeric() {
                score += 3;
            }
            if previous.is_some_and(|p| p + 1 == found) {
                score += 2;
            }
            previous = Some(found);
            at = found + 1;
            any = true;
        }
    }
    any.then_some(score)
}

/// A match and the words around it, on its own line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snippet {
    pub before: String,
    pub hit: String,
    pub after: String,
}

/// Up to [`SNIPPET_RADIUS`] characters each side of `range`, stopping at line
/// ends, with `…` where the line was cut.
pub fn snippet(text: &str, range: Range<usize>) -> Snippet {
    // Only ever look SNIPPET_RADIUS + 1 characters each way, so a match in
    // a very long paragraph costs the same as one in a short line.
    let mut head: Vec<char> = text[..range.start]
        .chars()
        .rev()
        .take_while(|&c| c != '\n')
        .take(SNIPPET_RADIUS + 1)
        .collect();
    let cut_head = head.len() > SNIPPET_RADIUS;
    head.truncate(SNIPPET_RADIUS);
    let mut before: String = head.into_iter().rev().collect();
    if cut_head {
        before.insert(0, '…');
    }
    let mut tail = text[range.end..]
        .chars()
        .take_while(|&c| c != '\n')
        .take(SNIPPET_RADIUS + 1);
    let mut after: String = tail.by_ref().take(SNIPPET_RADIUS).collect();
    if tail.next().is_some() {
        after.push('…');
    }
    Snippet {
        before,
        hit: text[range].replace('\n', " "),
        after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_case_insensitively() {
        let f = fold("Budget and BUDGET");
        assert_eq!(find_all(&f, &fold_query("budget")), vec![0..6, 11..17]);
    }

    #[test]
    fn fold_keeps_offsets_for_length_changing_chars() {
        // 'İ' is 2 bytes and folds to "i̇" (3 bytes).
        let text = "İstanbul İstanbul";
        let ranges = find_all(&fold(text), &fold_query("stanbul"));
        assert_eq!(
            ranges.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["stanbul", "stanbul"]
        );
        for r in &ranges {
            assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
        }
        // A match inside a fold widens to the whole original character.
        assert_eq!(find_all(&fold("İ"), "i"), vec![0..2]);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(find_all(&fold("aaaa"), "aa"), vec![0..2, 2..4]);
    }

    #[test]
    fn empty_query_finds_nothing() {
        assert!(find_all(&fold("abc"), "").is_empty());
    }

    #[test]
    fn fuzzy_matches_word_prefixes() {
        assert!(fuzzy_score("Copy invite link", "cpy inv").is_some());
        assert!(fuzzy_score("Copy invite link", "xyz").is_none());
        assert!(fuzzy_score("Copy invite link", "   ").is_none());
        // Consecutive letters from a word start beat scattered ones.
        assert!(fuzzy_score("Save document", "sa") > fuzzy_score("Show / hide overlay", "sa"));
    }

    #[test]
    fn snippet_cuts_at_line_ends_and_char_boundaries() {
        let text = "first line\nthe budget is fixed at ten thousand euros for now\nlast";
        let s = snippet(text, 15..21);
        assert_eq!(s.hit, "budget");
        assert_eq!(s.before, "the ");
        assert!(!s.before.contains('\n') && !s.after.contains('\n'));
        assert!(s.after.ends_with('…'));
    }

    #[test]
    fn snippet_handles_multibyte_context() {
        let text = "ééééééééééééééééééééééééé budget";
        let at = text.find("budget").unwrap();
        let s = snippet(text, at..at + 6);
        assert!(s.before.starts_with('…'));
        assert_eq!(s.before.chars().count(), SNIPPET_RADIUS + 1);
    }
}
