//! `veil-doc`: a GUI-free collaborative rich-text document built on `yrs`.
//!
//! The model follows the Quill/Delta convention: inline marks are text
//! attributes, and block formatting is stored as attributes on each line's
//! terminating `"\n"`.

mod doc;
mod model;

pub use doc::{UpdateSubscription, VeilDoc};
pub use model::{
    Block, BlockAttrs, BlockKind, DocError, Mark, Marks, Span, DOCUMENT_TEXT, HARD_BREAK,
    TITLE_TEXT,
};
