use std::{sync::Arc, time::Duration};

use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, Styled, Subscription, Task, Window,
};
use veil_doc::{Marks, UpdateSubscription, VeilDoc};

use crate::{
    actions::KEY_CONTEXT,
    element::EditorElement,
    layout::{DocumentLayout, LayoutState},
    motion::Drag,
    selection::Selection,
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
    /// Local selection as veil-doc cursors, so remote edits never move it.
    selection: StoredSelection,
    /// Column kept across vertical motion.
    pub(crate) goal_x: Option<Pixels>,
    /// Scroll the caret into view at the next paint.
    pub(crate) autoscroll: bool,
    pub(crate) drag: Drag,
    /// Marks for the next typed text, toggled on a caret; valid only while
    /// the caret stays at that offset.
    pub(crate) pending_marks: Option<(usize, Marks)>,
    /// IME composition text, which lives in the document.
    pub(crate) marked: Option<Marked>,
    pub(crate) caret_visible: bool,
    /// A selection change in the current blink period keeps the caret lit.
    blink_hold: bool,
    _doc_changes: UpdateSubscription,
    _doc_task: Task<()>,
    _blink: Task<()>,
    _focus: [Subscription; 2],
}

struct StoredSelection {
    anchor: Vec<u8>,
    head: Vec<u8>,
    /// Used when a cursor cannot be encoded or resolved.
    fallback: Selection,
}

/// An IME composition: sticky cursors around its text, and its marks.
pub(crate) struct Marked {
    start: Vec<u8>,
    end: Vec<u8>,
    fallback: std::ops::Range<usize>,
    pub(crate) marks: Marks,
}

impl Editor {
    pub(crate) fn set_marked(&mut self, range: std::ops::Range<usize>, marks: Marks) {
        self.marked = Some(Marked {
            // Starts stick to the composed text, so typing before it moves it.
            start: self.doc.cursor_at(range.start, true),
            end: self.doc.cursor_at(range.end, false),
            fallback: range,
            marks,
        });
    }

    /// The composition's range in the document's current state.
    pub(crate) fn marked_range(&self) -> Option<std::ops::Range<usize>> {
        let m = self.marked.as_ref()?;
        let start = self
            .doc
            .resolve_cursor(&m.start)
            .unwrap_or(m.fallback.start);
        let end = self.doc.resolve_cursor(&m.end).unwrap_or(m.fallback.end);
        Some(start..end.max(start))
    }
}

const BLINK: Duration = Duration::from_millis(500);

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
        let blink = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if this.update(cx, |editor, cx| editor.blink(cx)).is_err() {
                break;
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
            selection: StoredSelection {
                anchor: Vec::new(),
                head: Vec::new(),
                fallback: Selection::default(),
            },
            goal_x: None,
            autoscroll: false,
            drag: Drag::None,
            pending_marks: None,
            marked: None,
            caret_visible: true,
            blink_hold: false,
            _doc_changes: doc_changes,
            _doc_task: doc_task,
            _blink: blink,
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
    pub fn local_cursor(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        let StoredSelection { anchor, head, .. } = &self.selection;
        (!anchor.is_empty() && !head.is_empty()).then(|| (anchor.clone(), head.clone()))
    }

    /// The local selection, resolved against the document's current state.
    pub fn selection(&self) -> Selection {
        let stored = &self.selection;
        let resolve = |cursor: &[u8], fallback: usize| {
            if cursor.is_empty() {
                fallback
            } else {
                self.doc.resolve_cursor(cursor).unwrap_or(fallback)
            }
        };
        Selection {
            anchor: resolve(&stored.anchor, stored.fallback.anchor),
            head: resolve(&stored.head, stored.fallback.head),
        }
    }

    /// Replaces the local selection. Offsets must be on character boundaries.
    pub fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let changed = selection != self.selection();
        if self
            .pending_marks
            .is_some_and(|(at, _)| selection != Selection::caret(at))
        {
            self.pending_marks = None;
        }
        self.selection = StoredSelection {
            anchor: self.doc.cursor_at(selection.anchor, true),
            head: self.doc.cursor_at(selection.head, true),
            fallback: selection,
        };
        self.caret_visible = true;
        self.blink_hold = true;
        if changed {
            cx.emit(EditorEvent::SelectionChanged);
            if !selection.is_caret() {
                cx.emit(EditorEvent::Activity(veil_net::Activity::Selecting));
            }
        }
        cx.notify();
    }

    fn blink(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.blink_hold) {
            return;
        }
        self.caret_visible = !self.caret_visible;
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full();
        let root = Self::editing_listeners(root, cx);
        let root = Self::clipboard_listeners(root, cx);
        Self::motion_listeners(root, cx).child(EditorElement::new(cx.entity()))
    }
}
