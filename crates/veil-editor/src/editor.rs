use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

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
    presence::Labels,
    selection::Selection,
    source::Source,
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
    pub markdown: Option<veil_net::MarkdownCursor>,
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
    /// The text on screen changed without a local edit: a mode switch
    /// swapped the view document, or a collaborator's change reached the
    /// Markdown source. Offsets into [`Editor::view_doc`] taken before are
    /// stale.
    ViewChanged,
}

/// A scroll position kept as a place in the document, so it survives line
/// heights being measured again and edits above it.
#[derive(Clone)]
pub struct ScrollAnchor {
    doc: Arc<VeilDoc>,
    cursor: Vec<u8>,
    line: usize,
    offset: f32,
}

pub struct Editor {
    /// The document being edited: the real one, or in Markdown mode the
    /// source view.
    pub(crate) doc: Arc<VeilDoc>,
    /// The real document.
    pub(crate) rich: Arc<VeilDoc>,
    pub(crate) source: Option<Source>,
    pub(crate) style: EditorStyle,
    pub(crate) mode: EditorMode,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) remote_cursors: Vec<RemoteCursor>,
    pub(crate) labels: Labels,
    pub(crate) layout_state: LayoutState,
    /// The last painted layout and the element bounds it was painted in.
    pub(crate) last_layout: Arc<DocumentLayout>,
    pub(crate) last_bounds: Option<Bounds<Pixels>>,
    /// The scroll position, shared with a scrollbar.
    pub(crate) scroll: crate::EditorScroll,
    pub(crate) wheel: Option<crate::WheelGlide>,
    /// Local selection as veil-doc cursors, so remote edits never move it.
    selection: StoredSelection,
    /// Column kept across vertical motion.
    pub(crate) goal_x: Option<Pixels>,
    /// Scroll the caret into view at the next paint.
    pub(crate) autoscroll: bool,
    /// Search matches in the shown document, in order, and the current one.
    pub(crate) search: Vec<Range<usize>>,
    pub(crate) search_current: Option<usize>,
    /// Centre this offset's line at the next paint, unless it is visible.
    pub(crate) pending_reveal: Option<usize>,
    /// The caret's glide, from its first paint while focused.
    pub(crate) caret_glide: Option<crate::caret::Glide>,
    /// Collaborators' carets' glides, by peer.
    pub(crate) remote_glides: std::collections::HashMap<u64, crate::caret::Glide>,
    /// The last key or caret move: the smooth caret stays lit after it.
    pub(crate) last_activity: Instant,
    /// Repaints when the hold after `last_activity` ends, to start the pulse.
    _pulse_wake: Option<Task<()>>,
    /// The current match's highlight moving to a new match.
    pub(crate) search_glide: Option<Glide>,
    /// The current match's first rect at the last paint (document space).
    pub(crate) last_current_rect: Option<Bounds<Pixels>>,
    pub(crate) drag: Drag,
    /// Marks for the next typed text, toggled on a caret; valid only while
    /// the caret stays at that offset.
    pub(crate) pending_marks: Option<(usize, Marks)>,
    /// IME composition text, which lives in the document.
    pub(crate) marked: Option<Marked>,
    pub(crate) caret_visible: bool,
    /// A selection change in the current blink period keeps the caret lit.
    blink_hold: bool,
    /// Blinking (and its repaints) only runs while focused.
    focused: bool,
    _doc_changes: UpdateSubscription,
    _doc_task: Task<()>,
    _blink: Task<()>,
    _focus: [Subscription; 2],
}

/// The current search match changed: its highlight glides from where the
/// old one was painted, or fades in when that place is off screen.
#[derive(Clone, Copy)]
pub(crate) struct Glide {
    pub from: Option<Bounds<Pixels>>,
    pub started: Instant,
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

/// Re-renders when `doc` changes. veil-doc calls observers under its edit
/// lock, possibly off the UI thread: forward a wake-up and notify on the
/// foreground executor.
fn watch(doc: &VeilDoc, cx: &mut Context<Editor>) -> (UpdateSubscription, Task<()>) {
    let (changed, mut changes) = mpsc::unbounded::<()>();
    let subscription = doc.observe_changes(move |_| {
        let _ = changed.unbounded_send(());
    });
    let task = cx.spawn(async move |this, cx| {
        while changes.next().await.is_some() {
            // Coalesce a burst of changes into one notify.
            while changes.try_recv().is_ok() {}
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    });
    (subscription, task)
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
        let (doc_changes, doc_task) = watch(&doc, cx);
        let blink = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if this.update(cx, |editor, cx| editor.blink(cx)).is_err() {
                break;
            }
        });
        let focus_handle = cx.focus_handle();
        let focus = [
            cx.on_focus(&focus_handle, window, |editor, _, cx| {
                editor.focused = true;
                editor.caret_visible = true;
                editor.last_activity = Instant::now();
                cx.emit(EditorEvent::Focused);
                cx.notify();
            }),
            cx.on_blur(&focus_handle, window, |editor, _, cx| {
                editor.focused = false;
                cx.emit(EditorEvent::Blurred);
                cx.notify();
            }),
        ];
        Self {
            layout_state: LayoutState::new(&doc, &style),
            last_layout: Arc::default(),
            last_bounds: None,
            scroll: crate::EditorScroll::default(),
            wheel: None,
            rich: doc.clone(),
            source: None,
            doc,
            style,
            mode: EditorMode::Rich,
            focus_handle,
            remote_cursors: Vec::new(),
            labels: Labels::default(),
            selection: StoredSelection {
                anchor: Vec::new(),
                head: Vec::new(),
                fallback: Selection::default(),
            },
            goal_x: None,
            autoscroll: false,
            search: Vec::new(),
            search_current: None,
            pending_reveal: None,
            search_glide: None,
            last_current_rect: None,
            caret_glide: None,
            remote_glides: Default::default(),
            last_activity: Instant::now(),
            _pulse_wake: None,
            drag: Drag::None,
            pending_marks: None,
            marked: None,
            caret_visible: true,
            blink_hold: false,
            focused: false,
            _doc_changes: doc_changes,
            _doc_task: doc_task,
            _blink: blink,
            _focus: focus,
        }
    }

    /// Blocks shaped since the editor was created (for performance tests).
    #[doc(hidden)]
    pub fn shaped_block_count(&self) -> usize {
        self.layout_state.shaped_blocks
    }

    /// The real document (also in Markdown mode, where the `doc` field is
    /// the source view).
    #[allow(clippy::misnamed_getters)]
    pub fn doc(&self) -> &Arc<VeilDoc> {
        &self.rich
    }

    /// The document on screen: the source view in Markdown mode, else the
    /// real document. Search offsets are offsets into this one.
    pub fn view_doc(&self) -> &Arc<VeilDoc> {
        &self.doc
    }

    /// Highlights search matches (byte ranges into [`Self::view_doc`], in
    /// order); `current` indexes the one drawn stronger. The ranges are for
    /// the document as it is now: the caller sets them again after edits.
    /// An empty list clears them.
    pub fn set_search_highlights(
        &mut self,
        ranges: Vec<Range<usize>>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if ranges == self.search && current == self.search_current {
            return;
        }
        let old = self.search_current.map(|i| self.search[i].clone());
        self.search_current = current.filter(|&i| i < ranges.len());
        let new = self.search_current.map(|i| ranges[i].clone());
        self.search = ranges;
        if new.is_none() {
            self.search_glide = None;
            self.last_current_rect = None;
        } else if new != old {
            self.search_glide = Some(Glide {
                from: old.and(self.last_current_rect),
                started: Instant::now(),
            });
        }
        cx.notify();
    }

    pub fn search_highlights(&self) -> (&[Range<usize>], Option<usize>) {
        (&self.search, self.search_current)
    }

    /// Scrolls `range` into view at the next paint, its line centred, unless
    /// it is already fully visible. The caret does not move.
    pub fn reveal(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.pending_reveal = Some(range.start.min(self.doc.len()));
        cx.notify();
    }

    /// The scroll position as a place in the document.
    pub fn scroll_anchor(&self) -> ScrollAnchor {
        let (line, offset) = self.layout_state.anchor();
        let cursor = self
            .doc
            .blocks(line..line + 1)
            .first()
            .map(|block| self.doc.cursor_at(block.start, true))
            .unwrap_or_default();
        ScrollAnchor {
            doc: self.doc.clone(),
            cursor,
            line,
            offset,
        }
    }

    /// Scrolls back to `anchor`. Does nothing when the view document was
    /// swapped since it was taken (a mode switch).
    pub fn restore_scroll(&mut self, anchor: &ScrollAnchor, cx: &mut Context<Self>) {
        if !Arc::ptr_eq(&anchor.doc, &self.doc) {
            return;
        }
        let line = self
            .doc
            .resolve_cursor(&anchor.cursor)
            .map_or(anchor.line, |at| self.doc.line_of(at));
        self.pending_reveal = None;
        self.layout_state.set_anchor(line, anchor.offset);
        cx.notify();
    }

    /// Ease wheel notches in the main document view.
    pub fn with_smooth_scroll(mut self) -> Self {
        self.wheel = Some(crate::WheelGlide::default());
        self
    }

    /// A handle on the scroll position, for a scrollbar.
    pub fn scroll(&self) -> crate::EditorScroll {
        self.scroll.clone()
    }

    /// The scroll position, for restoring it later.
    pub fn scroll_top(&self) -> Pixels {
        self.layout_state.scroll_top()
    }

    pub fn set_scroll_top(&mut self, top: Pixels, cx: &mut Context<Self>) {
        let viewport = self
            .last_bounds
            .map_or(Pixels::ZERO, |bounds| bounds.size.height);
        self.pending_reveal = None;
        self.layout_state.scroll_to(top, viewport);
        cx.notify();
    }

    /// The style layout uses: the source style in Markdown mode.
    pub(crate) fn view_style(&self) -> EditorStyle {
        let mut style = self.style.clone();
        // Opacity is applied at paint time so dragging keeps shaped lines cached.
        style.text_opacity = 1.;
        if self.source.is_some() {
            style.font_family = style.mono_family.clone();
            style.source = true;
        }
        style
    }

    /// Edits `doc` from now on, with a fresh layout and selection.
    pub(crate) fn switch_doc(&mut self, doc: Arc<VeilDoc>, cx: &mut Context<Self>) {
        let (changes, task) = watch(&doc, cx);
        self._doc_changes = changes;
        self._doc_task = task;
        self.layout_state = LayoutState::new(&doc, &self.view_style());
        self.last_layout = Arc::default();
        self.doc = doc;
        self.marked = None;
        self.pending_marks = None;
        self.goal_x = None;
        // Offsets of the old document mean nothing in the new one.
        self.caret_glide = None;
        self.remote_glides.clear();
        self.search.clear();
        self.search_current = None;
        self.pending_reveal = None;
        self.selection = StoredSelection {
            anchor: Vec::new(),
            head: Vec::new(),
            fallback: Selection::default(),
        };
        self.select(Selection::default(), cx);
        cx.emit(EditorEvent::ViewChanged);
    }

    pub fn mode(&self) -> EditorMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            match mode {
                EditorMode::Markdown => self.enter_source(cx),
                EditorMode::Rich => self.leave_source(cx),
            }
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

    /// The local selection as encoded sticky indexes, for presence.
    /// `None` in Markdown mode, whose offsets are not the document's.
    pub fn local_cursor(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        if self.source.is_some() {
            return None;
        }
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
        self.last_activity = Instant::now();
        self._pulse_wake = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::caret::HOLD).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        if changed {
            cx.emit(EditorEvent::SelectionChanged);
            if !selection.is_caret() {
                cx.emit(EditorEvent::Activity(veil_net::Activity::Selecting));
            }
        }
        cx.notify();
    }

    /// Like [`Self::select`], but the caret jumps instead of gliding: for a
    /// view whose caret follows another view of the same document, so it
    /// does not animate (and redraw its window) for keys typed elsewhere.
    pub fn select_snapped(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.select(selection, cx);
        self.caret_glide = None;
    }

    fn blink(&mut self, cx: &mut Context<Self>) {
        if !self.focused || std::mem::take(&mut self.blink_hold) {
            return;
        }
        self.caret_visible = !self.caret_visible;
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .opacity(self.style.text_opacity)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full();
        let root = Self::editing_listeners(root, cx);
        let root = Self::clipboard_listeners(root, cx);
        Self::motion_listeners(root, cx).child(EditorElement::new(cx.entity()))
    }
}
