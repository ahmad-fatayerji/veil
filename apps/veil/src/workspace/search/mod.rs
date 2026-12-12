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

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable, Keystroke, Pixels,
    ScrollHandle, SharedString, Subscription, WeakEntity, Window,
};
use gpui_component::input::{InputEvent, InputState};
use veil_doc::VeilDoc;
use veil_editor::{Editor, Selection};

pub use actions::SearchAction;
pub use results::Row;

use super::{TabId, Workspace};
use results::{Input, Results};
use text::TextCache;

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
    /// The current document's selection and scroll, if it is a document.
    view: Option<(Selection, Pixels)>,
}

pub struct Search {
    workspace: WeakEntity<Workspace>,
    input: Entity<InputState>,
    cache: TextCache,
    results: Results,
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
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SearchEvent> for Search {}

impl Search {
    pub(crate) fn new(
        workspace: WeakEntity<Workspace>,
        snapshot: Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search documents, tabs and actions")
        });
        let current = snapshot.tabs.iter().find(|t| t.id == snapshot.selected);
        let view = current.filter(|t| t.doc.is_some()).map(|t| {
            let editor = t.editor.read(cx);
            (editor.selection(), editor.scroll_top())
        });
        let changes = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_from_workspace(cx);
            }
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
            cache: TextCache::default(),
            results: Results::default(),
            selected: None,
            current: None,
            origin: Origin {
                tab: snapshot.selected,
                view,
            },
            editor: None,
            labels: HashMap::new(),
            scroll: ScrollHandle::new(),
            downward: true,
            _subscriptions: vec![changes, keys],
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

    /// The selection and scroll position to restore on Esc.
    pub(crate) fn origin_view(&self) -> Option<(Selection, Pixels)> {
        self.origin.view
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

    pub(crate) fn set_query(&self, query: &str, window: &mut Window, cx: &mut App) {
        let query = query.to_owned();
        self.input
            .update(cx, |input, cx| input.set_value(query, window, cx));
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

    /// Re-runs the search after a document changed, keeping the current
    /// match by its position.
    pub(crate) fn refresh_keeping_current(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let kept = self
            .current
            .and_then(|i| self.results.enter_order.get(i))
            .map(|r| r.start);
        // A collaborator's edit must not scroll the document.
        self.refresh(snapshot, false, cx);
        if let Some(start) = kept {
            let order = &self.results.enter_order;
            if let Some(i) = order
                .iter()
                .position(|r| r.start >= start)
                .or_else(|| order.len().checked_sub(1))
            {
                self.current = Some(i);
                self.selected = self.results.row_of(&order[i]).or(self.selected);
                self.show_current(false, cx);
            }
        }
    }

    fn refresh(&mut self, snapshot: Snapshot, reveal: bool, cx: &mut Context<Self>) {
        let query = self.query(cx).to_string();
        let keys: Vec<u64> = snapshot.tabs.iter().map(|t| t.id.0).collect();
        self.cache.retain(&keys);
        for tab in &snapshot.tabs {
            if let Some(doc) = &tab.doc {
                self.cache.get(tab.id.0, doc, &tab.title);
            }
        }
        self.labels = snapshot
            .tabs
            .iter()
            .map(|t| (t.id.0, t.label.clone()))
            .collect();
        let current_tab = snapshot.tabs.iter().find(|t| t.id == snapshot.selected);
        let current = current_tab
            .filter(|t| t.doc.is_some())
            .and_then(|t| Some((t.id.0, self.cache.text(t.id.0)?)));
        let caret = match (self.origin.tab == snapshot.selected, self.origin.view) {
            (true, Some((selection, _))) => selection.anchor.min(selection.head),
            _ => 0,
        };
        let input = Input {
            query: &query,
            current,
            others: snapshot
                .tabs
                .iter()
                .filter(|t| t.id != snapshot.selected)
                .filter_map(|t| Some((t.id.0, t.label.as_str(), self.cache.text(t.id.0)?)))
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
        if let Some(row) = self.selected {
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
        editor.update(cx, |e, cx| {
            e.set_search_highlights(highlights, index, cx);
            if let (true, Some(range)) = (reveal, range) {
                e.reveal(range, cx);
            }
        });
    }

    /// Enter and Shift+Enter: the next or previous current-document match.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.results.enter_order.len();
        if count == 0 {
            return;
        }
        let next = match self.current {
            None if forward => 0,
            None => count - 1,
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
        };
        self.current = Some(next);
        let row = self.results.row_of(&self.results.enter_order[next]);
        self.set_selected(row);
        self.show_current(true, cx);
        cx.notify();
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
        self.scroll.scroll_to_item(row + labels);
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

    fn enter(&mut self, shift: bool, cx: &mut Context<Self>) {
        let empty = self.query(cx).trim().is_empty();
        match self.selected {
            Some(row) if empty => self.activate(row, cx),
            // Only the arrows or the mouse put the selection on anything but
            // a current-document match; Enter opens it.
            Some(row) if self.results.enter_index(row).is_none() => self.activate(row, cx),
            _ if !empty => self.step(!shift, cx),
            _ => {}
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
        if m.alt || m.platform || m.function {
            return false;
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
            ("enter", false, shift) => self.enter(shift, cx),
            ("enter", true, false) => {
                if let Some(row) = self.selected {
                    self.activate(row, cx);
                }
            }
            ("escape", false, false) => cx.emit(SearchEvent::Close { restore: true }),
            _ => return false,
        }
        true
    }
}
