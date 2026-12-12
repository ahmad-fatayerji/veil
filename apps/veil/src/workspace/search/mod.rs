//! Ctrl+K search: find in the open documents, switch tabs and run actions
//! (docs/superpowers/specs/2026-12-12-ctrl-k-search-design.md).
//!
//! [`Search`] owns the query field and the results. The workspace gives it a
//! [`Snapshot`] of the tabs and handles the [`SearchEvent`]s it emits.

pub(crate) mod actions;
pub(crate) mod hooks;
pub(crate) mod matcher;
mod render;
pub(crate) mod results;
pub(crate) mod text;

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable, Keystroke, ScrollHandle,
    SharedString, Subscription, WeakEntity, Window,
};
use gpui_component::input::{InputEvent, InputState};
use veil_doc::VeilDoc;
use veil_editor::{Editor, EditorEvent, ScrollAnchor, Selection};

pub use actions::SearchAction;
pub use results::Row;

use super::{TabId, Workspace};
use results::{Input, Results};
use text::{TextCache, LARGE_TAB_BYTES};

/// One tab, as search sees it.
pub(crate) struct SearchTab {
    pub id: TabId,
    pub label: String,
    pub title: String,
    /// The document on screen (the source view in Markdown mode); `None`
    /// for tabs without a document (Home, Join).
    pub doc: Option<Arc<VeilDoc>>,
    pub editor: Entity<Editor>,
}

/// What search needs from the workspace, taken fresh for each query.
pub(crate) struct Snapshot {
    pub selected: TabId,
    pub tabs: Vec<SearchTab>,
    pub actions: Vec<SearchAction>,
}

pub enum SearchEvent {
    /// Esc: close, and with `restore` put the selection and scroll back.
    Close {
        restore: bool,
    },
    /// Open a result row (not an action).
    Land(Row),
    Run(SearchAction),
}

/// Where the user was when search opened.
struct Origin {
    tab: TabId,
    /// The current document's selection, for ranking matches after the caret.
    selection: Option<Selection>,
    /// The current document's scroll position, to restore on Esc.
    scroll: Option<ScrollAnchor>,
}

pub struct Search {
    workspace: WeakEntity<Workspace>,
    input: Entity<InputState>,
    /// Shared with the workspace, so reopening search reuses it.
    cache: Rc<RefCell<TextCache>>,
    results: Results,
    /// The query `results` were built for.
    built_for: String,
    /// The document the current tab shows (its source view in Markdown mode).
    view_doc: Option<Arc<VeilDoc>>,
    /// The current match's start, anchored in `view_doc` so it follows edits.
    anchor: Option<Vec<u8>>,
    /// The selected row.
    selected: Option<usize>,
    /// The current-document match the editor shows: an index into
    /// `results.enter_order`.
    current: Option<usize>,
    origin: Origin,
    /// The editor showing highlights.
    editor: Option<Entity<Editor>>,
    labels: HashMap<u64, String>,
    scroll: ScrollHandle,
    /// The selected row moved down last (for the highlight's morph).
    downward: bool,
    /// Closed, and fading out; it no longer takes input.
    pub(crate) closing: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SearchEvent> for Search {}

impl Search {
    pub(crate) fn new(
        workspace: WeakEntity<Workspace>,
        snapshot: Snapshot,
        cache: Rc<RefCell<TextCache>>,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input =
                InputState::new(window, cx).placeholder("Search documents, tabs and actions");
            if !query.is_empty() {
                // `set_value` emits no Change; the first refresh below reads it.
                input.set_value(query.to_owned(), window, cx);
            }
            input
        });
        let current = snapshot
            .tabs
            .iter()
            .find(|t| t.id == snapshot.selected)
            .filter(|t| t.doc.is_some());
        let selection = current.map(|t| t.editor.read(cx).selection());
        let scroll = current.map(|t| t.editor.read(cx).scroll_anchor());
        let changes = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && !this.closing {
                this.refresh_from_workspace(cx);
            }
        });
        // A mode switch or a synced Markdown source makes every offset stale.
        let view_changes = current.map(|t| {
            cx.subscribe(&t.editor, |this: &mut Self, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::ViewChanged) && !this.closing {
                    this.refresh_keeping_current_from_workspace(cx);
                }
            })
        });
        // Up, Down and Enter would otherwise be consumed by the field's own
        // key bindings, which run before any key listener.
        let this = cx.entity().downgrade();
        let focus = input.focus_handle(cx);
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if !focus.is_focused(window) {
                return;
            }
            let handled = this
                .update(cx, |search, cx| search.on_key(&event.keystroke, window, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        let mut search = Self {
            workspace,
            input,
            cache,
            results: Results::default(),
            built_for: String::new(),
            view_doc: None,
            anchor: None,
            selected: None,
            current: None,
            origin: Origin {
                tab: snapshot.selected,
                selection,
                scroll,
            },
            editor: None,
            labels: HashMap::new(),
            scroll: ScrollHandle::new(),
            downward: true,
            closing: false,
            _subscriptions: [changes, keys].into_iter().chain(view_changes).collect(),
        };
        search.refresh(snapshot, true, cx);
        search
    }

    pub fn query(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    pub fn counter(&self) -> String {
        self.results.counter(self.current)
    }

    pub fn rows(&self) -> &[Row] {
        &self.results.rows
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.selected.and_then(|i| self.results.rows.get(i))
    }

    /// The tab search opened in.
    pub(crate) fn origin_tab(&self) -> TabId {
        self.origin.tab
    }

    /// The scroll position to restore on Esc. Search never moves the
    /// editor's selection, so there is none to restore.
    pub(crate) fn origin_scroll(&self) -> Option<&ScrollAnchor> {
        self.origin.scroll.as_ref()
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.input.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Ctrl+K while open: select the query to type over it.
    pub(crate) fn select_query(&self, window: &mut Window, cx: &mut App) {
        self.focus(window, cx);
        self.input
            .update(cx, |input, cx| input.select_all(window, cx));
    }

    /// Removes the highlights from the editor that shows them.
    pub(crate) fn clear_highlights(&mut self, cx: &mut App) {
        if let Some(editor) = self.editor.take() {
            editor.update(cx, |e, cx| e.set_search_highlights(Vec::new(), None, cx));
        }
    }

    /// Runs the query again against the workspace's current state, keeping
    /// the current match where it was when it still exists.
    pub(crate) fn refresh_from_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let snapshot = workspace.read(cx).search_snapshot(cx);
        self.refresh(snapshot, true, cx);
    }

    fn refresh_keeping_current_from_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let snapshot = workspace.read(cx).search_snapshot(cx);
        self.refresh_keeping_current(snapshot, cx);
    }

    /// Re-runs the search after a document changed. The current match stays
    /// the same match, followed through the edit by its anchor; a row the
    /// user picked that is not the current match stays picked; nothing
    /// scrolls.
    pub(crate) fn refresh_keeping_current(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let same_doc = |a: &Option<Arc<VeilDoc>>, b: Option<&Arc<VeilDoc>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        let doc = snapshot
            .tabs
            .iter()
            .find(|t| t.id == snapshot.selected)
            .and_then(|t| t.doc.as_ref());
        // After a mode switch the old anchor points into another document.
        let kept = same_doc(&self.view_doc, doc)
            .then_some(self.anchor.as_ref())
            .flatten()
            .zip(doc)
            .and_then(|(anchor, doc)| doc.resolve_cursor(anchor));
        let picked = self
            .selected
            .filter(|&row| {
                let index = self.results.enter_index(row);
                index.is_none() || index != self.current
            })
            .and_then(|row| self.results.rows.get(row).cloned());
        self.refresh_with(snapshot, false, false, cx);
        if let Some(at) = kept {
            let highlights = &self.results.highlights;
            let i = highlights.partition_point(|r| r.end <= at);
            let range = highlights.get(i).or_else(|| highlights.last()).cloned();
            if let Some(index) =
                range.and_then(|r| self.results.enter_order.iter().position(|o| *o == r))
            {
                self.current = Some(index);
                self.selected = self
                    .results
                    .row_of(&self.results.enter_order[index])
                    .or(self.selected);
                self.show_current(false, cx);
            }
        }
        if let Some(row) = picked.and_then(|row| self.results.rows.iter().position(|r| *r == row)) {
            self.selected = Some(row);
        }
        cx.notify();
    }

    fn refresh(&mut self, snapshot: Snapshot, reveal: bool, cx: &mut Context<Self>) {
        self.refresh_with(snapshot, reveal, true, cx);
    }

    fn refresh_with(
        &mut self,
        snapshot: Snapshot,
        reveal: bool,
        scroll_list: bool,
        cx: &mut Context<Self>,
    ) {
        let query = self.query(cx).to_string();
        let keys: Vec<u64> = snapshot.tabs.iter().map(|t| t.id.0).collect();
        let cache = self.cache.clone();
        let mut cache = cache.borrow_mut();
        cache.retain(&keys);
        for tab in &snapshot.tabs {
            let Some(doc) = &tab.doc else {
                continue;
            };
            // A very large tab is only read while it is the current one.
            if tab.id != snapshot.selected && doc.len() > LARGE_TAB_BYTES {
                continue;
            }
            cache.get(tab.id.0, doc, &tab.title);
        }
        self.labels = snapshot
            .tabs
            .iter()
            .map(|t| (t.id.0, t.label.clone()))
            .collect();
        let current_tab = snapshot.tabs.iter().find(|t| t.id == snapshot.selected);
        let current = current_tab
            .filter(|t| t.doc.is_some())
            .and_then(|t| Some((t.id.0, cache.text(t.id.0)?)));
        let caret = match (self.origin.tab == snapshot.selected, self.origin.selection) {
            (true, Some(selection)) => selection.anchor.min(selection.head),
            _ => 0,
        };
        let input = Input {
            query: &query,
            current,
            others: snapshot
                .tabs
                .iter()
                .filter(|t| t.id != snapshot.selected)
                .filter_map(|t| Some((t.id.0, t.label.as_str(), cache.text(t.id.0)?)))
                .collect(),
            tabs: snapshot
                .tabs
                .iter()
                .filter(|t| t.id != snapshot.selected)
                .map(|t| (t.id.0, t.label.as_str()))
                .collect(),
            actions: snapshot.actions.clone(),
            caret,
        };
        self.results = results::build(&input);
        drop(input);
        drop(cache);
        self.built_for = query;
        self.view_doc = current_tab.and_then(|t| t.doc.clone());
        self.selected = self.results.selected;
        self.current = self.selected.and_then(|row| self.results.enter_index(row));

        let editor = current_tab
            .filter(|t| t.doc.is_some())
            .map(|t| t.editor.clone());
        if self.editor.as_ref().map(|e| e.entity_id()) != editor.as_ref().map(|e| e.entity_id()) {
            self.clear_highlights(cx);
            self.editor = editor;
        }
        self.show_current(reveal, cx);
        if let (true, Some(row)) = (scroll_list, self.selected) {
            self.scroll_to_row(row);
        }
        cx.notify();
    }

    /// The match `current` points at, in document order.
    fn current_range(&self) -> Option<&Range<usize>> {
        self.current.and_then(|i| self.results.enter_order.get(i))
    }

    /// Pushes the highlights to the editor, and with `reveal` scrolls the
    /// current match into view.
    fn show_current(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let highlights = self.results.highlights.clone();
        let range = self.current_range().cloned();
        let index = range
            .as_ref()
            .and_then(|r| highlights.binary_search_by_key(&r.start, |h| h.start).ok());
        self.anchor = range
            .as_ref()
            .zip(self.view_doc.as_ref())
            .map(|(r, doc)| doc.cursor_at(r.start, true));
        editor.update(cx, |e, cx| {
            e.set_search_highlights(highlights, index, cx);
            if let (true, Some(range)) = (reveal, range) {
                e.reveal(range, cx);
            }
        });
    }

    /// Moves the selected row by `delta`; single steps wrap, pages stop at
    /// the ends.
    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.results.rows.len() as isize;
        if count == 0 {
            return;
        }
        let next = match self.selected {
            None if delta > 0 => 0,
            None => count - 1,
            Some(i) if delta.abs() == 1 => (i as isize + delta).rem_euclid(count),
            Some(i) => (i as isize + delta).clamp(0, count - 1),
        } as usize;
        self.set_selected(Some(next));
        if let Some(index) = self.results.enter_index(next) {
            self.current = Some(index);
            self.show_current(true, cx);
        }
        cx.notify();
    }

    fn set_selected(&mut self, row: Option<usize>) {
        if let (Some(old), Some(new)) = (self.selected, row) {
            if old != new {
                self.downward = new > old;
            }
        }
        self.selected = row;
        if let Some(row) = row {
            self.scroll_to_row(row);
        }
    }

    /// Keeps row `row` in view: list children are the rows plus one label
    /// per group before them.
    fn scroll_to_row(&self, row: usize) {
        let labels = self
            .results
            .groups
            .iter()
            .filter(|(_, rows)| rows.start <= row)
            .count();
        // The selection bar is the list's first child.
        self.scroll.scroll_to_item(1 + labels + row);
    }

    /// Opens a row: runs an action or lands on a result.
    pub(crate) fn activate(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(row) = self.results.rows.get(row).cloned() else {
            return;
        };
        match row {
            Row::Action(action) => cx.emit(SearchEvent::Run(action)),
            row => cx.emit(SearchEvent::Land(row)),
        }
    }

    /// Enter opens the selected row: a match lands on it in its document,
    /// an action runs. Typing alone never selects an action, a tab or
    /// another tab's match, so with no selection Enter does nothing.
    fn enter(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.selected {
            self.activate(row, cx);
        }
    }

    /// Keys typed in the field. Returns whether search handled the key.
    fn on_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = keystroke.modifiers;
        if m.alt || m.platform || m.function || self.closing {
            return false;
        }
        // The field's value can change without a Change event (set_value);
        // never act on results built for another query.
        if *self.query(cx) != *self.built_for {
            self.refresh_from_workspace(cx);
        }
        match (keystroke.key.as_str(), m.control, m.shift) {
            // Ctrl+K again selects the query, unless a keybind claims it.
            ("k", true, false) => {
                let claimed = cx
                    .try_global::<crate::keybinds::Keybinds>()
                    .is_some_and(|binds| binds.action_for(keystroke).is_some());
                if claimed {
                    return false;
                }
                self.select_query(window, cx);
            }
            ("up", false, false) => self.move_selection(-1, cx),
            ("down", false, false) => self.move_selection(1, cx),
            ("pageup", false, false) => self.move_selection(-8, cx),
            ("pagedown", false, false) => self.move_selection(8, cx),
            ("enter", _, false) => self.enter(cx),
            ("escape", false, false) => cx.emit(SearchEvent::Close { restore: true }),
            _ => return false,
        }
        true
    }
}
