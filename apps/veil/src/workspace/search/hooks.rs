//! The workspace's side of search: opening and closing it, the actions it
//! runs and landing on a result.

use gpui::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, Focusable, IntoElement,
    ParentElement, Styled, Subscription, Window,
};
use veil_editor::Selection;

use super::{Row, Search, SearchAction, SearchEvent, SearchTab, Snapshot};
use crate::{
    settings::Section,
    workspace::{TabId, TabKind, Workspace, WorkspaceEvent},
};

/// How long a closed box stays on screen fading out.
const CLOSE_FADE: std::time::Duration = std::time::Duration::from_millis(140);

/// A closed box fading out, and the timer that removes it.
pub(crate) struct Closing {
    view: Entity<Search>,
    _remove: gpui::Task<()>,
}

/// The open search box and the workspace's subscription to it.
pub(crate) struct OpenSearch {
    pub view: Entity<Search>,
    _events: Subscription,
}

impl Workspace {
    pub fn search(&self) -> Option<&Entity<Search>> {
        self.search.as_ref().map(|open| &open.view)
    }

    pub(crate) fn search_snapshot(&self, cx: &App) -> Snapshot {
        Snapshot {
            selected: self.selected,
            tabs: self
                .tabs
                .iter()
                .map(|tab| SearchTab {
                    id: tab.id,
                    label: tab.label(),
                    title: tab.doc.title(),
                    doc: (tab.kind == TabKind::Document)
                        .then(|| tab.editor.read(cx).view_doc().clone()),
                    editor: tab.editor.clone(),
                })
                .collect(),
            actions: self.search_actions(cx),
        }
    }

    /// The actions that apply to the selected tab now, in display order.
    pub(crate) fn search_actions(&self, cx: &App) -> Vec<SearchAction> {
        let tab = self.selected();
        let document = tab.is_some_and(|t| t.kind == TabKind::Document);
        let session = tab.and_then(|t| t.session.as_ref());
        SearchAction::ALL
            .into_iter()
            .filter(|action| match action {
                SearchAction::SaveDocument
                | SearchAction::SaveDocumentAs
                | SearchAction::CloseDocument => document,
                SearchAction::Share => document && session.is_none_or(|s| s.hosted),
                SearchAction::CopyInvite => session.is_some_and(|s| s.hosted && s.link.is_some()),
                SearchAction::People => session.is_some(),
                SearchAction::ToggleOverlay => crate::overlay::Overlay::global(cx).is_some(),
                SearchAction::NewDocument
                | SearchAction::OpenDocument
                | SearchAction::JoinDocument
                | SearchAction::Settings => true,
            })
            .collect()
    }

    /// Ctrl+K: opens search, or selects its query when it is open.
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search_with(String::new(), window, cx);
    }

    /// Opens search with `query` already typed and searched.
    fn open_search_with(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.search {
            open.view.update(cx, |s, cx| s.select_query(window, cx));
            return;
        }
        let snapshot = self.search_snapshot(cx);
        let workspace = cx.entity().downgrade();
        let cache = self.search_cache.clone();
        let view = cx.new(|cx| Search::new(workspace, snapshot, cache, &query, window, cx));
        let events = cx.subscribe_in(&view, window, |w, _, event: &SearchEvent, window, cx| {
            w.on_search_event(event, window, cx)
        });
        view.update(cx, |s, cx| s.focus(window, cx));
        self.search = Some(OpenSearch {
            view,
            _events: events,
        });
        cx.notify();
    }

    /// A document changed: search again, keeping the current match.
    pub(crate) fn search_doc_changed(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.search().cloned() else {
            return;
        };
        let snapshot = self.search_snapshot(cx);
        view.update(cx, |s, cx| s.refresh_keeping_current(snapshot, cx));
    }

    /// Closes search and clears its highlights, without moving focus.
    pub(crate) fn dismiss_search(&mut self, cx: &mut Context<Self>) -> Option<Entity<Search>> {
        let open = self.search.take()?;
        open.view.update(cx, |s, cx| {
            s.clear_highlights(cx);
            s.closing = true;
        });
        // Everything that matters has already happened; the box only fades.
        self.search_closing = (!cx.reduce_motion()).then(|| {
            let id = open.view.entity_id();
            Closing {
                view: open.view.clone(),
                _remove: cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CLOSE_FADE).await;
                    let _ = this.update(cx, |w, cx| {
                        if w.search_closing
                            .as_ref()
                            .is_some_and(|c| c.view.entity_id() == id)
                        {
                            w.search_closing = None;
                            cx.notify();
                        }
                    });
                }),
            }
        });
        cx.notify();
        Some(open.view)
    }

    /// Closes search. With `restore` (Esc), the document gets back the
    /// selection and scroll it had when search opened, and the focus.
    pub fn close_search(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.dismiss_search(cx) else {
            return;
        };
        if !restore {
            return;
        }
        let (origin, saved) = {
            let search = view.read(cx);
            (search.origin_tab(), search.origin_scroll().cloned())
        };
        if let (Some(tab), Some(scroll)) = (self.tab(origin), saved) {
            tab.editor.update(cx, |e, cx| e.restore_scroll(&scroll, cx));
        }
        self.focus_selected(window, cx);
    }

    fn on_search_event(
        &mut self,
        event: &SearchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SearchEvent::Close { restore } => self.close_search(*restore, window, cx),
            SearchEvent::Run(action) => {
                self.close_search(false, window, cx);
                self.focus_selected(window, cx);
                self.run_search_action(*action, window, cx);
            }
            SearchEvent::Land(row) => {
                let query = self
                    .search()
                    .map(|s| s.read(cx).query(cx).to_string())
                    .unwrap_or_default();
                self.close_search(false, window, cx);
                self.land(row.clone(), &query, window, cx);
            }
        }
    }

    /// Runs an action from the search list through its usual path.
    pub fn run_search_action(
        &mut self,
        action: SearchAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.selected;
        match action {
            SearchAction::NewDocument => {
                self.new_document(window, cx);
            }
            SearchAction::OpenDocument => self.open(window, cx),
            SearchAction::JoinDocument => {
                self.join_tab(window, cx);
            }
            SearchAction::SaveDocument => self.save(id, false, window, cx),
            SearchAction::SaveDocumentAs => self.save(id, true, window, cx),
            SearchAction::Share => self.request_share(id, window, cx),
            SearchAction::CopyInvite => self.copy_invite(id, false, cx),
            SearchAction::People => {
                let open = !self.share.people_open;
                self.toggle_people(open, cx);
            }
            SearchAction::ToggleOverlay => {
                if let Some(overlay) = crate::overlay::Overlay::global(cx) {
                    overlay.update(cx, |o, cx| o.toggle_visible(cx));
                }
            }
            SearchAction::Settings => {
                self.open_settings(Section::General, window, cx);
            }
            SearchAction::CloseDocument => self.request_close(id, window, cx),
        }
    }

    /// Opens a result row: a match, a tab, a title or the rest of a tab's
    /// matches.
    pub(crate) fn land(
        &mut self,
        row: Row,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match row {
            Row::Section { tab, range, .. } | Row::Match { tab, range, .. } => {
                let id = TabId(tab);
                let Some(editor) = self.tab(id).map(|t| t.editor.clone()) else {
                    return;
                };
                self.select(id, cx);
                editor.update(cx, |e, cx| {
                    e.select(
                        Selection {
                            anchor: range.start,
                            head: range.end,
                        },
                        cx,
                    );
                    e.reveal(range.clone(), cx);
                });
                let mode = editor.read(cx).mode();
                cx.emit(WorkspaceEvent::RevealMatch {
                    tab: id,
                    range,
                    mode,
                });
                window.focus(&editor.focus_handle(cx), cx);
            }
            Row::More { tab, .. } => {
                self.select(TabId(tab), cx);
                self.focus_selected(window, cx);
                self.open_search_with(query.to_owned(), window, cx);
            }
            Row::Tab { tab } => {
                self.select(TabId(tab), cx);
                self.focus_selected(window, cx);
            }
            Row::Title { tab } => {
                let Some(input) = self.tab(TabId(tab)).map(|t| t.title_input.clone()) else {
                    return;
                };
                self.select(TabId(tab), cx);
                let title = input.read(cx).value().to_string();
                let folded = super::matcher::fold(&title);
                let hit = super::matcher::find_all(&folded, &super::matcher::fold_query(query))
                    .into_iter()
                    .next();
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    match hit {
                        Some(range) => input.set_selected_range(range, cx),
                        None => input.select_all(window, cx),
                    }
                });
            }
            Row::Action(action) => self.run_search_action(action, window, cx),
        }
    }

    /// The search box over the top of the document area, and a closed one
    /// still fading out.
    pub(crate) fn render_search_layers(&self) -> Vec<AnyElement> {
        let layer = |view: &Entity<Search>| {
            div()
                .absolute()
                .top(px(40.))
                .left_0()
                .right_0()
                .pt(px(32.))
                .px(px(16.))
                .flex()
                .justify_center()
                .child(view.clone())
                .into_any_element()
        };
        let closing = self
            .search_closing
            .as_ref()
            .filter(|c| self.search.as_ref().is_none_or(|o| o.view != c.view))
            .map(|c| layer(&c.view));
        closing
            .into_iter()
            .chain(self.search.as_ref().map(|o| layer(&o.view)))
            .collect()
    }
}
