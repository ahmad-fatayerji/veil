//! The workspace: tabs, selection, app keybinds, and the window's root view
//! (`DocumentWorkspace` in apps/desktop/src/workspace.tsx).

mod document_menu;
mod tab_bar;

use std::{path::PathBuf, sync::Arc};

use gpui::{
    div, px, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Styled, Subscription,
    Window,
};
use gpui_component::input::{InputEvent, InputState};
use veil_doc::VeilDoc;
use veil_editor::{Editor, EditorEvent, EditorStyle};
use veil_net::{Participant, SessionHandle, SessionStatus};

pub use crate::document::toolbar::ToolbarState;
use crate::{
    keybinds::{KeybindAction, Keybinds},
    screens,
    shell::window_controls::WindowControls,
    theme::{self, Theme},
};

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
    pub id: TabId,
    pub kind: TabKind,
    pub doc: Arc<VeilDoc>,
    pub editor: Entity<Editor>,
    pub title_input: Entity<InputState>,
    pub file: Option<PathBuf>,
    pub saved_fingerprint: String,
    pub session: Option<Arc<SessionHandle>>,
    pub status: Option<SessionStatus>,
    pub participants: Vec<Participant>,
    pub(crate) start: screens::start::StartState,
    _subscriptions: Vec<Subscription>,
}

impl Tab {
    /// Unsaved changes: the content differs from what was last saved (an
    /// empty document for a new one).
    pub fn is_dirty(&self) -> bool {
        self.kind == TabKind::Document && self.doc.fingerprint() != self.saved_fingerprint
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

    /// A Home tab nobody has started anything in.
    fn is_blank_home(&self) -> bool {
        matches!(self.kind, TabKind::Home | TabKind::Join) && !self.start.busy
    }
}

pub enum WorkspaceEvent {
    SelectedChanged(TabId),
    TabsChanged,
    QuitResolved,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    selected: TabId,
    next_id: u64,
    focus: FocusHandle,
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
            selected: TabId(0),
            next_id: 1,
            focus: cx.focus_handle(),
        };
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
        let editor = cx.new(|cx| Editor::new(doc.clone(), style, window, cx));
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let subscriptions = vec![
            cx.subscribe(&editor, |_, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::Edited | EditorEvent::SelectionChanged) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &title_input,
                window,
                move |this, input, event, window, cx| {
                    this.on_title_event(id, input, event, window, cx)
                },
            ),
        ];
        Tab {
            id,
            kind,
            saved_fingerprint: doc.fingerprint(),
            doc,
            editor,
            title_input,
            file: None,
            session: None,
            status: None,
            participants: Vec::new(),
            start: screens::start::StartState::new(kind == TabKind::Join, window, cx),
            _subscriptions: subscriptions,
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
                if next != value.as_ref() {
                    input.update(cx, |input, cx| input.set_value(next, window, cx));
                }
                cx.notify();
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

    /// `add`: a new tab, replacing the selected Home tab if it is blank.
    fn add(&mut self, kind: TabKind, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        let tab = self.make_tab(kind, window, cx);
        let id = tab.id;
        let replace = kind != TabKind::Home
            && self
                .selected()
                .is_some_and(|t| t.kind == TabKind::Home && t.is_blank_home());
        match self.index_of(self.selected).filter(|_| replace) {
            Some(index) => self.tabs[index] = tab,
            None => self.tabs.push(tab),
        }
        cx.emit(WorkspaceEvent::TabsChanged);
        self.select(id, cx);
        self.focus_selected(window, cx);
        id
    }

    pub fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        self.add(TabKind::Document, window, cx)
    }

    /// Opens the join form in a new tab.
    pub fn join_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> TabId {
        self.add(TabKind::Join, window, cx)
    }

    /// The start screen's New document: this tab becomes the document.
    pub(crate) fn start_document(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.index_of(id) {
            self.tabs[index].kind = TabKind::Document;
            cx.emit(WorkspaceEvent::TabsChanged);
            self.focus_selected(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn set_join_open(&mut self, id: TabId, open: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id) {
            let tab = &mut self.tabs[index];
            if tab.kind != TabKind::Document {
                tab.kind = if open { TabKind::Join } else { TabKind::Home };
                tab.start.join_open = open;
            }
            cx.notify();
        }
    }

    pub fn select(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.selected != id && self.tab(id).is_some() {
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
    pub fn request_close(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.remove(id, window, cx);
    }

    fn remove(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            let home = self.make_tab(TabKind::Home, window, cx);
            self.tabs.push(home);
        }
        if self.selected == id {
            self.selected = self.tabs[index.min(self.tabs.len() - 1)].id;
            cx.emit(WorkspaceEvent::SelectedChanged(self.selected));
        }
        cx.emit(WorkspaceEvent::TabsChanged);
        self.focus_selected(window, cx);
        cx.notify();
    }

    /// Resolves every tab, then emits `QuitResolved` (prompts: Task 4).
    pub fn request_quit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::QuitResolved);
    }

    pub fn toolbar_state(&self, cx: &App) -> Option<ToolbarState> {
        let tab = self.selected().filter(|t| t.kind == TabKind::Document)?;
        Some(ToolbarState::of(tab.editor.read(cx)))
    }

    /// App keybinds and tab shortcuts, ahead of the editor (capture phase).
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.is_held {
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
            let count = self.tabs.len();
            let index = self.index_of(self.selected).unwrap_or(0);
            let next = if m.shift {
                (index + count - 1) % count
            } else {
                (index + 1) % count
            };
            self.select_index(next, window, cx);
            true
        } else if let (None, Some(digit)) = (action, physical_digit(keystroke)) {
            // Ctrl+1–8 select a tab and Ctrl+9 the last one, unless a
            // custom keybind claims them.
            let index = if digit == 9 {
                self.tabs.len() - 1
            } else {
                digit as usize - 1
            };
            self.select_index(index, window, cx);
            true
        } else {
            match action {
                Some(KeybindAction::NewDocument) => {
                    self.new_document(window, cx);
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

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let body = match self.selected() {
            Some(tab) if tab.kind == TabKind::Document => {
                screens::document::render(tab, &theme, window, cx).into_any_element()
            }
            Some(tab) => screens::start::render(tab, &theme, cx).into_any_element(),
            None => div().into_any_element(),
        };
        div()
            .id("workspace")
            .key_context("VeilWorkspace")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::on_key_down))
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
                                    .child(document_menu::render(t.id, &t.doc.title(), &theme, cx))
                            }),
                    )
                    .child(WindowControls),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
    }
}
