//! `veil-editor`: GPUI rich-text and Markdown-source editor views over a
//! [`veil_doc::VeilDoc`]. No networking, file IO or platform APIs.

mod actions;
mod caret;
mod clipboard;
mod commands;
mod editor;
mod element;
mod heights;
mod input;
mod layout;
pub mod markdown_format;
mod motion;
mod presence;
mod scroll;
mod selection;
pub mod shortcut_key;
mod source;
mod style;

pub use actions::{init, KEY_CONTEXT};
pub use caret::{document_caret, paint_document_caret, FieldCaret, SmoothCaret};
pub use commands::{command_for, ActiveFormat, Command};
pub use editor::{Editor, EditorEvent, EditorMode, RemoteCursor, ScrollAnchor};
pub use scroll::{EditorScroll, WheelGlide};
pub use selection::Selection;
pub use style::EditorStyle;
