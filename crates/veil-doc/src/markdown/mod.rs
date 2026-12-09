//! Markdown import and export.

pub(crate) mod parse;
mod write;

use crate::VeilDoc;

pub use write::write_blocks;

/// The document as Markdown: the title as a leading `# ` heading, then the
/// body. Empty documents give `""`; otherwise the output ends with one `\n`.
pub fn save_markdown(doc: &VeilDoc) -> String {
    write_blocks(&doc.title(), &doc.snapshot())
}

/// Initializes a fresh document from Markdown `source`, once, before it is
/// shown or shared.
///
/// A leading H1 becomes the title; otherwise the title is the file name of
/// `filename` without its directory and a `.md` extension. Nesting is
/// flattened and Markdown the model cannot hold stays visible as its source
/// text (see the parser). Everything is written in one transaction that undo
/// does not track. A document that already has a body or a title is left
/// untouched: loading never merges into existing content.
pub fn load_markdown(doc: &VeilDoc, source: &str, filename: &str) {
    let (title, blocks) = parse::parse_blocks(source);
    let file_title = title.as_deref().unwrap_or_else(|| file_stem(filename));
    doc.load_blocks(file_title, &blocks, Some((source, title.as_deref())));
}

/// `path`'s last component without a `.md` extension (any case).
fn file_stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let cut = name.len().saturating_sub(3);
    match name.get(cut..) {
        Some(ext) if ext.eq_ignore_ascii_case(".md") => &name[..cut],
        _ => name,
    }
}

/// A file name for a document titled `title`, valid on Windows: control
/// characters and `<>:"/\|?*` become `-`, the name is trimmed, cut to 100
/// characters and stripped of trailing dots and spaces (`Untitled` if
/// nothing is left), reserved device names get a `_` prefix, and `.md` is
/// appended.
pub fn suggested_filename(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| {
            if c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cut: String = replaced.trim().chars().take(100).collect();
    let mut name = cut.trim_end_matches(['.', ' ']).to_owned();
    if name.is_empty() {
        name = "Untitled".to_owned();
    }
    if is_reserved(&name) {
        name.insert(0, '_');
    }
    name.push_str(".md");
    name
}

/// `con`, `prn`, `aux`, `nul`, `com1`-`com9` or `lpt1`-`lpt9` (any case),
/// alone or followed by a `.`.
fn is_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    match base.as_str() {
        "con" | "prn" | "aux" | "nul" => true,
        _ => {
            let b = base.as_bytes();
            b.len() == 4
                && (base.starts_with("com") || base.starts_with("lpt"))
                && (b'1'..=b'9').contains(&b[3])
        }
    }
}

/// Makes a live document match edited Markdown `source` (e.g. typed in a
/// source view): the title becomes the leading H1 (or `""` without one) and
/// the body the parsed blocks.
///
/// Only the differences are written (a character diff, then formatting of
/// just the runs and lines that differ), so concurrent edits elsewhere
/// survive. It is one local transaction and its own undo step, never merged
/// with typing just before or after.
pub fn apply_markdown(doc: &VeilDoc, source: &str) {
    if doc.try_apply_source_edit(source) {
        return;
    }
    let (title, blocks) = parse::parse_blocks(source);
    doc.apply_blocks(title.as_deref(), &blocks, source);
}
