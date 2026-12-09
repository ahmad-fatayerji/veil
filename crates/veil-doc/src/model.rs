//! Plain data types describing the document, plus their mapping to and from
//! yrs text attributes.

use yrs::types::Attrs;
use yrs::Any;

/// Name of the shared text holding the document body.
pub const DOCUMENT_TEXT: &str = "document";
/// Name of the shared text holding the document title.
pub const TITLE_TEXT: &str = "title";
/// Hard line break inside a single block (U+2028).
pub const HARD_BREAK: char = '\u{2028}';

/// Every line-attribute key stored on a line's terminating `'\n'`.
pub(crate) const BLOCK_KEYS: [&str; 6] = [
    "header",
    "list",
    "indent",
    "blockquote",
    "code-block",
    "rule",
];

/// Maximum list indentation level.
pub(crate) const MAX_INDENT: u8 = 8;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum DocError {
    #[error("offset not on a character boundary")]
    Boundary,
    #[error("offset out of range")]
    Range,
    #[error("text contains a line break; split the block instead")]
    Newline,
    #[error("update could not be decoded")]
    Update,
}

/// The set of inline marks applied to a run of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Marks {
    /// Attribute key for a mark.
    pub(crate) fn key(mark: Mark) -> &'static str {
        match mark {
            Mark::Bold => "bold",
            Mark::Italic => "italic",
            Mark::Strike => "strike",
            Mark::Code => "code",
        }
    }

    /// Writes every inline key; absent marks are `Null` so they clear any
    /// formatting already present.
    pub fn to_attrs(&self) -> Attrs {
        let mut attrs = Attrs::new();
        for (mark, on) in [
            (Mark::Bold, self.bold),
            (Mark::Italic, self.italic),
            (Mark::Strike, self.strike),
            (Mark::Code, self.code),
        ] {
            attrs.insert(Self::key(mark).into(), flag(on));
        }
        attrs
    }

    /// Reads inline marks, ignoring unknown keys.
    pub fn from_attrs(attrs: &Attrs) -> Self {
        let on = |mark| matches!(attrs.get(Self::key(mark)), Some(Any::Bool(true)));
        Marks {
            bold: on(Mark::Bold),
            italic: on(Mark::Italic),
            strike: on(Mark::Strike),
            code: on(Mark::Code),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BlockKind {
    #[default]
    Paragraph,
    Heading(u8),
    Bullet,
    Ordered,
    Task {
        checked: bool,
    },
    CodeBlock {
        language: String,
    },
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockAttrs {
    pub kind: BlockKind,
    pub indent: u8,
    pub quote: bool,
}

impl BlockAttrs {
    /// Writes every line-attribute key; absent ones are `Null`.
    pub fn to_attrs(&self) -> Attrs {
        let mut header = Any::Null;
        let mut list = Any::Null;
        let mut code_block = Any::Null;
        let mut rule = Any::Null;
        match &self.kind {
            BlockKind::Paragraph => {}
            BlockKind::Heading(level) => header = Any::from(i64::from((*level).clamp(1, 3))),
            BlockKind::Bullet => list = Any::from("bullet"),
            BlockKind::Ordered => list = Any::from("ordered"),
            BlockKind::Task { checked } => {
                list = Any::from(if *checked { "checked" } else { "unchecked" })
            }
            BlockKind::CodeBlock { language } => code_block = Any::from(language.as_str()),
            BlockKind::Rule => rule = Any::Bool(true),
        }
        let indent = self.indent.min(MAX_INDENT);
        let mut attrs = Attrs::new();
        attrs.insert("header".into(), header);
        attrs.insert("list".into(), list);
        attrs.insert(
            "indent".into(),
            if indent == 0 {
                Any::Null
            } else {
                Any::from(i64::from(indent))
            },
        );
        attrs.insert("blockquote".into(), flag(self.quote));
        attrs.insert("code-block".into(), code_block);
        attrs.insert("rule".into(), rule);
        attrs
    }

    /// Reads line attributes, ignoring unknown keys. `indent` is clamped to
    /// 8 and `header` to 1..=3. When several block kinds are present the
    /// precedence is rule, code block, heading, list.
    pub fn from_attrs(attrs: &Attrs) -> Self {
        let kind = if matches!(attrs.get("rule"), Some(Any::Bool(true))) {
            BlockKind::Rule
        } else if let Some(Any::String(language)) = attrs.get("code-block") {
            BlockKind::CodeBlock {
                language: language.to_string(),
            }
        } else if let Some(level) = attrs.get("header").and_then(as_int) {
            BlockKind::Heading(level.clamp(1, 3) as u8)
        } else {
            match attrs.get("list") {
                Some(Any::String(list)) => match &**list {
                    "bullet" => BlockKind::Bullet,
                    "ordered" => BlockKind::Ordered,
                    "checked" => BlockKind::Task { checked: true },
                    "unchecked" => BlockKind::Task { checked: false },
                    _ => BlockKind::Paragraph,
                },
                _ => BlockKind::Paragraph,
            }
        };
        let indent = attrs
            .get("indent")
            .and_then(as_int)
            .map_or(0, |n| n.clamp(0, i64::from(MAX_INDENT)) as u8);
        BlockAttrs {
            kind,
            indent,
            quote: matches!(attrs.get("blockquote"), Some(Any::Bool(true))),
        }
    }
}

/// A run of text with uniform marks. `text` may contain [`HARD_BREAK`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub marks: Marks,
}

/// One line of the document. `start..end` is the byte range of its content,
/// excluding the terminating `'\n'`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub attrs: BlockAttrs,
    pub spans: Vec<Span>,
    pub start: usize,
    pub end: usize,
}

fn flag(on: bool) -> Any {
    if on {
        Any::Bool(true)
    } else {
        Any::Null
    }
}

/// Integer value of a numeric attribute (peers may send whole floats).
fn as_int(value: &Any) -> Option<i64> {
    match value {
        Any::Number(n) => n
            .as_f64()
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(i64::MIN as f64, i64::MAX as f64) as i64),
        _ => None,
    }
}
