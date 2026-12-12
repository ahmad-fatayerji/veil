//! The searchable form of each open tab, rebuilt only when its document
//! changes, so a keystroke in the search box never re-reads a document.

use std::{collections::HashMap, ops::Range, sync::Arc};

use veil_doc::{BlockKind, VeilDoc};

use super::matcher::{fold, Folded};

/// A tab larger than this is searched only while it is the current tab.
pub const LARGE_TAB_BYTES: usize = 4 * 1024 * 1024;

/// A heading line's content range.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub range: Range<usize>,
    pub level: u8,
}

#[derive(Clone, Debug, Default)]
pub struct TabText {
    pub text: Arc<str>,
    pub folded: Folded,
    pub headings: Vec<Heading>,
    pub title: String,
    pub title_folded: Folded,
    pub large: bool,
}

impl TabText {
    fn build(doc: &VeilDoc, title: &str) -> Self {
        let text: Arc<str> = doc.text().into();
        let headings = doc
            .snapshot()
            .into_iter()
            .filter_map(|block| match block.attrs.kind {
                BlockKind::Heading(level) if block.end > block.start => Some(Heading {
                    range: block.start..block.end,
                    level,
                }),
                _ => None,
            })
            .collect();
        Self {
            folded: fold(&text),
            large: text.len() > LARGE_TAB_BYTES,
            text,
            headings,
            title: title.to_owned(),
            title_folded: fold(title),
        }
    }

    /// The heading `at` sits under (or in): the last one starting at or
    /// before it.
    pub fn heading_before(&self, at: usize) -> Option<&Heading> {
        let index = self.headings.partition_point(|h| h.range.start <= at);
        index.checked_sub(1).map(|i| &self.headings[i])
    }

    /// The heading whose line contains `range`, if any.
    pub fn heading_containing(&self, range: &Range<usize>) -> Option<&Heading> {
        self.heading_before(range.start)
            .filter(|h| h.range.start <= range.start && range.end <= h.range.end)
    }
}

#[derive(Default)]
pub struct TextCache {
    entries: HashMap<u64, (Vec<u8>, TabText)>,
    builds: usize,
}

impl TextCache {
    /// The searchable text of tab `key`, rebuilt if `doc` changed since the
    /// last call. A changed title alone is refolded without a rebuild.
    pub fn get(&mut self, key: u64, doc: &VeilDoc, title: &str) -> &TabText {
        let version = doc.version();
        let stale = self
            .entries
            .get(&key)
            .is_none_or(|(cached, _)| *cached != version);
        if stale {
            self.builds += 1;
            self.entries
                .insert(key, (version, TabText::build(doc, title)));
        }
        let (_, text) = self.entries.get_mut(&key).expect("just inserted");
        if text.title != title {
            text.title = title.to_owned();
            text.title_folded = fold(title);
        }
        text
    }

    /// Tab `key`'s text as last fetched with [`Self::get`].
    pub fn text(&self, key: u64) -> Option<&TabText> {
        self.entries.get(&key).map(|(_, text)| text)
    }

    /// Forgets tabs that are no longer open.
    pub fn retain(&mut self, keys: &[u64]) {
        self.entries.retain(|key, _| keys.contains(key));
    }

    /// How many times a document was read (for tests).
    #[cfg(test)]
    pub fn builds(&self) -> usize {
        self.builds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veil_doc::{load_markdown, Marks};

    fn doc(markdown: &str) -> VeilDoc {
        let doc = VeilDoc::new();
        load_markdown(&doc, markdown, "t.md");
        doc
    }

    #[test]
    fn rebuilds_only_when_the_document_changes() {
        let doc = doc("# Plan\nbody\n");
        let mut cache = TextCache::default();
        cache.get(1, &doc, "T");
        cache.get(1, &doc, "T");
        assert_eq!(cache.builds(), 1);
        doc.insert(0, "x", Marks::default()).unwrap();
        cache.get(1, &doc, "T");
        assert_eq!(cache.builds(), 2);
    }

    #[test]
    fn collects_headings_with_ranges() {
        let doc = doc("intro\n# Plan\nbody\n## Risks\n");
        let mut cache = TextCache::default();
        let t = cache.get(1, &doc, "T");
        let names: Vec<_> = t
            .headings
            .iter()
            .map(|h| &t.text[h.range.clone()])
            .collect();
        assert_eq!(names, ["Plan", "Risks"]);
        let body = t.text.find("body").unwrap();
        assert_eq!(
            &t.text[t.heading_before(body).unwrap().range.clone()],
            "Plan"
        );
        assert!(t.heading_containing(&(body..body + 4)).is_none());
    }

    #[test]
    fn title_change_alone_refolds_title() {
        let doc = doc("body\n");
        let mut cache = TextCache::default();
        cache.get(1, &doc, "A");
        let t = cache.get(1, &doc, "Budget");
        assert_eq!(t.title, "Budget");
        assert_eq!(t.title_folded.text, "budget");
        assert_eq!(cache.builds(), 1);
    }

    #[test]
    fn flags_large_tabs() {
        let doc = VeilDoc::new();
        doc.insert(0, &"a".repeat(LARGE_TAB_BYTES + 1), Marks::default())
            .unwrap();
        let mut cache = TextCache::default();
        assert!(cache.get(1, &doc, "T").large);
    }

    #[test]
    fn retain_drops_closed_tabs() {
        let doc = doc("body\n");
        let mut cache = TextCache::default();
        cache.get(1, &doc, "T");
        cache.get(2, &doc, "T");
        cache.retain(&[2]);
        cache.get(1, &doc, "T");
        assert_eq!(cache.builds(), 3);
    }
}
