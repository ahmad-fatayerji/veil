//! Sharing, joining and participants for the workspace's tabs
//! (`share`, `join`, `requestShare` and session state in AutomaticApp.tsx).

use std::sync::Arc;

use futures::{future::BoxFuture, StreamExt};
use gpui::{AppContext as _, Context, Entity, SharedString, Task, Window};
use gpui_component::input::{InputEvent, InputState};
use veil_editor::{Editor, EditorEvent};
use veil_net::{Activity, JoinMode, LocalPresence, SessionEvent, SessionStatus, ShareConfig};

use super::{Choice, TabId, TabKind, Workspace};
use crate::{
    hosting::Hosting,
    settings::{Section, SettingsView},
    sharing::{self, Capacity, Session, SessionControl, Sharing, Started},
};

const NAME_MAX: usize = 40;

/// Sharing state the workspace shows: the Share dialog, People, the join in
/// progress and the capacity dialog.
pub struct ShareUi {
    /// The tab whose Share dialog is open.
    pub(crate) dialog: Option<TabId>,
    /// "Your name" in the Share dialog.
    pub(crate) name: Entity<InputState>,
    pub(crate) invite: Entity<InputState>,
    pub(crate) busy: bool,
    /// The Share dialog's own error line.
    pub(crate) error: Option<SharedString>,
    /// Shared hosting fields embedded in the Share dialog until saved.
    pub(crate) setup: Option<Entity<SettingsView>>,
    pub(crate) people_open: bool,
    /// The Join tab and its in-flight join (dropping it cancels the join).
    pub(crate) joining: Option<(TabId, Task<()>, Task<()>)>,
    pub(crate) capacity: Option<(TabId, Capacity)>,
    /// People's "Connection details" is expanded.
    pub(crate) details_open: bool,
    /// "Hosted on …" in the Share dialog, read when it opens.
    pub(crate) hosting_summary: SharedString,
    /// The saved server is the public one (capacity dialog wording).
    pub(crate) saved_public: bool,
}

impl ShareUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Alex"));
        Self {
            dialog: None,
            name,
            invite: cx.new(|cx| InputState::new(window, cx)),
            busy: false,
            error: None,
            setup: None,
            people_open: false,
            joining: None,
            capacity: None,
            details_open: false,
            hosting_summary: SharedString::default(),
            saved_public: false,
        }
    }
}

/// The saved display name.
pub fn display_name(cx: &gpui::App) -> String {
    cx.try_global::<crate::app::Prefs>()
        .and_then(|p| p.0.display_name.clone())
        .unwrap_or_default()
}

/// The connection shown in the status bar (`connection` in AutomaticApp.tsx).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Local,
    Sharing,
    Connected,
    Connecting,
    Disconnected,
}

impl Workspace {
    /// Subscriptions every name field needs: typing saves the display name.
    /// Enter submits the form (`onSubmit`).
    pub(crate) fn watch_name_input(
        &mut self,
        input: &Entity<InputState>,
        on_enter: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Subscription {
        cx.subscribe_in(
            input,
            window,
            move |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value();
                    let next: String = value.chars().take(NAME_MAX).collect();
                    if next != value.as_ref() {
                        input.update(cx, |i, cx| i.set_value(next.clone(), window, cx));
                    }
                    this.save_display_name(next, cx);
                }
                InputEvent::PressEnter { .. } => on_enter(this, window, cx),
                _ => {}
            },
        )
    }

    /// Enter in the Share dialog's name field: Create invite link.
    pub(crate) fn submit_share_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.share.dialog else { return };
        let started = self.tab(id).is_some_and(|t| t.session.is_some());
        if !started && !self.share.busy && !display_name(cx).trim().is_empty() {
            if let Some(setup) = &self.share.setup {
                setup.update(cx, |s, cx| s.save_hosting(window, cx));
            } else {
                self.start_share(id, window, cx);
            }
        }
    }

    /// Enter in the join form: Join session, once both fields are filled.
    pub(crate) fn submit_join(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.tab(id).is_some_and(|t| {
            !t.start.busy
                && !t.start.name.read(cx).value().trim().is_empty()
                && !t.start.invitation.read(cx).value().trim().is_empty()
        });
        if ready {
            self.join(id, window, cx);
        }
    }

    fn save_display_name(&mut self, name: String, cx: &mut Context<Self>) {
        let result = crate::app::update_prefs(cx, |p| {
            p.display_name = (!name.is_empty()).then_some(name);
        });
        if let Err(error) = result {
            self.fail(error, cx);
        }
        cx.notify();
    }

    /// The display name changed (here or in Settings): every session follows.
    pub(crate) fn display_name_changed(&mut self, cx: &mut Context<Self>) {
        let name = display_name(cx);
        for tab in &self.tabs {
            if let Some(session) = &tab.session {
                session.control.rename(name.trim());
            }
        }
        let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            self.publish_presence(id, None, cx);
        }
    }

    /// The tab's connection, as the status bar names it.
    pub fn connection(&self, id: TabId) -> Connection {
        let Some(tab) = self.tab(id) else {
            return Connection::Local;
        };
        let Some(session) = &tab.session else {
            return Connection::Local;
        };
        if !session.hosted {
            return match &tab.status {
                Some(SessionStatus::Connected) => Connection::Connected,
                Some(SessionStatus::Disconnected | SessionStatus::Ended { .. }) => {
                    Connection::Disconnected
                }
                _ => Connection::Connecting,
            };
        }
        if tab
            .participants
            .iter()
            .any(|p| p.peer_id != tab.doc.peer_id())
        {
            Connection::Connected
        } else if session.link.is_some() {
            Connection::Sharing
        } else {
            Connection::Local
        }
    }

    // Share ---------------------------------------------------------------

    pub fn share_dialog(&self) -> Option<TabId> {
        self.share.dialog
    }

    pub fn share_busy(&self) -> bool {
        self.share.busy
    }

    pub fn share_error(&self) -> Option<&str> {
        self.share.error.as_deref()
    }

    pub fn pending_share(&self) -> Option<TabId> {
        self.share.setup.as_ref().and(self.share.dialog)
    }

    pub fn capacity(&self) -> Option<Capacity> {
        self.share.capacity.map(|(_, c)| c)
    }

    fn open_share_dialog(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let name = display_name(cx);
        self.share.name.update(cx, |input, cx| {
            if input.value().as_ref() != name {
                input.set_value(name, window, cx);
            }
        });
        let link = self
            .tab(id)
            .and_then(|t| t.session.as_ref()?.link.clone())
            .unwrap_or_default();
        self.share
            .invite
            .update(cx, |input, cx| input.set_value(link, window, cx));
        self.refresh_hosting(cx);
        self.notice = None;
        self.share.error = None;
        self.share.dialog = Some(id);
        // Keys go to the dialog, never the document behind it.
        if self.tab(id).is_some_and(|t| t.session.is_none()) {
            self.share
                .name
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// `hostingSummary`: "Veil public servers" or the saved server's host.
    fn refresh_hosting(&mut self, cx: &mut Context<Self>) {
        let saved = cx.global::<Hosting>().0.load();
        let public = !saved.server.is_empty()
            && saved
                .server
                .trim_end_matches('/')
                .eq_ignore_ascii_case(saved.official.trim_end_matches('/'))
            && !saved.credential;
        self.share.saved_public = public;
        self.share.hosting_summary = if public {
            "Veil public servers".into()
        } else {
            sharing::server_host(&saved.server).into()
        };
    }

    pub fn close_share_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.share.dialog = None;
        self.share
            .invite
            .update(cx, |field, cx| field.set_value("", window, cx));
        if let Some(setup) = self.share.setup.take() {
            setup.update(cx, |s, cx| s.discard_changes(window, cx));
        }
        self.share.error = None;
        self.focus_selected(window, cx);
        cx.notify();
    }

    /// Ask for any missing name or hosting choice in the same Share dialog.
    pub fn request_share(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id).filter(|t| t.kind == TabKind::Document) else {
            return;
        };
        if self.share.busy {
            return;
        }
        match &tab.session {
            Some(session) if !session.hosted => {}
            Some(session) if session.link.is_some() => self.open_share_dialog(id, window, cx),
            Some(_) => self.enable_sharing(id, window, cx),
            None => {
                if cx.global::<Hosting>().0.load().server.is_empty() {
                    self.open_share_dialog(id, window, cx);
                    self.change_hosting(window, cx);
                } else if display_name(cx).trim().is_empty() {
                    self.open_share_dialog(id, window, cx);
                } else {
                    self.start_share(id, window, cx);
                }
            }
        }
    }

    pub fn hosting_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pending_share() else {
            return;
        };
        self.share.setup = None;
        self.refresh_hosting(cx);
        window.focus(&self.focus, cx);
        self.start_share(id, window, cx);
    }

    pub fn change_hosting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.share.dialog.is_none() || self.share.setup.is_some() {
            return;
        }
        let workspace = cx.entity().downgrade();
        let setup = cx.new(|cx| {
            let mut view = SettingsView::new(workspace, Section::Sharing, window, cx);
            view.share_setup = true;
            view
        });
        cx.observe(&setup, |_, _, cx| cx.notify()).detach();
        self.share.setup = Some(setup);
        cx.notify();
    }

    /// Starts hosting the tab (`share`), then shows the link.
    pub fn start_share(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        if tab.session.is_some() || self.share.busy {
            return;
        }
        let server = cx.global::<Hosting>().0.load().server;
        if server.is_empty() {
            self.open_share_dialog(id, window, cx);
            self.change_hosting(window, cx);
            return;
        }
        let name = display_name(cx);
        let backend = cx.global::<Sharing>().0.clone();
        let doc = tab.doc.clone();
        let color = sharing::color_for(&doc);
        let cfg = ShareConfig {
            server,
            display_name: if name.trim().is_empty() {
                "You".into()
            } else {
                name.trim().into()
            },
            color: color.clone(),
            app_version: backend.app_version(),
        };
        let starting = backend.share(doc, cfg);
        self.share.busy = true;
        self.share.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = starting.await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.share.busy = false;
                match result {
                    Ok(started) => {
                        if w.tab(id).is_none() {
                            let control = started.control.clone();
                            cx.background_spawn(control.close()).detach();
                            return;
                        }
                        w.attach_started(id, true, color, started, window, cx);
                        w.open_share_dialog(id, window, cx);
                    }
                    Err(error) => match Capacity::of(&error) {
                        Some(capacity) => {
                            w.refresh_hosting(cx);
                            w.share.dialog = None;
                            w.share.capacity = Some((id, capacity));
                            window.focus(&w.focus, cx);
                        }
                        None if w.share.dialog == Some(id) => w.share.error = Some(error.into()),
                        None => w.fail(error, cx),
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The capacity dialog's buttons.
    /// The capacity dialog's buttons (Cancel when neither).
    pub fn resolve_capacity(
        &mut self,
        retry: bool,
        own: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, _)) = self.share.capacity.take() else {
            return;
        };
        if own {
            self.open_share_dialog(id, window, cx);
            self.change_hosting(window, cx);
            if let Some(settings) = &self.share.setup {
                settings.update(cx, |s, cx| {
                    s.set_hosting_mode(crate::settings::HostingMode::Custom, window, cx)
                });
            }
        } else if retry {
            self.start_share(id, window, cx);
        } else {
            self.focus_selected(window, cx);
        }
        cx.notify();
    }

    /// Wires a started session to its tab.
    fn attach_started(
        &mut self,
        id: TabId,
        hosted: bool,
        color: String,
        started: Started,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Started {
            control,
            mut events,
        } = started;
        let mut session = Session::new(hosted, control);
        session.color = color;
        session.events = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |w, window, cx| w.session_event(id, event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        if let Some(index) = self.index_of(id) {
            let tab = &mut self.tabs[index];
            tab.status = Some(if hosted {
                SessionStatus::Connected
            } else {
                SessionStatus::Connecting
            });
            tab.session = Some(session);
        }
        self.publish_presence(id, Some(Activity::Document), cx);
        cx.emit(super::WorkspaceEvent::TabsChanged);
        cx.notify();
    }

    fn session_event(
        &mut self,
        id: TabId,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        let Some(session) = tab.session.as_mut() else {
            return;
        };
        match event {
            SessionEvent::Status(status) => {
                if matches!(
                    status,
                    SessionStatus::Disconnected | SessionStatus::Ended { .. }
                ) {
                    tab.participants.clear();
                    tab.editor
                        .update(cx, |e, cx| e.set_remote_cursors(Vec::new(), cx));
                    cx.emit(super::WorkspaceEvent::PresenceChanged(id));
                }
                tab.status = Some(status);
            }
            SessionEvent::Participants(list) => {
                tab.participants = list;
                let cursors = tab.remote_cursors();
                tab.editor
                    .update(cx, |e, cx| e.set_remote_cursors(cursors, cx));
                cx.emit(super::WorkspaceEvent::PresenceChanged(id));
            }
            SessionEvent::Pending(list) => session.pending = list,
            // The first link can arrive after the dialog has already opened.
            SessionEvent::Link(link) => self.set_link(id, link, window, cx),
            SessionEvent::ServiceOnline(online) => session.service_online = online,
            SessionEvent::Warning(text) => {
                // Compatibility warnings stay as a banner; progress notices
                // are transient (`warning` vs `setNotice` in 1.x).
                if is_compatibility(&text) {
                    session.warning = Some(text);
                } else {
                    self.show_notice(text, cx);
                }
            }
        }
        cx.notify();
    }

    /// Sends this tab's presence: name, colour, activity and caret.
    pub(crate) fn publish_presence(
        &mut self,
        id: TabId,
        activity: Option<Activity>,
        cx: &mut Context<Self>,
    ) {
        let name = display_name(cx);
        let Some(index) = self.index_of(id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        let Some(session) = tab.session.as_mut() else {
            return;
        };
        if let Some(activity) = activity {
            session.activity = activity;
        }
        let owner = session.presence_editor.as_ref().and_then(|e| e.upgrade());
        let editor = owner.as_ref().map(|e| e.read(cx));
        let cursor = editor.and_then(Editor::local_cursor);
        let markdown = editor.and_then(Editor::markdown_cursor);
        session.control.set_presence(LocalPresence {
            name: if name.trim().is_empty() {
                "You".into()
            } else {
                name.trim().into()
            },
            color: session.color.clone(),
            activity: session.activity,
            cursor,
            markdown,
        });
    }

    /// Only the focused editor in the active window owns presence. Mirrored
    /// selections and delayed blur events from the other view must not win.
    pub(crate) fn on_editor_event(
        &mut self,
        id: TabId,
        editor: &Entity<Editor>,
        event: &EditorEvent,
        active: bool,
        cx: &mut Context<Self>,
    ) {
        if active && matches!(event, EditorEvent::Focused) {
            self.dismiss_search(cx);
        }
        if matches!(event, EditorEvent::SelectionChanged) {
            cx.notify();
        }
        let selected = self.selected == id;
        let Some(session) = self
            .tabs
            .iter_mut()
            .find(|t| t.id == id)
            .and_then(|t| t.session.as_mut())
        else {
            return;
        };
        let activity = if !active || !selected || matches!(event, EditorEvent::Blurred) {
            if session.presence_editor.as_ref() != Some(&editor.downgrade()) {
                return;
            }
            session.presence_editor = None;
            Activity::Away
        } else {
            session.presence_editor = Some(editor.downgrade());
            match event {
                EditorEvent::Activity(activity) => *activity,
                EditorEvent::SelectionChanged | EditorEvent::Edited | EditorEvent::ViewChanged => {
                    session.activity
                }
                _ => Activity::Document,
            }
        };
        if !matches!(
            event,
            EditorEvent::SelectionChanged | EditorEvent::Edited | EditorEvent::ViewChanged
        ) || activity == Activity::Away
        {
            session.idle = matches!(activity, Activity::Typing | Activity::Selecting).then(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = this.update(cx, |w, cx| {
                        w.publish_presence(id, Some(Activity::Document), cx);
                        cx.notify();
                    });
                })
            });
        }
        self.publish_presence(id, Some(activity), cx);
        cx.notify();
    }

    /// Runs a session command while the Share dialog shows busy.
    fn session_command<T: 'static>(
        &mut self,
        id: TabId,
        command: impl FnOnce(&Arc<dyn SessionControl>) -> BoxFuture<'static, Result<T, String>>,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(control) = self
            .tab(id)
            .and_then(|t| t.session.as_ref())
            .map(|s| s.control.clone())
        else {
            return;
        };
        if self.share.busy {
            return;
        }
        let future = command(&control);
        self.share.busy = true;
        self.share.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = future.await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.share.busy = false;
                match result {
                    Ok(value) => done(w, value, window, cx),
                    Err(error) if w.share.dialog == Some(id) => w.share.error = Some(error.into()),
                    Err(error) => w.fail(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_link(
        &mut self,
        id: TabId,
        link: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.share.dialog == Some(id) {
            self.share.invite.update(cx, |field, cx| {
                let value = link.as_deref().unwrap_or_default();
                if field.value().as_ref() != value {
                    field.set_value(value.to_owned(), window, cx);
                }
            });
        }
        if let Some(session) = self
            .index_of(id)
            .and_then(|i| self.tabs[i].session.as_mut())
        {
            session.link = link;
        }
        cx.emit(super::WorkspaceEvent::TabsChanged);
    }

    /// Share after Stop sharing: a new link, then the dialog.
    fn enable_sharing(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.share.dialog = Some(id);
        self.session_command(
            id,
            |c| c.reset_link(),
            move |w, link, window, cx| w.set_link(id, Some(link), window, cx),
            window,
            cx,
        );
    }

    /// "Turn sharing back on".
    pub fn turn_sharing_on(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.enable_sharing(id, window, cx);
    }

    pub fn reset_link(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.session_command(
            id,
            |c| c.reset_link(),
            move |w, link, window, cx| {
                w.set_link(id, Some(link), window, cx);
                w.show_notice(
                    "New link ready. The previous link no longer accepts new people.",
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub fn stop_sharing(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.session_command(
            id,
            |c| c.stop_sharing(),
            move |w, (), window, cx| {
                w.set_link(id, None, window, cx);
                w.show_notice(
                    "Sharing stopped. Existing collaborators stay connected.",
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub fn set_join_mode(
        &mut self,
        id: TabId,
        mode: JoinMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self
            .tab(id)
            .and_then(|t| t.session.as_ref())
            .map(|s| s.join_mode);
        if previous == Some(mode) || previous.is_none() {
            return;
        }
        let Some(control) = self
            .tab(id)
            .and_then(|t| t.session.as_ref())
            .map(|s| s.control.clone())
        else {
            return;
        };
        if self.share.busy {
            return;
        }
        // The choice shows at once; a refused change shows the previous one again.
        self.set_mode(id, mode);
        self.share.busy = true;
        self.share.error = None;
        let changing = control.set_join_mode(mode);
        cx.spawn_in(window, async move |this, cx| {
            let result = changing.await;
            let _ = this.update(cx, |w, cx| {
                w.share.busy = false;
                if let Err(error) = result {
                    if let Some(previous) = previous {
                        w.set_mode(id, previous);
                    }
                    w.share.error = Some(error.into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_mode(&mut self, id: TabId, mode: JoinMode) {
        if let Some(session) = self
            .index_of(id)
            .and_then(|i| self.tabs[i].session.as_mut())
        {
            session.join_mode = mode;
        }
    }

    pub fn approve(
        &mut self,
        id: TabId,
        guest: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_pending(id, &guest);
        self.session_command(id, move |c| c.approve(guest), |_, (), _, _| {}, window, cx);
    }

    pub fn reject(
        &mut self,
        id: TabId,
        guest: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_pending(id, &guest);
        self.session_command(id, move |c| c.reject(guest), |_, (), _, _| {}, window, cx);
    }

    fn forget_pending(&mut self, id: TabId, guest: &str) {
        if let Some(session) = self
            .index_of(id)
            .and_then(|i| self.tabs[i].session.as_mut())
        {
            session.pending.retain(|g| g.id != guest);
        }
    }

    pub fn reconnect(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.session_command(
            id,
            |c| {
                let reconnect = c.reconnect();
                Box::pin(async move {
                    reconnect.await;
                    Ok(())
                })
            },
            |_, (), _, _| {},
            window,
            cx,
        );
    }

    pub fn dismiss_warning(&mut self, id: TabId, cx: &mut Context<Self>) {
        if let Some(session) = self
            .index_of(id)
            .and_then(|i| self.tabs[i].session.as_mut())
        {
            session.warning = None;
        }
        cx.notify();
    }

    /// Copy invite link. The menu and shortcut announce it with a notice; the
    /// dialog and People copy buttons confirm it themselves (`quiet`).
    pub fn copy_invite(&mut self, id: TabId, quiet: bool, cx: &mut Context<Self>) {
        let Some(link) = self
            .tab(id)
            .and_then(|t| t.session.as_ref())
            .filter(|s| s.hosted)
            .and_then(|s| s.link.clone())
        else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
        if !quiet {
            self.show_notice("Invite link copied.", cx);
        }
    }

    // People ----------------------------------------------------------------

    pub fn people_open(&self) -> bool {
        self.share.people_open
    }

    pub fn toggle_people(&mut self, open: bool, cx: &mut Context<Self>) {
        self.share.people_open = open;
        cx.notify();
    }

    // Join ------------------------------------------------------------------

    pub fn joining(&self) -> Option<TabId> {
        self.share.joining.as_ref().map(|(id, _, _)| *id)
    }

    /// The start screen's Join session: joins into a fresh document; only a
    /// successful join turns the tab into that document.
    pub fn join(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.share.joining.is_some() {
            return;
        }
        let Some(tab) = self.tab(id).filter(|t| t.kind == TabKind::Join) else {
            return;
        };
        let link = tab.start.invitation.read(cx).value().trim().to_owned();
        let name = tab.start.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.fail("Enter your name.", cx);
            return;
        }
        if link.is_empty() {
            return;
        }
        if display_name(cx) != name {
            self.save_display_name(name.clone(), cx);
        }
        let document = self.make_tab(TabKind::Document, window, cx);
        let doc = document.doc.clone();
        let color = sharing::color_for(&doc);
        let backend = cx.global::<Sharing>().0.clone();
        let cfg = ShareConfig {
            server: String::new(),
            display_name: name,
            color: color.clone(),
            app_version: backend.app_version(),
        };
        let (confirm, mut questions) = sharing::confirm_channel();
        let joining = backend.join(link, doc, cfg, confirm);
        let asker = cx.spawn(async move |this, cx| {
            while let Some((message, reply)) = questions.next().await {
                let asked = this.update(cx, |w, cx| {
                    w.ask(
                        "Session compatibility",
                        message,
                        vec![
                            (Choice::Cancel, "Cancel"),
                            (Choice::JoinAnyway, "Join anyway"),
                        ],
                        cx,
                    )
                });
                let accepted = match asked {
                    Ok(answer) => answer.await == Ok(Choice::JoinAnyway),
                    Err(_) => false,
                };
                let _ = reply.send(accepted);
            }
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = joining.await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.share.joining = None;
                w.set_busy(id, false, cx);
                match result {
                    Ok(started) => w.finish_join(id, document, color, started, window, cx),
                    Err(error) => w.fail(error, cx),
                }
            });
        });
        self.set_busy(id, true, cx);
        self.share.joining = Some((id, task, asker));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn set_busy(&mut self, id: TabId, busy: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id) {
            self.tabs[index].start.busy = busy;
        }
        cx.notify();
    }

    fn finish_join(
        &mut self,
        id: TabId,
        document: super::Tab,
        color: String,
        started: Started,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(id) else {
            cx.background_spawn(started.control.close()).detach();
            return;
        };
        let new_id = document.id;
        self.switcher = None;
        self.tabs[index] = document;
        if self.selected == id {
            self.selected = new_id;
            cx.emit(super::WorkspaceEvent::SelectedChanged(new_id));
        }
        self.attach_started(new_id, false, color, started, window, cx);
        self.refresh_title(new_id, window, cx);
        self.focus_selected(window, cx);
        self.changed(cx);
    }

    /// "Cancel join": drops the join, which closes its half-open session.
    pub fn cancel_join(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _, _)) = self.share.joining.take() {
            if self
                .prompt
                .as_ref()
                .is_some_and(|p| p.title == "Session compatibility")
            {
                self.resolve_prompt(Choice::Cancel, cx);
            }
            self.set_busy(id, false, cx);
        }
    }
}

fn is_compatibility(text: &str) -> bool {
    text.starts_with("You are using Veil")
        || text.contains("ompatibility")
        || text.contains("protocol")
}
