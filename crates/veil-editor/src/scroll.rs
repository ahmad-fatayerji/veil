//! The editor's scroll position, shared with a scrollbar outside it.
//!
//! The editor scrolls itself (it lays out only the lines around the
//! viewport), so a scrollbar cannot use a gpui scroll handle. Each prepaint
//! publishes where the viewport is here; a scrollbar reads it and asks for a
//! new top, which the next prepaint applies.

use std::{cell::Cell, rc::Rc};

use gpui::{Bounds, Pixels};

#[derive(Default)]
struct State {
    bounds: Cell<Bounds<Pixels>>,
    top: Cell<Pixels>,
    content: Cell<Pixels>,
    requested: Cell<Option<Pixels>>,
    /// The content height when a thumb drag began: line heights still being
    /// measured must not move the thumb under the pointer.
    dragging: Cell<Option<Pixels>>,
}

/// A handle on an [`crate::Editor`]'s scroll position, from
/// [`crate::Editor::scroll`].
#[derive(Clone, Default)]
pub struct EditorScroll(Rc<State>);

impl EditorScroll {
    /// The editor's bounds at its last prepaint.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.bounds.get()
    }

    /// The top of the viewport in the document, including any requested top
    /// not yet applied.
    pub fn top(&self) -> Pixels {
        self.0.requested.get().unwrap_or(self.0.top.get())
    }

    /// The document's height with its padding. Lines not yet shaped count at
    /// an estimate, so this settles as you scroll.
    pub fn content_height(&self) -> Pixels {
        self.0.dragging.get().unwrap_or(self.0.content.get())
    }

    /// Scrolls the viewport's top to `top` at the next paint (clamped there).
    /// The caller notifies the view that renders the editor.
    pub fn request_top(&self, top: Pixels) {
        self.0.requested.set(Some(top));
    }

    pub fn start_drag(&self) {
        self.0.dragging.set(Some(self.0.content.get()));
    }

    pub fn end_drag(&self) {
        self.0.dragging.set(None);
    }

    pub(crate) fn take_request(&self) -> Option<Pixels> {
        self.0.requested.take()
    }

    pub(crate) fn publish(&self, bounds: Bounds<Pixels>, top: Pixels, content: Pixels) {
        self.0.bounds.set(bounds);
        self.0.top.set(top);
        self.0.content.set(content);
    }
}
