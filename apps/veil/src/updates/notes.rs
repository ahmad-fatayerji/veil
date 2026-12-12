//! Release notes as the release workflow writes them (a `# Veil x.y.z`
//! heading, `## Features` / `## Fixes` / `## Other changes` and one
//! Conventional Commit subject per bullet), read into sections to display.
//!
//! The feed's notes are not authenticated, so nothing here becomes a link
//! except a trailing `(#NN)` pull request number on the canonical repository.

/// The kind of a notes section, in display order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Features,
    Fixes,
    /// A heading the release workflow does not write.
    Named(String),
    Other,
}

impl Kind {
    fn from_heading(title: &str) -> Self {
        let lower = title.to_ascii_lowercase();
        if lower.contains("feature") {
            Kind::Features
        } else if lower.contains("fix") {
            Kind::Fixes
        } else if lower.contains("other") {
            Kind::Other
        } else {
            Kind::Named(title.to_owned())
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Kind::Features => "New",
            Kind::Fixes => "Fixes",
            Kind::Named(title) => title,
            Kind::Other => "Other changes",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The Conventional Commit scope, as `overlay` in `fix(overlay): …`.
    pub scope: Option<String>,
    pub text: String,
    /// A trailing `(#NN)`.
    pub pr: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: Kind,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    /// Text that is neither a heading nor a bullet.
    pub intro: Vec<String>,
    pub sections: Vec<Section>,
}

impl Notes {
    pub fn is_empty(&self) -> bool {
        self.intro.is_empty() && self.sections.iter().all(|s| s.items.is_empty())
    }
}

const TYPES: [&str; 11] = [
    "feat", "fix", "docs", "chore", "ci", "test", "build", "refactor", "perf", "style", "revert",
];

/// `feat(scope)!: subject (#12)` → scope, `Subject`, 12. Anything else is
/// kept as written.
pub fn item(line: &str) -> Item {
    let mut text = line.trim();
    let mut scope = None;
    if let Some((head, rest)) = text.split_once(':') {
        let head = head.trim_end_matches('!');
        let (kind, named) = match head.split_once('(') {
            Some((kind, rest)) => (kind, rest.strip_suffix(')')),
            None => (head, None),
        };
        if TYPES.contains(&kind) && (named.is_some() || !head.contains('(')) {
            scope = named.filter(|s| !s.is_empty()).map(str::to_owned);
            text = rest.trim();
        }
    }
    let mut pr = None;
    if let Some(open) = text.rfind("(#") {
        if let Some(number) = text[open + 2..]
            .strip_suffix(')')
            .and_then(|n| n.parse::<u32>().ok())
        {
            pr = Some(number);
            text = text[..open].trim_end();
        }
    }
    let mut chars = text.chars();
    let text = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    Item { scope, text, pr }
}

pub fn parse(notes: &str) -> Notes {
    let mut parsed = Notes::default();
    let mut current: Option<Section> = None;
    for line in notes.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            parsed.sections.extend(current.take());
            current = Some(Section {
                kind: Kind::from_heading(title.trim()),
                items: Vec::new(),
            });
        } else if line.starts_with("# ") {
            // The release title repeats the version shown above the notes.
        } else if let Some(bullet) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            current
                .get_or_insert_with(|| Section {
                    kind: Kind::Named("Changes".into()),
                    items: Vec::new(),
                })
                .items
                .push(item(bullet));
        } else {
            match current.as_mut() {
                Some(section) => section.items.push(Item {
                    scope: None,
                    text: line.to_owned(),
                    pr: None,
                }),
                None => parsed.intro.push(line.to_owned()),
            }
        }
    }
    parsed.sections.extend(current);
    parsed.sections.retain(|s| !s.items.is_empty());
    parsed.sections.sort_by(|a, b| a.kind.cmp(&b.kind));
    parsed
}

/// The canonical pull request page for `number`.
pub fn pull_request_url(number: u32) -> String {
    format!("https://github.com/ahmad-fatayerji/veil/pull/{number}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_notes() -> String {
        let feed: serde_json::Value =
            serde_json::from_slice(include_bytes!("latest-1.0.1.json")).unwrap();
        feed["notes"].as_str().unwrap().to_owned()
    }

    #[test]
    fn reads_the_release_workflow_sections_in_display_order() {
        let notes = parse(&feed_notes());
        let kinds: Vec<_> = notes.sections.iter().map(|s| s.kind.clone()).collect();
        assert_eq!(kinds, [Kind::Features, Kind::Fixes, Kind::Other]);
        assert_eq!(
            notes
                .sections
                .iter()
                .map(|s| s.items.len())
                .collect::<Vec<_>>(),
            [2, 5, 3]
        );
        assert!(notes.intro.is_empty(), "the # title is dropped");
    }

    #[test]
    fn splits_conventional_subjects_into_scope_text_and_pull_request() {
        let notes = parse(&feed_notes());
        let fixes = &notes.sections[1].items;
        assert_eq!(
            fixes[1],
            Item {
                scope: Some("overlay".into()),
                text: "Refine collaborator cursors and participant presence".into(),
                pr: None,
            }
        );
        assert_eq!(
            fixes[2],
            Item {
                scope: Some("desktop".into()),
                text: "Make quitting reliable with unsaved tabs, sessions and joins".into(),
                pr: Some(77),
            }
        );
        assert_eq!(fixes[0].scope, None);
        assert_eq!(
            fixes[0].text,
            "Recover dropped joins and stalled peer connections"
        );
    }

    #[test]
    fn keeps_anything_else_as_written() {
        assert_eq!(
            item("Improve: the way things look"),
            Item {
                scope: None,
                text: "Improve: the way things look".into(),
                pr: None,
            }
        );
        assert_eq!(item("feat!: breaking").text, "Breaking");
        assert_eq!(item("see (#notanumber)").pr, None);
        let notes = parse("Just a note.\n\nAnother line.");
        assert_eq!(notes.intro, ["Just a note.", "Another line."]);
        assert!(notes.sections.is_empty());
        assert!(parse("# Veil 2.0.0\n").is_empty());
        let named = parse("## Security\n- fix: patch");
        assert_eq!(named.sections[0].kind, Kind::Named("Security".into()));
    }
}
