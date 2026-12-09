//! Markdown import and export.

mod write;

use crate::VeilDoc;

pub use write::write_blocks;

/// The document as Markdown: the title as a leading `# ` heading, then the
/// body. Empty documents give `""`; otherwise the output ends with one `\n`.
pub fn save_markdown(doc: &VeilDoc) -> String {
    write_blocks(&doc.title(), &doc.snapshot())
}
