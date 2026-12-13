//! The workspace: tabs, selection, app keybinds, and the window's root view
//! (`DocumentWorkspace` in apps/desktop/src/workspace.tsx).

mod document_menu;
mod search;
mod sharing;
mod switcher;
mod tab_bar;

pub use search::{Row as SearchRow, Search, SearchAction};
pub use sharing::{display_name, Connection};

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures::{channel::oneshot, StreamExt};
use gpui::{
    div, prelude::FluentBuilder, px, App, AppContext, AsyncWindowContext, Context, Entity,
    EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    WeakEntity, Window,
};
use gpui_component::input::{InputEvent, InputState};
use veil_doc::{UpdateSubscription, VeilDoc};
use veil_editor::{Editor, EditorEvent, EditorStyle};
use veil_net::{Participant, SessionStatus};

pub use crate::document::toolbar::ToolbarState;
use crate::{
    app::AppDirs,
    dialogs::confirm::{self, Prompt},
    files::{self, FileError, FileStamp, RecoveryTab, RecoveryWorkspace},
    keybinds::{KeybindAction, Keybinds},
    screens,
    settings::{Section, SettingsView},
    shell::{status_bar, toast, window_controls::WindowControls},
    theme::{self, Theme},
    ui::ButtonExt as _,
};

/// Recovery writes 700 ms after the last change, and at least every 5 s.
const RECOVERY_DELAY: Duration = Duration::from_millis(700);
const RECOVERY_DEADLINE: Duration = Duration::from_secs(5);

/// `TITLE_MAX_LENGTH` in packages/editor/src/title.tsx.
pub const TITLE_MAX_LENGTH: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    /// The start screen.
    Home,
    Document,
    /// The start screen with the join form open.
    Join,
}

pub struct Tab {
    last_active: std::time::Instant,
    pub id: TabId,
    pub kind: TabKind,
    pub doc: Arc<VeilDoc>,
    pub editor: Entity<Editor>,
    pub title_input: Entity<InputState>,
    pub file: Option<PathBuf>,
    saved_fingerprint: String,
    displayed_dirty: std::cell::RefCell<Option<(Vec<u8>, bool)>>,
    pub session: Option<crate::sharing::Session>,
    pub status: Option<SessionStatus>,
    pub participants: Vec<Participant>,
    /// The file as Veil last read or wrote it.
    pub file_stamp: Option<FileStamp>,
    /// Recovery found the file changed since its draft was saved.
    pub external_change: bool,
    pub(crate) recovery_id: String,
    pub start: screens::start::StartState,
    _subscriptions: Vec<Subscription>,
    _doc_changes: UpdateSubscription,
    _watch: Task<()>,
}

impl Tab {
    /// Collaborators' selections, for an editor showing this tab's document.
    pub fn remote_cursors(&self) -> Vec<veil_editor::RemoteCursor> {
        let local = self.doc.peer_id();
        self.participants
            .iter()
            .filter(|p| p.peer_id != local)
            .filter_map(|p| {
                if p.activity == veil_net::Activity::Away
                    || (p.cursor.is_none() && p.markdown.is_none())
                {
                    return None;
                }
                let (anchor, head) = p.cursor.clone().unwrap_or_default();
                Some(veil_editor::RemoteCursor {
                    markdown: p.markdown.clone(),
                    peer_id: p.peer_id,
                    name: p.name.clone(),
                    color: crate::theme::hex(&p.color)?,
                    anchor,
                    head,
                })
            })
            .collect()
    }

    /// Unsaved changes: the content differs from what was last saved (an
    /// empty document for a new one).
    pub fn is_dirty(&self) -> bool {
        self.kind == TabKind::Document && self.doc.fingerprint() != self.saved_fingerprint
    }

    // Drawing the tab strip, status bar and overlay should not serialize the
    // whole document on every frame. Close and recovery still check directly.
    pub(crate) fn display_dirty(&self) -> bool {
        if self.kind != TabKind::Document {
            return false;
        }
        let version = self.doc.version();
        if let Some((previous, dirty)) = self.displayed_dirty.borrow().as_ref() {
            if previous == &version {
                return *dirty;
            }
        }
        let dirty = self.is_dirty();
        self.displayed_dirty.replace(Some((version, dirty)));
        dirty
    }

    fn set_saved_fingerprint(&mut self, fingerprint: String) {
        self.saved_fingerprint = fingerprint;
        self.displayed_dirty.get_mut().take();
    }

    /// `tabLabel`.
    pub fn label(&self) -> String {
        let title = self.doc.title();
        if !title.is_empty() {
            return title;
        }
        match self.kind {
            TabKind::Document => "Untitled",
            TabKind::Home => "Home",
            TabKind::Join => "Join session",
        }
        .into()
    }
}

/// A prompt's answer (`Choice` in workspace.tsx).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Save,
    Discard,
    Cancel,
    Overwrite,
    SaveAs,
    Close,
    JoinAnyway,
}

pub enum WorkspaceEvent {
    SelectedChanged(TabId),
    TabsChanged,
    /// A tab's participants (and their cursors) changed.
    PresenceChanged(TabId),
    QuitResolved,
    /// The user landed on a search match: the overlay shows it too when it
    /// shows that tab in the same mode.
    RevealMatch {
        tab: TabId,
        range: std::ops::Range<usize>,
        mode: veil_editor::EditorMode,
    },
}

pub struct Workspace {
    /// Home is pinned at index zero, outside the scrolling tab strip.
    tabs: Vec<Tab>,
    recent: Vec<PathBuf>,
    selected: TabId,
    window_title: String,
    caption_delay: Option<(TabId, Task<()>)>,
    tab_scroll: gpui::ScrollHandle,
    next_id: u64,
    focus: FocusHandle,
    prompt: Option<Prompt>,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    notice_timer: Option<Task<()>>,
    recovery: bool,
    recovery_timer: Option<Task<()>>,
    recovery_deadline: Option<Task<()>>,
    /// A close or quit is in progress.
    working: bool,
    settings: Option<Entity<SettingsView>>,
    switcher: Option<switcher::Switcher>,
    search: Option<search::hooks::OpenSearch>,
    search_closing: Option<search::hooks::Closing>,
    /// Each tab's searchable text, kept between searches.
    search_cache: std::rc::Rc<std::cell::RefCell<search::text::TextCache>>,
    pub(crate) share: sharing::ShareUi,
    /// The display name sessions last heard.
    shared_name: String,
    _watch: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(crate) fn editor_style(theme: &Theme) -> EditorStyle {
    let mut style = EditorStyle::document(theme.dark, theme.accent);
    // app.css `.doc-page .editor-column`: 48px sides.
    style.padding.left = px(48.);
    style.padding.right = px(48.);
    style.padding.top = px(0.);
    style
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            tabs: Vec::new(),
            recent: files::recent_files(&cx.global::<AppDirs>().data),
            selected: TabId(0),
            window_title: String::new(),
            caption_delay: None,
            tab_scroll: gpui::ScrollHandle::new(),
            next_id: 1,
            focus: cx.focus_handle(),
            prompt: None,
            error: None,
            notice: None,
            notice_timer: None,
            recovery: false,
            recovery_timer: None,
            recovery_deadline: None,
            working: false,
            settings: None,
            switcher: None,
            search: None,
            search_closing: None,
            search_cache: Default::default(),
            share: sharing::ShareUi::new(window, cx),
            shared_name: sharing::display_name(cx),
            _watch: Vec::new(),
        };
        let name = workspace.share.name.clone();
        let watch_name = workspace.watch_name_input(
            &name,
            |w, window, cx| w.submit_share_name(window, cx),
            window,
            cx,
        );
        let watch_prefs = cx.observe_global::<crate::app::Prefs>(|w, cx| {
            let name = sharing::display_name(cx);
            if name != w.shared_name {
                w.shared_name = name;
                w.display_name_changed(cx);
            }
        });
        let watch_invite = cx.subscribe_in(
            &workspace.share.invite,
            window,
            |_, input, event, window, cx| {
                if matches!(event, gpui_component::input::InputEvent::Focus) {
                    input.update(cx, |input, cx| input.select_all(window, cx));
                }
            },
        );
        let activation = cx.observe_window_activation(window, |w, window, cx| {
            if let Some(editor) = w.selected().map(|t| t.editor.clone()) {
                let active =
                    window.is_window_active() && editor.focus_handle(cx).is_focused(window);
                w.on_editor_event(w.selected, &editor, &EditorEvent::Focused, active, cx);
            }
            if !window.is_window_active() && w.switcher.take().is_some() {
                cx.notify();
            }
        });
        workspace._watch = vec![watch_name, watch_prefs, watch_invite, activation];
        let home = workspace.make_tab(TabKind::Home, window, cx);
        workspace.selected = home.id;
        workspace.tabs.push(home);
        window.focus(&workspace.focus, cx);
        workspace
    }

    fn make_tab(&mut self, kind: TabKind, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let id = TabId(self.next_id);
        self.next_id += 1;
        let doc = Arc::new(VeilDoc::new());
        let style = editor_style(cx.global::<Theme>());
        let editor = cx.new(|cx| Editor::new(doc.clone(), style, window, cx).with_smooth_scroll());
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let start = screens::start::StartState::new(kind == TabKind::Join, window, cx);
        let watch_join_name = self.watch_name_input(
            &start.name,
            move |w, window, cx| w.submit_join(id, window, cx),
            window,
            cx,
        );
        let submit_invitation = cx.subscribe_in(
            &start.invitation,
            window,
            move |w, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    w.submit_join(id, window, cx);
                }
            },
        );
        let subscriptions = vec![
            cx.subscribe_in(
                &editor,
                window,
                move |w, editor, event: &EditorEvent, window, cx| {
                    if matches!(event, EditorEvent::Focused) {
                        w.dismiss_search(cx);
                    }
                    let active =
                        window.is_window_active() && editor.focus_handle(cx).is_focused(window);
                    w.on_editor_event(id, editor, event, active, cx)
                },
            ),
            watch_join_name,
            submit_invitation,
            // Join session enables once there is a link.
            cx.observe(&start.invitation, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &title_input,
                window,
                move |this, input, event, window, cx| {
                    this.on_title_event(id, input, event, window, cx)
                },
            ),
        ];
        // Every body change, local or a collaborator's, refreshes the tab
        // and schedules recovery.
        let (changed, mut changes) = futures::channel::mpsc::unbounded::<()>();
        let doc_changes = doc.observe_changes(move |_| {
            let _ = changed.unbounded_send(());
        });
        let watch = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                // One search per burst of changes, not one per change.
                while changes.try_recv().is_ok() {}
                if this
                    .update(cx, |w, cx| {
                        w.search_doc_changed(cx);
                        w.changed(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Tab {
            last_active: std::time::Instant::now(),
            id,
            kind,
            saved_fingerprint: doc.fingerprint(),
            displayed_dirty: Default::default(),
            doc,
            editor,
            title_input,
            file: None,
            session: None,
            status: None,
            participants: Vec::new(),
            file_stamp: None,
            external_change: false,
            recovery_id: format!("tab-{}", id.0),
            start,
            _subscriptions: subscriptions,
            _doc_changes: doc_changes,
            _watch: watch,
        }
    }

    fn on_title_event(
        &mut self,
        id: TabId,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab(id) else { return };
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value();
                let next: String = value
                    .replace(['\r', '\n'], " ")
                    .chars()
                    .take(TITLE_MAX_LENGTH)
                    .collect();
                tab.doc.set_title(&next);
                // SetWindowTextW is synchronous. Coalesce only the OS caption,
                // leaving the document, tab label and remote edits immediate.
                self.caption_delay = Some((
                    id,
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                        let _ = this.update(cx, |workspace, cx| {
                            workspace.caption_delay = None;
                            cx.notify();
                        });
                    }),
                ));
                if next != value.as_ref() {
                    input.update(cx, |input, cx| input.set_value(next, window, cx));
                }
                self.changed(cx);
            }
            InputEvent::PressEnter { .. } => {
                let handle = tab.editor.focus_handle(cx);
                window.focus(&handle, cx);
            }
            _ => {}
        }
    }

    /// Shows the document's title in its title field after the document
    /// changed outside the field (a file load, a collaborator's edit).
    pub fn refresh_title(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let title = tab.doc.title();
        if tab.title_input.read(cx).value().as_ref() != title {
            tab.title_input
                .update(cx, |input, cx| input.set_value(title, window, cx));
        }
        cx.notify();
    }

    /// The menu's Rename: focus the title and select it.
    pub fn rename(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            tab.title_input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Add a tab alongside the pinned Home tab.
    fn add(&mut self, kind: TabKind, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        let tab = self.make_tab(kind, window, cx);
        self.insert_tab(tab, window, cx)
    }

    fn insert_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        let id = tab.id;
        self.tabs.push(tab);
        cx.emit(WorkspaceEvent::TabsChanged);
        self.select(id, cx);
        self.focus_selected(window, cx);
        self.changed(cx);
        id
    }

    pub fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        self.add(TabKind::Document, window, cx)
    }

    /// Opens the join form in a new tab.
    pub fn join_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        self.add(TabKind::Join, window, cx)
    }

    pub(crate) fn cancel_join_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .tab(id)
            .is_some_and(|t| t.kind == TabKind::Join && !t.start.busy)
        {
            self.select_index(0, window, cx);
            self.remove(id, window, cx);
        }
    }

    pub fn select(&mut self, id: TabId, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id).filter(|_| self.selected != id) {
            self.dismiss_search(cx);
            if let Some(session) = self
                .tabs
                .iter_mut()
                .find(|t| t.id == self.selected)
                .and_then(|t| t.session.as_mut())
            {
                session.idle = None;
                session.presence_editor = None;
                self.publish_presence(self.selected, Some(veil_net::Activity::Away), cx);
            }
            if index > 0 {
                self.tab_scroll.scroll_to_item(index - 1);
            }
            self.switcher = None;
            self.tabs[index].last_active = std::time::Instant::now();
            self.selected = id;
            cx.emit(WorkspaceEvent::SelectedChanged(id));
        }
        cx.notify();
    }

    fn select_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.get(index).map(|t| t.id) {
            self.select(id, cx);
            self.focus_selected(window, cx);
        }
    }

    /// Focuses the selected document's editor, or the workspace.
    fn focus_selected(&self, window: &mut Window, cx: &mut App) {
        match self.selected() {
            Some(tab) if tab.kind == TabKind::Document => {
                let handle = if tab.doc.title().is_empty() && tab.doc.is_empty() {
                    tab.title_input.focus_handle(cx)
                } else {
                    tab.editor.focus_handle(cx)
                };
                window.focus(&handle, cx);
            }
            _ => window.focus(&self.focus, cx),
        }
    }

    pub fn selected(&self) -> Option<&Tab> {
        self.tab(self.selected)
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Closes a tab. Unsaved changes are confirmed first (Task 4).
    /// Closes a tab, asking about unsaved changes and live sessions first.
    pub fn request_close(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.working || self.tab(id).is_none_or(|t| t.kind == TabKind::Home) {
            return;
        }
        self.working = true;
        cx.spawn_in(window, async move |this, cx| {
            let closed = Self::close_flow(&this, id, cx).await;
            let _ = this.update(cx, |w, cx| {
                w.working = false;
                if let Err(error) = closed {
                    w.fail(error.to_string(), cx);
                }
            });
        })
        .detach();
    }

    async fn close_flow(
        this: &WeakEntity<Self>,
        id: TabId,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<()> {
        if !Self::resolve_changes(this, id, cx).await? {
            return Ok(());
        }
        let session = this.update(cx, |w, _| {
            w.tabs
                .iter_mut()
                .find(|t| t.id == id)
                .and_then(|t| t.session.take())
        })?;
        if let Some(session) = session {
            session.control.close().await;
        }
        this.update_in(cx, |w, window, cx| {
            w.remove(id, window, cx);
            w.persist(cx);
        })?;
        Ok(())
    }

    /// Attaches a live session to a tab.
    pub fn attach_session(
        &mut self,
        id: TabId,
        session: crate::sharing::Session,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.index_of(id) {
            self.tabs[index].session = Some(session);
            cx.notify();
        }
    }

    /// `resolveChanges`: asks to save unsaved changes, then to end a shared
    /// session. False when the tab must stay open.
    async fn resolve_changes(
        this: &WeakEntity<Self>,
        id: TabId,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<bool> {
        let Some((dirty, title)) = this.update(cx, |w, cx| {
            w.select(id, cx);
            w.tab(id).map(|t| (t.is_dirty(), t.label()))
        })?
        else {
            return Ok(false);
        };
        if dirty {
            let reply = this.update(cx, |w, cx| {
                w.ask(
                    format!("Save changes to {title}?"),
                    "Save your changes before closing. Discard also deletes the local recovery draft.",
                    vec![
                        (Choice::Cancel, "Cancel"),
                        (Choice::Discard, "Discard"),
                        (Choice::Save, "Save"),
                    ],
                    cx,
                )
            })?;
            match reply.await.unwrap_or(Choice::Cancel) {
                Choice::Discard => {}
                Choice::Save => {
                    let saving =
                        this.update_in(cx, |w, window, cx| w.save_task(id, false, window, cx))?;
                    if !saving.await {
                        return Ok(false);
                    }
                    if this.read_with(cx, |w, _| w.tab(id).is_some_and(Tab::is_dirty))? {
                        anyhow::bail!(
                            "New changes arrived while saving. Save again or discard them before closing."
                        );
                    }
                }
                _ => return Ok(false),
            }
        }
        let hosting = this.read_with(cx, |w, _| {
            w.tab(id).and_then(|t| {
                let session = t.session.as_ref()?;
                (session.hosted && session.sharing).then(|| t.doc.fingerprint())
            })
        })?;
        if let Some(confirmed) = hosting {
            let reply = this.update(cx, |w, cx| {
                w.ask(
                    "End this shared session?",
                    "Everyone connected to this document will be disconnected. Other tabs will stay connected.",
                    vec![(Choice::Cancel, "Cancel"), (Choice::Close, "End session")],
                    cx,
                )
            })?;
            if reply.await.unwrap_or(Choice::Cancel) != Choice::Close {
                return Ok(false);
            }
            let changed = this.read_with(cx, |w, _| {
                w.tab(id).is_some_and(|t| t.doc.fingerprint() != confirmed)
            })?;
            if changed {
                anyhow::bail!(
                    "New changes arrived while confirming. Save or discard them before closing."
                );
            }
        }
        Ok(true)
    }

    /// Quit: every tab is resolved in order before anything closes; Cancel
    /// keeps the whole workspace. Then sessions end, recovery keeps only
    /// saved files, and `QuitResolved` is emitted.
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.working = true;
        cx.spawn_in(window, async move |this, cx| {
            let quit = Self::quit_flow(&this, cx).await;
            let _ = this.update(cx, |w, cx| {
                w.working = false;
                match quit {
                    Ok(true) => cx.emit(WorkspaceEvent::QuitResolved),
                    Ok(false) => {}
                    Err(error) => w.fail(error.to_string(), cx),
                }
            });
        })
        .detach();
    }

    async fn quit_flow(
        this: &WeakEntity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<bool> {
        let (selected, ids) = this.read_with(cx, |w, _| {
            (
                w.selected,
                w.tabs.iter().skip(1).map(|t| t.id).collect::<Vec<_>>(),
            )
        })?;
        let mut decisions = Vec::new();
        for id in ids {
            if !Self::resolve_changes(this, id, cx).await? {
                this.update(cx, |w, cx| w.select(selected, cx))?;
                return Ok(false);
            }
            if let Some(fingerprint) =
                this.read_with(cx, |w, _| w.tab(id).map(|t| t.doc.fingerprint()))?
            {
                decisions.push((id, fingerprint));
            }
        }
        let changed = this.read_with(cx, |w, _| {
            decisions.iter().any(|(id, fingerprint)| {
                w.tab(*id)
                    .is_some_and(|t| t.doc.fingerprint() != *fingerprint)
            })
        })?;
        if changed {
            anyhow::bail!(
                "Documents changed while quitting. Review the new changes and quit again."
            );
        }
        let sessions = this.update(cx, |w, cx| {
            w.select(selected, cx);
            w.tabs
                .iter_mut()
                .filter_map(|t| t.session.take())
                .collect::<Vec<_>>()
        })?;
        for session in sessions {
            session.control.close().await;
        }
        // After a normal quit, saved tabs reopen from disk. Discarded unnamed
        // drafts never return.
        this.update(cx, |w, cx| {
            w.recovery_timer = None;
            w.recovery_deadline = None;
            if w.recovery {
                let workspace = RecoveryWorkspace {
                    active_id: w
                        .tab(selected)
                        .map(|t| t.recovery_id.clone())
                        .unwrap_or_default(),
                    tabs: w
                        .tabs
                        .iter()
                        .filter_map(|t| {
                            Some(RecoveryTab {
                                id: t.recovery_id.clone(),
                                path: Some(files::display_path(t.file.as_deref()?)),
                                markdown: String::new(),
                                dirty: false,
                                baseline: None,
                            })
                        })
                        .collect(),
                };
                let dir = cx.global::<AppDirs>().data.clone();
                files::store_workspace(&dir, true, Some(&workspace)).map_err(anyhow::Error::msg)
            } else {
                Ok(())
            }
        })??;
        Ok(true)
    }

    fn remove(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        self.switcher = None;
        self.tabs.remove(index);
        if self.share.dialog == Some(id) {
            self.share.dialog = None;
            self.share.setup = None;
        }
        if self.share.capacity.is_some_and(|(tab, _)| tab == id) {
            self.share.capacity = None;
        }
        if self
            .share
            .joining
            .as_ref()
            .is_some_and(|(tab, _, _)| *tab == id)
        {
            self.share.joining = None;
        }
        if self.selected == id {
            self.dismiss_search(cx);
            let next = index.min(self.tabs.len() - 1);
            self.tabs[next].last_active = std::time::Instant::now();
            self.selected = self.tabs[next].id;
            if next > 0 {
                self.tab_scroll.scroll_to_item(next - 1);
            }
            cx.emit(WorkspaceEvent::SelectedChanged(self.selected));
        }
        cx.emit(WorkspaceEvent::TabsChanged);
        self.focus_selected(window, cx);
        self.changed(cx);
    }

    // Files ---------------------------------------------------------------

    fn remember_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.recent.first() == Some(&path) {
            return;
        }
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(files::RECENT_LIMIT);
        self.save_recent(cx);
    }

    pub(crate) fn clear_recent(&mut self, cx: &mut Context<Self>) {
        self.recent.clear();
        self.save_recent(cx);
    }

    fn save_recent(&mut self, cx: &mut Context<Self>) {
        if files::save_recent(&cx.global::<AppDirs>().data, &self.recent).is_err() {
            self.show_notice("Could not save the recent file list.", cx);
        }
        cx.notify();
    }

    /// Opens a Markdown file, or selects its tab if it is already open.
    pub fn open_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TabId, FileError> {
        let result = self.try_open(path, window, cx);
        if let Ok(id) = &result {
            if let Some(path) = self.tab(*id).and_then(|t| t.file.clone()) {
                self.remember_file(path, cx);
            }
        }
        if let Err(error) = &result {
            self.fail(error.to_string(), cx);
        }
        result
    }

    fn try_open(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TabId, FileError> {
        files::markdown_path(path)?;
        let path = path.canonicalize().map_err(|_| FileError::Unavailable)?;
        if let Some(id) = self
            .tabs
            .iter()
            .find(|t| t.file.as_deref() == Some(&path))
            .map(|t| t.id)
        {
            self.select(id, cx);
            self.focus_selected(window, cx);
            return Ok(id);
        }
        // Read before adding a tab, so a bad file cannot disrupt the workspace.
        let (text, stamp) = files::read_markdown(&path)?;
        let mut tab = self.make_tab(TabKind::Document, window, cx);
        veil_doc::load_markdown(&tab.doc, &text, &path.to_string_lossy());
        tab.set_saved_fingerprint(tab.doc.fingerprint());
        tab.file = Some(path);
        tab.file_stamp = Some(stamp);
        let id = self.insert_tab(tab, window, cx);
        self.refresh_title(id, window, cx);
        Ok(id)
    }

    /// The Open file… command: a dialog, then [`Self::open_path`].
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = files::open_dialog(window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = dialog.await {
                let _ = this.update_in(cx, |w, window, cx| w.open_path(&path, window, cx));
            }
        })
        .detach();
    }

    /// Route one launch batch in order. Invitations always require an explicit join.
    pub fn receive_launch(&mut self, args: &[String], window: &mut Window, cx: &mut Context<Self>) {
        for arg in args {
            if arg.starts_with("veil://join/") {
                self.join_tab(window, cx);
                if let Some(tab) = self.selected() {
                    tab.start
                        .invitation
                        .update(cx, |field, cx| field.set_value(arg.clone(), window, cx));
                    tab.start
                        .name
                        .update(cx, |field, cx| field.focus(window, cx));
                }
            } else {
                let path = Path::new(arg);
                if path.is_absolute()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    let _ = self.open_path(path, window, cx);
                }
            }
        }
    }

    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            let _ = self.open_path(path, window, cx);
        }
    }

    /// Save (or Save As) a document, asking first if its file changed.
    pub fn save(&mut self, id: TabId, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save_task(id, save_as, window, cx).detach();
    }

    /// Resolves to whether the document was saved.
    pub(crate) fn save_task(
        &mut self,
        id: TabId,
        save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        cx.spawn_in(window, async move |this, cx| {
            Self::save_flow(this, id, save_as, cx)
                .await
                .unwrap_or(false)
        })
    }

    async fn save_flow(
        this: WeakEntity<Self>,
        id: TabId,
        mut save_as: bool,
        cx: &mut AsyncWindowContext,
    ) -> anyhow::Result<bool> {
        let mut overwrite = false;
        loop {
            let needs_dialog = this.read_with(cx, |w, _| {
                save_as || w.tab(id).is_some_and(|t| t.file.is_none())
            })?;
            let target = if needs_dialog {
                let dialog = this.update_in(cx, |w, window, _| w.save_dialog(id, window))?;
                match dialog.await {
                    Some(path) => Some(path),
                    None => return Ok(false),
                }
            } else {
                None
            };
            match this.update(cx, |w, cx| w.write(id, target, overwrite, cx))? {
                Ok(()) => return Ok(true),
                Err(FileError::ChangedOnDisk) => {
                    let reply = this.update(cx, |w, cx| {
                        w.ask(
                            "File changed outside Veil",
                            "Overwrite the external changes, or save your document to another file?",
                            vec![
                                (Choice::Cancel, "Cancel"),
                                (Choice::SaveAs, "Save As…"),
                                (Choice::Overwrite, "Overwrite"),
                            ],
                            cx,
                        )
                    })?;
                    match reply.await {
                        Ok(Choice::Overwrite) => {
                            overwrite = true;
                            save_as = false;
                        }
                        Ok(Choice::SaveAs) => save_as = true,
                        _ => return Ok(false),
                    }
                }
                Err(error) => {
                    this.update(cx, |w, cx| w.fail(error.to_string(), cx))?;
                    return Ok(false);
                }
            }
        }
    }

    fn save_dialog(
        &self,
        id: TabId,
        window: &Window,
    ) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
        let tab = self.tab(id);
        let suggested =
            veil_doc::suggested_filename(&tab.map(|t| t.doc.title()).unwrap_or_default());
        let directory = tab.and_then(|t| t.file.as_ref()?.parent().map(Path::to_owned));
        files::save_dialog(window, &suggested, directory.as_deref())
    }

    /// Writes a document to its file, or to `target` (Save As).
    fn write(
        &mut self,
        id: TabId,
        target: Option<PathBuf>,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), FileError> {
        let Some(index) = self.index_of(id) else {
            return Ok(());
        };
        let tab = &self.tabs[index];
        let (path, expected) = match target {
            Some(path) => {
                files::markdown_path(&path)?;
                let path = files::canonical(&path)?;
                if self
                    .tabs
                    .iter()
                    .any(|t| t.id != id && t.file.as_deref() == Some(&path))
                {
                    return Err(FileError::AlreadyOpen);
                }
                (path, None)
            }
            None => {
                if tab.external_change && !overwrite {
                    return Err(FileError::ChangedOnDisk);
                }
                let path = tab.file.clone().ok_or(FileError::Folder)?;
                (path, tab.file_stamp.filter(|_| !overwrite))
            }
        };
        let fingerprint = tab.doc.fingerprint();
        let text = veil_doc::save_markdown(&tab.doc);
        let stamp = files::write_markdown(&path, &text, expected)?;
        self.remember_file(path.clone(), cx);
        let tab = &mut self.tabs[index];
        tab.file = Some(path);
        tab.file_stamp = Some(stamp);
        tab.external_change = false;
        tab.set_saved_fingerprint(fingerprint);
        if tab.is_dirty() {
            self.show_notice("Saved. Newer changes are still unsaved.", cx);
        }
        self.changed(cx);
        Ok(())
    }

    // Prompts and messages --------------------------------------------------

    /// Shows a prompt; the receiver gets the choice (Cancel when dismissed).
    pub(crate) fn ask(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        choices: Vec<(Choice, &'static str)>,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Choice> {
        let (reply, receiver) = oneshot::channel();
        if let Some(previous) = self.prompt.take() {
            if let Some(reply) = previous.reply {
                let _ = reply.send(Choice::Cancel);
            }
        }
        self.prompt = Some(Prompt {
            title: title.into(),
            message: message.into(),
            choices,
            reply: Some(reply),
        });
        cx.notify();
        receiver
    }

    /// The open prompt's title and message.
    pub fn prompt(&self) -> Option<(&str, &str)> {
        self.prompt
            .as_ref()
            .map(|p| (p.title.as_str(), p.message.as_str()))
    }

    pub fn resolve_prompt(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if let Some(reply) = self.prompt.take().and_then(|p| p.reply) {
            let _ = reply.send(choice);
        }
        cx.notify();
    }

    /// Errors stay until dismissed.
    pub(crate) fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Notices are transient: they go after 5 s.
    pub(crate) fn show_notice(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(message.into());
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |w, cx| {
                w.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// A press on empty space in a dialog, Settings or the start screen
    /// leaves the text field it came from. Inputs and buttons mark their own
    /// presses (`prevent_default`) and keep them; the workspace takes focus,
    /// so its shortcuts keep working.
    pub fn release_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.default_prevented() && !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    // Recovery --------------------------------------------------------------

    /// Something changed: repaint, and schedule recovery if it is on.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.recovery {
            return;
        }
        self.recovery_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RECOVERY_DELAY).await;
            let _ = this.update(cx, |w, cx| w.persist(cx));
        }));
        if self.recovery_deadline.is_none() {
            self.recovery_deadline = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RECOVERY_DEADLINE).await;
                let _ = this.update(cx, |w, cx| w.persist(cx));
            }));
        }
    }

    fn recovery_workspace(&self) -> RecoveryWorkspace {
        RecoveryWorkspace {
            active_id: self
                .selected()
                .map(|t| t.recovery_id.clone())
                .unwrap_or_default(),
            tabs: self
                .tabs
                .iter()
                .filter(|t| t.kind == TabKind::Document)
                .map(|t| RecoveryTab {
                    id: t.recovery_id.clone(),
                    path: t.file.as_deref().map(files::display_path),
                    markdown: veil_doc::save_markdown(&t.doc),
                    dirty: t.is_dirty(),
                    baseline: Some(t.saved_fingerprint.clone()),
                })
                .collect(),
        }
    }

    /// Writes recovery now.
    pub fn persist(&mut self, cx: &mut Context<Self>) {
        self.recovery_timer = None;
        self.recovery_deadline = None;
        let dir = cx.global::<AppDirs>().data.clone();
        let workspace = self.recovery.then(|| self.recovery_workspace());
        if let Err(error) = files::store_workspace(&dir, self.recovery, workspace.as_ref()) {
            self.fail(error, cx);
        }
    }

    pub fn recovery_enabled(&self) -> bool {
        self.recovery
    }

    /// Settings: turns recovery on or off, writing the choice first.
    pub fn set_recovery(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let dir = cx.global::<AppDirs>().data.clone();
        let workspace = enabled.then(|| self.recovery_workspace());
        match files::store_workspace(&dir, enabled, workspace.as_ref()) {
            Ok(()) => self.recovery = enabled,
            Err(error) => self.fail(error, cx),
        }
        self.recovery_timer = None;
        self.recovery_deadline = None;
        cx.notify();
    }

    /// Reopens the recovered workspace, if recovery is on: saved files from
    /// disk and unsaved drafts. Sessions are never restored.
    pub fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = cx.global::<AppDirs>().data.clone();
        let snapshot = files::load_workspace(&dir);
        self.recovery = snapshot.enabled;
        if let Some(warning) = snapshot.warning {
            self.fail(warning, cx);
        }
        let Some(workspace) = snapshot.workspace.filter(|_| snapshot.enabled) else {
            return;
        };
        let mut active = None;
        for entry in workspace.tabs {
            if self.tabs.iter().any(|t| t.recovery_id == entry.id) {
                self.fail("A damaged recovery tab could not be reopened.", cx);
                continue;
            }
            let file = entry.path.as_deref().and_then(|path| {
                let path = Path::new(path).canonicalize().ok()?;
                let (text, stamp) = files::read_markdown(&path).ok()?;
                Some((path, text, stamp))
            });
            if file.is_none() && !entry.dirty {
                if let Some(path) = &entry.path {
                    self.fail(format!("A saved file could not be reopened: {path}"), cx);
                }
                continue;
            }
            if let Some((path, _, _)) = &file {
                if self.tabs.iter().any(|t| t.file.as_ref() == Some(path)) {
                    continue;
                }
            }
            let mut tab = self.make_tab(TabKind::Document, window, cx);
            tab.recovery_id = entry.id.clone();
            let name = entry.path.clone().unwrap_or_default();
            match &file {
                Some((path, disk, stamp)) => {
                    // The saved state is the file on disk; a dirty tab
                    // reopens its draft over it.
                    let saved = VeilDoc::new();
                    veil_doc::load_markdown(&saved, disk, &name);
                    let source = if entry.dirty { &entry.markdown } else { disk };
                    veil_doc::load_markdown(&tab.doc, source, &name);
                    tab.set_saved_fingerprint(saved.fingerprint());
                    tab.external_change = entry.dirty
                        && entry
                            .baseline
                            .as_ref()
                            .is_some_and(|b| *b != tab.saved_fingerprint);
                    tab.file = Some(path.clone());
                    tab.file_stamp = Some(*stamp);
                }
                None => {
                    veil_doc::load_markdown(&tab.doc, &entry.markdown, &name);
                    if entry.path.is_some() {
                        self.fail(
                            "A missing file was recovered as an unsaved draft. Use Save As to choose a location.",
                            cx,
                        );
                    }
                }
            }
            let id = tab.id;
            if entry.id == workspace.active_id {
                active = Some(id);
            }
            self.insert_tab(tab, window, cx);
            self.refresh_title(id, window, cx);
        }
        if let Some(id) = active {
            self.select(id, cx);
            self.focus_selected(window, cx);
        }
    }

    fn render_overlay_toggle(&self, cx: &App) -> Option<gpui::AnyElement> {
        use crate::ui::{IconButton, IconName};
        let overlay = crate::overlay::Overlay::global(cx)?;
        let state = overlay.read(cx);
        let settings = state.settings();
        let visible = settings.visible;
        // The status bar no longer names the capture state, so a failed
        // capture exclusion shows here, on the overlay's own control.
        let capture = state.capture().label(settings.capture_exclusion);
        let problem = capture.starts_with("Capture exclusion");
        let (glyph, label) = if visible {
            (IconName::Eye, "Hide overlay")
        } else {
            (IconName::EyeOff, "Show overlay")
        };
        let mut tooltip = if let Some(shortcut) = state.toggle_shortcut(cx) {
            format!("{label} ({shortcut})")
        } else {
            label.to_owned()
        };
        if problem {
            tooltip = format!("{tooltip}\n{capture}");
        }
        Some(
            IconButton::new("document-overlay-toggle", glyph)
                .selector("document-overlay-toggle")
                .pressed(visible)
                .danger(problem)
                .tooltip(tooltip)
                .on_click(move |_, _, cx| overlay.update(cx, |o, cx| o.toggle_visible(cx)))
                .into_any_element(),
        )
    }

    /// Opens Settings at `section` (it keeps its state while open).
    pub fn open_settings(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SettingsView> {
        let view = match &self.settings {
            Some(view) => view.clone(),
            None => {
                let workspace = cx.entity().downgrade();
                let view = cx.new(|cx| SettingsView::new(workspace, section, window, cx));
                self.settings = Some(view.clone());
                view
            }
        };
        window.focus(&self.focus, cx);
        view.update(cx, |s, cx| s.set_section(section, cx));
        cx.notify();
        view
    }

    /// The open Settings dialog.
    pub fn settings(&self) -> Option<&Entity<SettingsView>> {
        self.settings.as_ref()
    }

    /// Closes Settings; unsaved hosting changes, credential included, are dropped.
    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.settings.take() {
            view.update(cx, |s, cx| s.discard_changes(window, cx));
        }
        self.focus_selected(window, cx);
        cx.notify();
    }

    pub fn toolbar_state(&self, cx: &App) -> Option<ToolbarState> {
        let tab = self.selected().filter(|t| t.kind == TabKind::Document)?;
        Some(ToolbarState::of(tab.editor.read(cx)))
    }

    /// App keybinds and tab shortcuts, ahead of the editor (capture phase).
    pub(crate) fn can_use_tray_actions(&self) -> bool {
        !self.working
            && self.prompt.is_none()
            && self.settings.is_none()
            && self.share.dialog.is_none()
            && self.share.capacity.is_none()
            && self.share.joining.is_none()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.is_some() {
            self.switcher_key(event, window, cx);
            cx.stop_propagation();
            return;
        }
        if !event.is_held && event.keystroke.key == "escape" {
            if self.search.is_some() {
                self.close_search(true, window, cx);
            } else if self.prompt.is_some() {
                self.resolve_prompt(Choice::Cancel, cx);
            } else if self.share.capacity.is_some() {
                self.resolve_capacity(false, false, window, cx);
            } else if self.share.joining.is_some() {
                self.cancel_join(cx);
            } else if self.share.dialog.is_some() {
                self.close_share_dialog(window, cx);
            } else if let Some(view) = &self.settings {
                if view.read(cx).recording().is_some() {
                    return;
                }
                if view.update(cx, |s, cx| s.overlay_controls_mut().cancel_edit(window, cx)) {
                    cx.stop_propagation();
                    return;
                }
                self.close_settings(window, cx);
            } else if self.share.people_open {
                self.toggle_people(false, cx);
            } else {
                return;
            }
            cx.stop_propagation();
            return;
        }
        if event.is_held
            || self.prompt.is_some()
            || self.settings.is_some()
            || self.share.dialog.is_some()
            || self.share.capacity.is_some()
            || self.share.joining.is_some()
        {
            return;
        }
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        let action = cx
            .try_global::<Keybinds>()
            .cloned()
            .unwrap_or_default()
            .action_for(keystroke);
        let handled = if m.control && !m.alt && keystroke.key == "tab" {
            self.begin_switch(m.shift, window, cx);
            true
        } else if action.is_none()
            && m.control
            && !m.alt
            && !m.shift
            && !m.platform
            && keystroke.key == "k"
        {
            self.open_search(window, cx);
            true
        } else if let (None, Some(digit)) = (action, physical_digit(keystroke)) {
            // Ctrl+1–8 select a tab and Ctrl+9 the last one, unless a
            // custom keybind claims them.
            let index = if digit == 9 {
                self.tabs.len() - 1
            } else {
                digit as usize
            };
            self.select_index(index, window, cx);
            true
        } else {
            match action {
                Some(KeybindAction::NewDocument) => {
                    self.new_document(window, cx);
                    true
                }
                Some(KeybindAction::OpenDocument) => {
                    self.open(window, cx);
                    true
                }
                Some(action @ (KeybindAction::SaveDocument | KeybindAction::SaveDocumentAs)) => {
                    if let Some(tab) = self.selected().filter(|t| t.kind == TabKind::Document) {
                        let id = tab.id;
                        self.save(id, action == KeybindAction::SaveDocumentAs, window, cx);
                    }
                    true
                }
                Some(KeybindAction::JoinDocument) => {
                    self.join_tab(window, cx);
                    true
                }
                Some(KeybindAction::CloseDocument) => {
                    self.request_close(self.selected, window, cx);
                    true
                }
                Some(KeybindAction::CopyInvite) => {
                    let host = self.selected().is_some_and(|t| {
                        t.session
                            .as_ref()
                            .is_some_and(|s| s.hosted && s.link.is_some())
                    });
                    if host {
                        self.copy_invite(self.selected, false, cx);
                    }
                    host
                }
                _ => false,
            }
        };
        if handled {
            cx.stop_propagation();
        }
    }
}

/// Ctrl+1–9 on the number row, physical key (no Alt or Shift).
fn physical_digit(keystroke: &gpui::Keystroke) -> Option<u8> {
    let m = keystroke.modifiers;
    if !m.control || m.alt || m.shift || m.platform {
        return None;
    }
    match keystroke.key.as_bytes() {
        [d @ b'1'..=b'9'] => Some(d - b'0'),
        _ => None,
    }
}

impl Workspace {
    fn render_toasts(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = self
            .notice
            .clone()
            .filter(|_| self.share.dialog.is_none())
            .map(|text| {
                toast::render(
                    "dismiss-notice",
                    text,
                    toast::Tone::Info,
                    theme,
                    None,
                    cx.listener(|w, _, _, cx| {
                        w.notice = None;
                        cx.notify();
                    }),
                )
            });
        let error = self.error.clone().map(|text| {
            let lower = text.to_ascii_lowercase();
            let action = (lower.contains("protocol") || lower.contains("update")).then(|| {
                gpui_component::button::Button::new("open-updates")
                    .slim()
                    .label("Open updates")
                    .on_click(cx.listener(|w, _, window, cx| {
                        w.error = None;
                        w.open_settings(Section::Updates, window, cx);
                    }))
                    .into_any_element()
            });
            toast::render(
                "dismiss-error",
                text,
                toast::Tone::Danger,
                theme,
                action,
                cx.listener(|w, _, _, cx| {
                    w.error = None;
                    cx.notify();
                }),
            )
        });
        // `.toast-region`: centred above the status bar.
        div()
            .absolute()
            .bottom(px(56.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(notice)
                    .children(error),
            )
    }
}

impl Workspace {
    /// Disconnected and compatibility banners above the document (`app-banners`).
    fn render_banners(
        &self,
        tab: &Tab,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let id = tab.id;
        let session = tab.session.as_ref()?;
        let disconnected = self.connection(id) == Connection::Disconnected;
        let banner = |theme: &Theme| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(crate::ui::icon(
                    crate::ui::IconName::CircleAlert,
                    16.,
                    theme.warning,
                ))
                .py(px(8.))
                .px(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.warning.opacity(0.35))
                .bg(theme.surface.blend(theme.warning.opacity(0.08)))
                .text_size(px(13.))
        };
        if !disconnected && session.warning.is_none() {
            return None;
        }
        Some(crate::motion::rise_in(
            "app-banners",
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(48.))
                .pt(px(16.))
                .when(disconnected, |d| {
                    d.child(
                        banner(theme)
                            .child(div().flex_1().child(
                                "Disconnected from the host. Your copy stays open until you leave.",
                            ))
                            .child(
                                gpui_component::button::Button::new("banner-reconnect")
                                    .slim()
                                    .label("Reconnect")
                                    .off(self.share.busy, theme)
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.reconnect(id, window, cx)
                                    })),
                            ),
                    )
                })
                .children(session.warning.clone().map(|warning| {
                    banner(theme)
                        .child(div().flex_1().child(SharedString::from(warning)))
                        .child(
                            crate::ui::IconButton::new("banner-dismiss", crate::ui::IconName::X)
                                .small()
                                .tooltip("Dismiss")
                                .on_click(
                                    cx.listener(move |w, _, _, cx| w.dismiss_warning(id, cx)),
                                ),
                        )
                })),
            -8.,
            std::time::Duration::ZERO,
        ))
    }

    /// The title bar's Share (hosts and local documents only).
    fn render_share_button(&self, tab: &Tab, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        use crate::ui::{IconButton, IconName};
        if tab.session.as_ref().is_some_and(|s| !s.hosted) {
            return None;
        }
        let id = tab.id;
        let sharing = tab.session.as_ref().is_some_and(|s| s.link.is_some());
        let glyph = if sharing {
            IconName::Radio
        } else {
            IconName::UserPlus
        };
        Some(
            IconButton::new("share-button", glyph)
                .selector("share-button")
                .pressed(sharing)
                .tooltip(if sharing {
                    "Sharing: manage invite"
                } else {
                    "Share"
                })
                .disabled(self.share.busy)
                .on_click(cx.listener(move |w, _, window, cx| w.request_share(id, window, cx))),
        )
    }

    /// The status bar's connection (`statusbar-connection`).
    fn connection_label(&self, tab: &Tab) -> Option<status_bar::ConnectionNote> {
        let others = tab
            .participants
            .iter()
            .filter(|p| p.peer_id != tab.doc.peer_id())
            .count();
        let guest = tab.session.as_ref().is_some_and(|s| !s.hosted);
        Some(match self.connection(tab.id) {
            Connection::Local => return None,
            Connection::Sharing => status_bar::ConnectionNote::people("Sharing".into()),
            Connection::Connected if guest => {
                status_bar::ConnectionNote::people("Connected".into())
            }
            Connection::Connected => {
                status_bar::ConnectionNote::people(format!("Shared with {others}").into())
            }
            Connection::Connecting => status_bar::ConnectionNote::dot("Connecting…".into(), false),
            Connection::Disconnected => {
                status_bar::ConnectionNote::dot("Disconnected".into(), true)
            }
        })
    }

    /// Share, joining and capacity dialogs, each on its own layer.
    fn render_share_layers(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let layer = |id: &'static str| div().id(id).absolute().inset_0();
        let mut layers = Vec::new();
        if let Some(tab) = self.share.dialog.and_then(|id| self.tab(id)) {
            layers.push(
                layer("share-layer")
                    .child(crate::sharing::share_dialog::render(
                        tab, self, theme, window, cx,
                    ))
                    .into_any_element(),
            );
        }
        if self.share.joining.is_some() {
            layers.push(
                layer("joining-layer")
                    .child(crate::sharing::share_dialog::joining(theme, cx))
                    .into_any_element(),
            );
        }
        if let Some((_, capacity)) = self.share.capacity {
            layers.push(
                layer("capacity-layer")
                    .child(crate::sharing::share_dialog::capacity(
                        capacity,
                        self.share.saved_public,
                        self.share.busy,
                        theme,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        layers
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Windows uses the native title for taskbar previews and Alt+Tab,
        // independently of the tabs drawn in our custom title bar.
        if self
            .caption_delay
            .as_ref()
            .is_none_or(|(id, _)| *id != self.selected)
        {
            // Switching away ends the typing burst, even on a quick return.
            self.caption_delay = None;
            let title = match self.selected() {
                Some(tab) => format!("{} — Veil", tab.label()),
                None => "Veil".to_owned(),
            };
            if title != self.window_title {
                window.set_window_title(&title);
                self.window_title = title;
            }
        }
        let theme = cx.global::<Theme>().clone();
        let connection = self
            .selected()
            .filter(|t| t.kind == TabKind::Document)
            .and_then(|t| self.connection_label(t));
        let note = self
            .selected()
            .filter(|t| t.kind == TabKind::Document)
            .map(screens::document::note)
            .unwrap_or_default();
        let body = match self.selected() {
            Some(tab) if tab.kind == TabKind::Document => {
                let requests = crate::sharing::people::requests(tab, self.share.busy, &theme, cx)
                    .map(IntoElement::into_any_element);
                let document = screens::document::render(tab, requests, &theme, window, cx);
                let people = (self.share.people_open && tab.session.is_some())
                    .then(|| crate::sharing::people::panel(tab, self, &theme, window, cx));
                div()
                    .size_full()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .children(self.render_banners(tab, &theme, cx))
                            .child(div().flex_1().min_h_0().child(document)),
                    )
                    .children(people)
                    .into_any_element()
            }
            Some(tab) => {
                screens::start::render(tab, &self.recent, &theme, window, cx).into_any_element()
            }
            None => div().into_any_element(),
        };
        // Switching tabs fades the new tab's content in.
        let body = match self.selected() {
            Some(tab) => crate::motion::fade_in(
                ("tab-body", tab.id.0 as usize),
                div().size_full().child(body),
            )
            .into_any_element(),
            None => body,
        };
        div()
            .id("workspace")
            .key_context("VeilWorkspace")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::switch_modifiers))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .text_color(theme.fg)
            .font_family(theme::FONT_UI)
            .text_size(px(14.))
            .child(
                // `.titlebar[data-tabs]`: the sunken tab row is the title bar.
                div()
                    .h(px(40.))
                    .flex()
                    .flex_shrink_0()
                    .pl(px(8.))
                    .bg(theme.surface_sunken)
                    .child(tab_bar::render(self, &theme, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(32.))
                            .h_full()
                            .window_control_area(gpui::WindowControlArea::Drag),
                    )
                    .children(
                        self.selected()
                            .filter(|t| t.kind == TabKind::Document)
                            .map(|t| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .mr(px(8.))
                                    .children(t.session.as_ref().map(|_| {
                                        crate::sharing::people::button(
                                            t,
                                            self.share.people_open,
                                            &theme,
                                            window,
                                            cx,
                                        )
                                    }))
                                    .children(self.render_overlay_toggle(cx))
                                    .children(self.render_share_button(t, cx))
                                    .child(document_menu::render(
                                        t.id,
                                        &t.doc.title(),
                                        t.session.as_ref().is_some_and(|s| !s.hosted),
                                        t.session
                                            .as_ref()
                                            .is_some_and(|s| s.hosted && s.link.is_some()),
                                        &theme,
                                        cx,
                                    ))
                            }),
                    )
                    .child(WindowControls),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .child(status_bar::render(
                connection,
                note,
                crate::updates::status_note(cx),
                &theme,
                cx.listener(|w, _, window, cx| {
                    let section = if crate::updates::attention(cx) {
                        Section::Updates
                    } else {
                        Section::General
                    };
                    w.open_settings(section, window, cx);
                }),
            ))
            .child(self.render_toasts(&theme, cx))
            .children(self.settings.clone().map(|view| {
                let scrim =
                    div()
                        .id("settings-scrim")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(theme.scrim)
                        .occlude()
                        .child(
                            div().id("settings-backdrop").absolute().inset_0().on_click(
                                cx.listener(|w, _, window, cx| w.close_settings(window, cx)),
                            ),
                        )
                        .child(view);
                crate::motion::fade_in("settings-scrim-enter", scrim)
            }))
            .children(self.render_search_layers())
            .children(self.render_switcher(&theme, window, cx))
            .children(self.render_share_layers(&theme, window, cx))
            .children(
                self.prompt
                    .as_ref()
                    .map(|prompt| confirm::render(prompt, &theme, cx)),
            )
    }
}
