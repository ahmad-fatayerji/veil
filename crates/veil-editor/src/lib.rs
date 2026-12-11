//! `veil-editor`: GPUI rich-text and Markdown-source editor views over a
//! [`veil_doc::VeilDoc`]. No networking, file IO or platform APIs.

mod editor;
mod element;
mod heights;
mod layout;
mod style;

pub use editor::{Editor, EditorEvent, EditorMode, RemoteCursor};
pub use style::EditorStyle;
