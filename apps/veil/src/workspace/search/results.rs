//! The grouped result list, its caps, the counter's order and which
//! row is selected after typing.

use std::ops::Range;

use super::{
    actions::SearchAction,
    matcher::{find_all, fold_query, fuzzy_score, snippet, Snippet},
    text::TabText,
};

/// Match rows (sections and matches, in every tab) the list shows at most.
pub const ROW_CAP: usize = 200;
/// Match rows one other tab shows at most before a "+N more" row.
pub const PER_TAB_CAP: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Sections,
    ThisDocument,
    OtherTabs,
    Tabs,
    Actions,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sections => "Sections",
            Self::ThisDocument => "This document",
            Self::OtherTabs => "Other tabs",
            Self::Tabs => "Tabs",
            Self::Actions => "Actions",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// The tab's title matches.
    Title {
        tab: u64,
    },
    /// A match inside a heading line.
    Section {
        tab: u64,
        range: Range<usize>,
        snippet: Snippet,
    },
    Match {
        tab: u64,
        range: Range<usize>,
        heading: Option<String>,
        snippet: Snippet,
    },
    /// The rest of another tab's matches.
    More {
        tab: u64,
        count: usize,
    },
    Tab {
        tab: u64,
    },
    Action(SearchAction),
}

impl Row {
    /// A match in a document (not a title, tab or action).
    pub fn is_match(&self) -> bool {
        matches!(self, Row::Section { .. } | Row::Match { .. })
    }

    /// The tab and range of a match row.
    pub fn target(&self) -> Option<(u64, &Range<usize>)> {
        match self {
            Row::Section { tab, range, .. } | Row::Match { tab, range, .. } => Some((*tab, range)),
            _ => None,
        }
    }
}

pub struct Input<'a> {
    pub query: &'a str,
    pub current: Option<(u64, &'a TabText)>,
    /// Other document tabs: key, label, text.
    pub others: Vec<(u64, &'a str, &'a TabText)>,
    /// Every tab but the current one: key, label.
    pub tabs: Vec<(u64, &'a str)>,
    /// The actions that apply now.
    pub actions: Vec<SearchAction>,
    /// The caret in the current document when search opened.
    pub caret: usize,
}

#[derive(Default)]
pub struct Results {
    pub rows: Vec<Row>,
    pub groups: Vec<(Group, Range<usize>)>,
    pub current_tab: Option<u64>,
    /// Every match in the current document, uncapped, in document order.
    pub highlights: Vec<Range<usize>>,
    /// The counter's order: heading matches, then the others (list order).
    pub enter_order: Vec<Range<usize>>,
    pub selected: Option<usize>,
}

impl Results {
    /// The row showing the current document's match `range`.
    pub fn row_of(&self, range: &Range<usize>) -> Option<usize> {
        let tab = self.current_tab?;
        self.rows
            .iter()
            .position(|row| row.target() == Some((tab, range)))
    }

    /// The counter position of row `row`, when it is a current-document match.
    pub fn enter_index(&self, row: usize) -> Option<usize> {
        let (tab, range) = self.rows.get(row)?.target()?;
        if Some(tab) != self.current_tab {
            return None;
        }
        self.enter_order.iter().position(|r| r == range)
    }

    /// `n of m` for the current document, with `current` an index into
    /// [`Self::enter_order`].
    pub fn counter(&self, current: Option<usize>) -> String {
        let total = self.enter_order.len();
        if total == 0 {
            let any = self
                .rows
                .iter()
                .any(|row| row.is_match() || matches!(row, Row::Title { .. }));
            return if any {
                "0 of 0".into()
            } else {
                "No results".into()
            };
        }
        format!("{} of {total}", current.map_or(0, |i| i + 1))
    }

    fn push_group(&mut self, group: Group, rows: Vec<Row>) {
        if rows.is_empty() {
            return;
        }
        let start = self.rows.len();
        self.rows.extend(rows);
        self.groups.push((group, start..self.rows.len()));
    }
}

/// Sorts `items` by their loose match against `query`, best first, keeping
/// the original order between equals and dropping non-matches.
fn ranked<T: Copy>(items: impl IntoIterator<Item = (T, u32)>) -> Vec<T> {
    let mut scored: Vec<(usize, T, u32)> = items
        .into_iter()
        .enumerate()
        .map(|(i, (item, score))| (i, item, score))
        .collect();
    scored.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(_, item, _)| item).collect()
}

pub fn build(input: &Input) -> Results {
    let mut results = Results {
        current_tab: input.current.map(|(key, _)| key),
        ..Results::default()
    };
    if input.query.trim().is_empty() {
        let rows = input.actions.iter().copied().map(Row::Action).collect();
        results.push_group(Group::Actions, rows);
        results.selected = (!results.rows.is_empty()).then_some(0);
        return results;
    }
    let query = fold_query(input.query);
    let mut budget = ROW_CAP;

    let mut sections = Vec::new();
    let mut body = Vec::new();
    if let Some((key, text)) = input.current {
        if !find_all(&text.title_folded, &query).is_empty() {
            sections.push(Row::Title { tab: key });
        }
        let hits = find_all(&text.folded, &query);
        let (heading_hits, body_hits): (Vec<_>, Vec<_>) = hits
            .iter()
            .cloned()
            .partition(|range| text.heading_containing(range).is_some());
        results.highlights = hits;
        results.enter_order = heading_hits.iter().chain(&body_hits).cloned().collect();
        for range in heading_hits.into_iter().take(budget) {
            sections.push(Row::Section {
                tab: key,
                snippet: snippet(&text.text, range.clone()),
                range,
            });
        }
        budget -= sections.iter().filter(|r| r.is_match()).count();
        for range in body_hits.into_iter().take(budget) {
            body.push(match_row(key, text, range));
        }
        budget -= body.len();
    }

    let mut others = Vec::new();
    for (key, _, text) in &input.others {
        if text.large || budget == 0 {
            continue;
        }
        let hits = find_all(&text.folded, &query);
        let shown = hits.len().min(PER_TAB_CAP).min(budget);
        budget -= shown;
        let rest = hits.len() - shown;
        others.extend(
            hits.into_iter()
                .take(shown)
                .map(|range| match_row(*key, text, range)),
        );
        if rest > 0 {
            others.push(Row::More {
                tab: *key,
                count: rest,
            });
        }
    }

    let tabs = ranked(
        input
            .tabs
            .iter()
            .filter_map(|(key, label)| Some((*key, fuzzy_score(label, input.query)?))),
    );
    let actions = ranked(
        input
            .actions
            .iter()
            .filter_map(|action| Some((*action, fuzzy_score(action.label(), input.query)?))),
    );

    results.push_group(Group::Sections, sections);
    results.push_group(Group::ThisDocument, body);
    results.push_group(Group::OtherTabs, others);
    results.push_group(
        Group::Tabs,
        tabs.into_iter().map(|tab| Row::Tab { tab }).collect(),
    );
    results.push_group(
        Group::Actions,
        actions.into_iter().map(Row::Action).collect(),
    );
    results.selected = default_selection(&results, input.caret);
    results
}

fn match_row(tab: u64, text: &TabText, range: std::ops::Range<usize>) -> Row {
    Row::Match {
        tab,
        heading: text
            .heading_before(range.start)
            .map(|h| text.text[h.range.clone()].to_owned()),
        snippet: snippet(&text.text, range.clone()),
        range,
    }
}

/// The first heading match, else the first current-document match at or
/// after the caret, else the first current-document match. Never an action,
/// tab or another tab's match: typing alone must not arm one for Enter.
fn default_selection(results: &Results, caret: usize) -> Option<usize> {
    let current = results.current_tab?;
    let rows = &results.rows;
    rows.iter()
        .position(|row| matches!(row, Row::Section { tab, .. } if *tab == current))
        .or_else(|| {
            rows.iter().position(
                |row| matches!(row, Row::Match { tab, range, .. } if *tab == current && range.start >= caret),
            )
        })
        .or_else(|| {
            rows.iter()
                .position(|row| matches!(row, Row::Match { tab, .. } if *tab == current))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::search::text::TextCache;
    use veil_doc::{load_markdown, VeilDoc};

    fn texts(docs: &[(&str, &str)]) -> Vec<TabText> {
        let mut cache = TextCache::default();
        docs.iter()
            .enumerate()
            .map(|(i, (title, markdown))| {
                let doc = VeilDoc::new();
                load_markdown(&doc, markdown, "t.md");
                cache.get(i as u64, &doc, title).clone()
            })
            .collect()
    }

    fn input<'a>(query: &'a str, texts: &'a [TabText]) -> Input<'a> {
        Input {
            query,
            current: texts.first().map(|t| (0, t)),
            others: texts
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, t)| (i as u64, "Other", t))
                .collect(),
            tabs: Vec::new(),
            actions: SearchAction::ALL.to_vec(),
            caret: 0,
        }
    }

    fn groups(results: &Results) -> Vec<Group> {
        results.groups.iter().map(|(g, _)| *g).collect()
    }

    #[test]
    fn groups_appear_in_spec_order_and_empty_groups_hide() {
        let t = texts(&[("T", "intro\n# Plan\nthe plan is\n"), ("U", "plan b\n")]);
        let mut i = input("plan", &t);
        i.tabs = vec![(1, "Plans")];
        i.actions = vec![SearchAction::NewDocument, SearchAction::Share];
        let r = build(&i);
        assert_eq!(
            groups(&r),
            [
                Group::Sections,
                Group::ThisDocument,
                Group::OtherTabs,
                Group::Tabs
            ]
        );
        let r = build(&input("new doc", &t));
        assert_eq!(groups(&r), [Group::Actions]);
    }

    #[test]
    fn heading_matches_go_to_sections_not_this_document() {
        let t = texts(&[("T", "intro\n# Budget\nthe budget\n")]);
        let r = build(&input("budget", &t));
        assert!(matches!(r.rows[0], Row::Section { .. }));
        assert!(matches!(r.rows[1], Row::Match { .. }));
        assert_eq!(r.rows.iter().filter(|r| r.is_match()).count(), 2);
    }

    #[test]
    fn title_hit_is_first_section_and_not_counted() {
        let t = texts(&[("Budget notes", "a budget\nb budget\n")]);
        let r = build(&input("budget", &t));
        assert_eq!(r.rows[0], Row::Title { tab: 0 });
        assert_eq!(r.counter(Some(0)), "1 of 2");
        assert_eq!(r.highlights.len(), 2);
    }

    #[test]
    fn default_selection_prefers_first_section() {
        let t = texts(&[("T", "the plan\n# Plan\n")]);
        let r = build(&input("plan", &t));
        assert!(matches!(r.rows[r.selected.unwrap()], Row::Section { .. }));
    }

    #[test]
    fn default_selection_is_first_body_match_after_caret() {
        let t = texts(&[("T", "one x\ntwo x\n")]);
        let mut i = input("x", &t);
        i.caret = 5;
        let r = build(&i);
        let Row::Match { range, .. } = &r.rows[r.selected.unwrap()] else {
            panic!("not a match");
        };
        assert_eq!(&t[0].text[range.start - 4..range.end], "two x");
        i.caret = 100;
        assert_eq!(build(&i).selected, Some(0));
    }

    #[test]
    fn typing_never_selects_an_action() {
        let t = texts(&[("T", "nothing here\n"), ("U", "save me\n")]);
        let mut i = input("save", &t);
        i.tabs = vec![(1, "Save list")];
        let r = build(&i);
        assert!(r.rows.contains(&Row::Action(SearchAction::SaveDocument)));
        assert!(r.rows.iter().any(|row| matches!(row, Row::Tab { .. })));
        assert!(r
            .rows
            .iter()
            .any(|row| matches!(row, Row::Match { tab: 1, .. })));
        assert_eq!(r.selected, None);
    }

    #[test]
    fn empty_query_lists_available_actions_with_first_selected() {
        let t = texts(&[("T", "body\n")]);
        let mut i = input("  ", &t);
        i.actions = vec![SearchAction::NewDocument, SearchAction::Settings];
        let r = build(&i);
        assert_eq!(
            r.rows,
            [
                Row::Action(SearchAction::NewDocument),
                Row::Action(SearchAction::Settings)
            ]
        );
        assert_eq!(r.selected, Some(0));
    }

    #[test]
    fn other_tabs_cap_at_20_with_a_more_row() {
        let other = "x\n".repeat(25);
        let t = texts(&[("T", "none\n"), ("U", &other)]);
        let r = build(&input("x", &t));
        let others: Vec<_> = r.rows.iter().filter(|r| r.target().is_some()).collect();
        assert_eq!(others.len(), PER_TAB_CAP);
        assert!(r.rows.contains(&Row::More { tab: 1, count: 5 }));
    }

    #[test]
    fn rows_cap_at_200_but_highlights_do_not() {
        let t = texts(&[("T", &"x\n".repeat(300))]);
        let r = build(&input("x", &t));
        assert_eq!(r.rows.iter().filter(|r| r.is_match()).count(), ROW_CAP);
        assert_eq!(r.highlights.len(), 300);
        assert_eq!(r.enter_order.len(), 300);
    }

    #[test]
    fn large_other_tab_is_skipped() {
        let mut t = texts(&[("T", "none\n"), ("U", "x\n")]);
        t[1].large = true;
        let r = build(&input("x", &t));
        assert!(!groups(&r).contains(&Group::OtherTabs));
    }

    #[test]
    fn enter_order_is_headings_then_body() {
        let t = texts(&[("T", "x one\n# x head\nx two\n")]);
        let r = build(&input("x", &t));
        let heading = t[0].headings[0].range.clone();
        assert!(heading.contains(&r.enter_order[0].start));
        assert!(r.enter_order[1].start < r.enter_order[2].start);
        assert_eq!(r.enter_index(r.row_of(&r.enter_order[1]).unwrap()), Some(1));
    }

    #[test]
    fn counter_says_no_results_only_when_nothing_matches() {
        let t = texts(&[("T", "none\n"), ("U", "x\n")]);
        assert_eq!(build(&input("x", &t)).counter(None), "0 of 0");
        assert_eq!(build(&input("zzz", &t)).counter(None), "No results");
    }
}
