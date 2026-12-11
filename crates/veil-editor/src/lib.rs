//! `veil-editor`: GPUI rich-text and Markdown-source editor views over a
//! [`veil_doc::VeilDoc`]. No networking, file IO or platform APIs.

mod actions;
mod editor;
mod element;
mod heights;
mod layout;
mod motion;
mod selection;
mod style;

pub use actions::{init, KEY_CONTEXT};
pub use editor::{Editor, EditorEvent, EditorMode, RemoteCursor};
pub use selection::Selection;
pub use style::EditorStyle;
