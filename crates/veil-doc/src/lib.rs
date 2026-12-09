//! `veil-doc`: a GUI-free collaborative rich-text document built on Loro.
//!
//! The model follows the Quill/Delta convention: inline marks are text
//! attributes, and block formatting is stored as attributes on each line's
//! terminating `"\n"`.

mod doc;
mod markdown;
mod model;

pub use doc::{ChangedLines, UpdateSubscription, VeilDoc};
pub use markdown::{
    apply_markdown, load_markdown, save_markdown, suggested_filename, write_blocks,
};
pub use model::{
    Block, BlockAttrs, BlockKind, DocError, Mark, Marks, Span, DOCUMENT_TEXT, HARD_BREAK,
    TITLE_TEXT,
};
