use std::sync::Arc;

use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, Styled, Subscription, Task, Window,
};
use veil_doc::{UpdateSubscription, VeilDoc};

use crate::{
    element::EditorElement,
    layout::{DocumentLayout, LayoutState},
    style::EditorStyle,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorMode {
    Rich,
    Markdown,
}

/// A collaborator's selection, as encoded veil-doc cursors.
#[derive(Clone, Debug)]
pub struct RemoteCursor {
    pub peer_id: u64,
    pub name: String,
    pub color: Hsla,
    pub anchor: Vec<u8>,
    pub head: Vec<u8>,
}

pub enum EditorEvent {
    Edited,
    SelectionChanged,
    Activity(veil_net::Activity),
    Focused,
    Blurred,
}

pub struct Editor {
    pub(crate) doc: Arc<VeilDoc>,
    pub(crate) style: EditorStyle,
    pub(crate) mode: EditorMode,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) remote_cursors: Vec<RemoteCursor>,
    pub(crate) layout_state: LayoutState,
    /// The last painted layout and the element bounds it was painted in.
    pub(crate) last_layout: Arc<DocumentLayout>,
    pub(crate) last_bounds: Option<Bounds<Pixels>>,
    _doc_changes: UpdateSubscription,
    _doc_task: Task<()>,
    _focus: [Subscription; 2],
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Editor {
    pub fn new(
        doc: Arc<VeilDoc>,
        style: EditorStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // veil-doc calls observers under its edit lock, possibly off the UI
        // thread: forward a wake-up and re-render on the foreground executor.
        let (changed, mut changes) = mpsc::unbounded::<()>();
        let doc_changes = doc.observe_changes(move |_| {
            let _ = changed.unbounded_send(());
        });
        let doc_task = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                // Coalesce a burst of changes into one notify.
                while changes.try_recv().is_ok() {}
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let focus_handle = cx.focus_handle();
        let focus = [
            cx.on_focus(&focus_handle, window, |_, _, cx| {
                cx.emit(EditorEvent::Focused);
                cx.notify();
            }),
            cx.on_blur(&focus_handle, window, |_, _, cx| {
                cx.emit(EditorEvent::Blurred);
                cx.notify();
            }),
        ];
        Self {
            layout_state: LayoutState::new(&doc, &style),
            last_layout: Arc::default(),
            last_bounds: None,
            doc,
            style,
            mode: EditorMode::Rich,
            focus_handle,
            remote_cursors: Vec::new(),
            _doc_changes: doc_changes,
            _doc_task: doc_task,
            _focus: focus,
        }
    }

    pub fn doc(&self) -> &Arc<VeilDoc> {
        &self.doc
    }

    pub fn mode(&self) -> EditorMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            cx.notify();
        }
    }

    pub fn style(&self) -> &EditorStyle {
        &self.style
    }

    pub fn set_style(&mut self, style: EditorStyle, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    pub fn set_remote_cursors(&mut self, cursors: Vec<RemoteCursor>, cx: &mut Context<Self>) {
        self.remote_cursors = cursors;
        cx.notify();
    }

    /// The local selection as encoded sticky indexes, for presence.
    /// `None` until the editor has a selection (Task 3).
    pub fn local_cursor(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        None
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .child(EditorElement::new(cx.entity()))
    }
}
