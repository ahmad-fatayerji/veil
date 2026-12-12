//! The desktop overlay: a second window over other apps that edits the
//! selected tab's document (`apps/desktop/src/overlay` and
//! `src-tauri/src/overlay` in 1.x).
//!
//! [`Overlay`] owns the device-local settings (`overlay.json`), the native
//! window and its styles. [`OverlayView`] is the window's root view: it
//! follows the workspace's selected tab and shows that tab's own
//! `Arc<VeilDoc>` in an overlay-styled editor, so both windows edit one
//! document in this process with no relay.

pub mod controls;
mod strip;
mod visibility_menu;

use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, AnyWindowHandle, App, Context, Entity, EventEmitter, Global, Hsla,
    MouseButton, MouseDownEvent, Pixels, Point, SharedString, Subscription, Task, WeakEntity,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    Root,
};
use veil_editor::{Editor, EditorMode, EditorStyle};
use veil_platform::{
    capture_support,
    overlay_settings::{self, Bounds, OverlaySettings, DEFAULTS_RESTORED, MIN_SIZE},
    CaptureSupport, Edge, NativeWindow, PlatformError,
};

use crate::{
    app::AppDirs,
    keybinds::Keybinds,
    theme::Theme,
    ui::ButtonExt as _,
    ui::{icon, kbd, IconName},
    workspace::{Connection, TabId, TabKind, Workspace, WorkspaceEvent},
};

/// What Windows reports about capture exclusion (`CaptureStatus` in 1.x).
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureStatus {
    /// `applied`, `disabled`, `unsupported`, `error` or `unknown`.
    pub status: &'static str,
    pub message: SharedString,
}

impl CaptureStatus {
    fn unknown() -> Self {
        Self {
            status: "unknown",
            message: "Checking capture capability…".into(),
        }
    }

    /// `capture_result` in 1.x, word for word.
    fn of(result: Result<(), PlatformError>, enabled: bool) -> Self {
        match result {
            Ok(()) if enabled => Self {
                status: "applied",
                message: "Windows confirmed the exclusion setting. Test your recording or sharing mode; this is not a guarantee.".into(),
            },
            Ok(()) => Self {
                status: "disabled",
                message: "Capture exclusion is off. The overlay may appear in recordings and screen sharing.".into(),
            },
            Err(error) => Self {
                status: if error.code == "UNSUPPORTED" {
                    "unsupported"
                } else {
                    "error"
                },
                message: format!("{} The overlay may be captured.", error.message).into(),
            },
        }
    }

    /// `captureLabel` in OverlayStatus.tsx: what the setting achieves.
    pub fn label(&self, enabled: bool) -> &'static str {
        if !enabled {
            "Visible in screen capture"
        } else if self.status == "unsupported" {
            "Capture exclusion unsupported"
        } else if self.status == "error" {
            "Capture exclusion failed"
        } else {
            "Hidden from compatible capture"
        }
    }
}

/// The overlay's settings, native window and status.
pub struct Overlay {
    settings: OverlaySettings,
    preview: Option<OverlaySettings>,
    dir: PathBuf,
    workspace: WeakEntity<Workspace>,
    support: CaptureSupport,
    capture: CaptureStatus,
    shortcut_warning: Option<SharedString>,
    warning: Option<SharedString>,
    error: Option<SharedString>,
    /// The global recovery shortcut is registered (plan 5, Task 4).
    pub(crate) recovery_available: bool,
    /// The global show/hide shortcut is registered.
    pub(crate) toggle_available: bool,
    capture_test: bool,
    window: Option<AnyWindowHandle>,
    native: Option<NativeWindow>,
    gesture: Option<Task<()>>,
    save_geometry: Option<Task<()>>,
}

pub enum OverlayEvent {
    /// Shown or hidden.
    VisibilityChanged(bool),
}

impl EventEmitter<OverlayEvent> for Overlay {}

/// The app's one overlay.
pub struct OverlayGlobal(pub Entity<Overlay>);
impl Global for OverlayGlobal {}

impl Overlay {
    /// Loads the settings from `AppDirs.config` (defaults and 1.x's warning
    /// when the file is unusable) and registers the overlay globally. The
    /// window opens with [`Overlay::open_window`].
    pub fn new(workspace: &Entity<Workspace>, cx: &mut App) -> Entity<Self> {
        let dir = cx.global::<AppDirs>().config.clone();
        let (settings, warning) = match overlay_settings::load(&dir) {
            Ok(settings) => (settings, None),
            Err(_) => (OverlaySettings::default(), Some(DEFAULTS_RESTORED.into())),
        };
        let workspace = workspace.downgrade();
        let overlay = cx.new(|_| Self {
            settings,
            preview: None,
            dir,
            workspace,
            support: capture_support(),
            capture: CaptureStatus::unknown(),
            shortcut_warning: None,
            warning,
            error: None,
            recovery_available: false,
            toggle_available: false,
            capture_test: false,
            window: None,
            native: None,
            gesture: None,
            save_geometry: None,
        });
        let owner = overlay.read(cx).workspace.clone();
        cx.subscribe(&overlay, move |_, _: &OverlayEvent, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.set_global(OverlayGlobal(overlay.clone()));
        overlay
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<OverlayGlobal>().map(|g| g.0.clone())
    }

    pub fn settings(&self) -> &OverlaySettings {
        self.preview.as_ref().unwrap_or(&self.settings)
    }

    pub fn capture(&self) -> &CaptureStatus {
        &self.capture
    }

    pub fn capture_support(&self) -> CaptureSupport {
        self.support
    }

    pub fn warning(&self) -> Option<&SharedString> {
        self.shortcut_warning.as_ref().or(self.warning.as_ref())
    }

    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    pub fn recovery_available(&self) -> bool {
        self.recovery_available
    }

    pub fn toggle_available(&self) -> bool {
        self.toggle_available
    }

    pub(crate) fn toggle_shortcut(&self, cx: &App) -> Option<String> {
        self.toggle_available().then(|| {
            cx.try_global::<Keybinds>()
                .cloned()
                .unwrap_or_default()
                .toggle_overlay
        })
    }

    pub fn capture_test(&self) -> bool {
        self.capture_test
    }

    /// Shown and accepting the mouse.
    pub fn interactive(&self) -> bool {
        self.settings.visible && !self.settings.click_through
    }

    pub fn native(&self) -> Option<NativeWindow> {
        self.native
    }

    /// Changes settings: refused unless valid (1.x ranges), applied to the
    /// window, then saved. Nothing changes when any step fails.
    pub fn update(
        &mut self,
        change: impl FnOnce(&mut OverlaySettings),
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let mut next = self.settings.clone();
        change(&mut next);
        let result = self.commit(next, cx);
        self.error = result.as_ref().err().cloned();
        cx.notify();
        result
    }

    fn commit(
        &mut self,
        next: OverlaySettings,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        next.validate().map_err(|e| SharedString::from(e.message))?;
        if next.click_through && !self.settings.click_through && !self.recovery_available {
            return Err("Click-through requires an available recovery shortcut.".into());
        }
        if let Some(native) = self.native {
            let styles = next.click_through != self.settings.click_through
                || next.always_on_top != self.settings.always_on_top;
            if styles {
                if let Err(error) = apply_styles(native, &next) {
                    // Put the previous styles back; never leave it unclickable.
                    if apply_styles(native, &self.settings).is_err() {
                        let _ = native.set_click_through(false);
                        self.settings.click_through = false;
                        self.warning = Some(
                            "Overlay settings could not be restored. Click-through was turned off."
                                .into(),
                        );
                    }
                    return Err(error.message.into());
                }
            }
            if next.capture_exclusion != self.settings.capture_exclusion {
                self.capture = apply_capture(native, next.capture_exclusion);
            }
        }
        overlay_settings::save(&self.dir, &next).map_err(|e| SharedString::from(e.message))?;
        self.settings = next;
        let _ = cx;
        Ok(())
    }

    /// Reapplies capture exclusion and reads back what Windows reports.
    pub fn recheck_capture(&mut self, apply: bool, cx: &mut Context<Self>) {
        if let Some(native) = self.native {
            self.capture = if apply {
                apply_capture(native, self.settings.capture_exclusion)
            } else {
                let excluded = native.capture_excluded();
                if excluded == self.settings.capture_exclusion {
                    CaptureStatus::of(Ok(()), excluded)
                } else {
                    CaptureStatus::of(
                        Err(PlatformError::new(
                            "CAPTURE_MISMATCH",
                            "Windows did not confirm the requested capture setting. Reapply it and test your capture mode.",
                        )),
                        self.settings.capture_exclusion,
                    )
                }
            };
        }
        cx.notify();
    }

    pub fn set_capture_test(&mut self, on: bool, cx: &mut Context<Self>) {
        self.capture_test = on;
        cx.notify();
    }

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    /// Shows or hides the overlay and remembers the choice.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.error = None;
        if let Some(native) = self.native {
            if visible {
                self.place(native);
                self.sync_window(cx);
                // Exclusion is confirmed before the window is ever shown.
                self.capture = apply_capture(native, self.settings.capture_exclusion);
            }
            if let Err(error) = native.set_visible(visible) {
                self.error = Some(error.message.into());
                cx.notify();
                return;
            }
        }
        if self.settings.visible != visible {
            let mut next = self.settings.clone();
            next.visible = visible;
            if let Err(error) = overlay_settings::save(&self.dir, &next) {
                self.error = Some(error.message.into());
            }
            self.settings = next;
        }
        cx.emit(OverlayEvent::VisibilityChanged(visible));
        cx.notify();
    }

    /// Which global shortcuts are registered, and 1.x's warning when one is
    /// not. Without the recovery shortcut click-through is turned off.
    pub fn set_shortcuts(
        &mut self,
        recovery: bool,
        toggle: bool,
        warning: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.recovery_available = recovery;
        self.toggle_available = toggle;
        self.shortcut_warning = warning;
        if !recovery && self.settings.click_through {
            let mut next = self.settings.clone();
            next.click_through = false;
            if let Some(native) = self.native {
                let _ = native.set_click_through(false);
            }
            let _ = overlay_settings::save(&self.dir, &next);
            self.settings = next;
        }
        cx.notify();
    }

    /// Restore interaction: click-through off and the overlay shown.
    pub fn restore_controls(&mut self, cx: &mut Context<Self>) {
        if self.settings.click_through {
            let _ = self.update(|s| s.click_through = false, cx);
            if self.settings.click_through {
                // Never leave the overlay unclickable.
                if let Some(native) = self.native {
                    let _ = native.set_click_through(false);
                }
                self.settings.click_through = false;
            }
        }
        self.set_visible(true, cx);
    }

    pub fn toggle_visible(&mut self, cx: &mut Context<Self>) {
        self.set_visible(!self.settings.visible, cx);
    }

    /// Back to the default position and size on the current monitor.
    pub fn reset_position(&mut self, cx: &mut Context<Self>) {
        let default = OverlaySettings::default();
        let areas: Vec<Bounds> = veil_platform::work_areas()
            .into_iter()
            .map(Bounds::from)
            .collect();
        let base = areas.first().copied().unwrap_or_default();
        let bounds = overlay_settings::visible_bounds(
            Bounds {
                x: base.x + default.x,
                y: base.y + default.y,
                ..default.bounds()
            },
            &areas,
        );
        let _ = self.update(|s| s.set_bounds(bounds), cx);
        if let Some(native) = self.native {
            let _ = native.set_bounds(bounds.into());
            self.sync_window(cx);
        }
    }

    /// Tells GPUI the native bounds changed. A bounds change made while the
    /// app is mid-update reaches GPUI's resize handler re-entrantly, where it
    /// is dropped: the renderer resizes but layout keeps the old viewport.
    fn sync_window(&self, cx: &mut Context<Self>) {
        if let Some(handle) = self.window {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| window.bounds_changed(cx));
            });
        }
    }

    /// Moves the saved bounds onto a visible monitor and applies them.
    fn place(&mut self, native: NativeWindow) {
        let areas: Vec<Bounds> = veil_platform::work_areas()
            .into_iter()
            .map(Bounds::from)
            .collect();
        let fitted = overlay_settings::visible_bounds(self.settings.bounds(), &areas);
        if fitted != self.settings.bounds() {
            self.settings.set_bounds(fitted);
            let _ = overlay_settings::save(&self.dir, &self.settings);
        }
        let _ = native.set_bounds(fitted.into());
    }

    /// Opens the overlay window, hidden, then shows it if it was visible
    /// last time (never on a quiet sign-in launch).
    pub fn open_window(this: &Entity<Self>, show: bool, cx: &mut App) -> Task<()> {
        // Establish the initial state before building the tray menu. Do not
        // overwrite a visibility command received while the window opens.
        if !show {
            this.update(cx, |o, _| o.settings.visible = false);
        }
        let overlay = this.clone();
        let Some(workspace) = this.read(cx).workspace.upgrade() else {
            return Task::ready(());
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(
                gpui::point(px(0.), px(0.)),
                gpui::size(px(MIN_SIZE.0 as f32), px(MIN_SIZE.1 as f32)),
            ))),
            titlebar: None,
            // A tool window without a sizing frame: Windows' own move/size
            // loop would leak its drag outline into captures.
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            show: false,
            // Input belongs to the Settings window while its sliders drive
            // this one. Don't throttle those previews as inactive animation.
            inactive_frame_interval: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let opening = {
            let overlay = overlay.clone();
            cx.open_window(options, move |window, cx| {
                let closing = overlay.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    closing.update(cx, |o, cx| o.set_visible(false, cx));
                    false
                });
                let view = cx.new(|cx| OverlayView::new(overlay, workspace, window, cx));
                cx.new(|cx| OverlayView::root(view, window, cx))
            })
        };
        cx.spawn(async move |cx| {
            let Ok(handle) = opening.await else {
                return;
            };
            let native = handle
                .update(cx, |_, window, _| NativeWindow::from_gpui(window))
                .ok()
                .flatten();
            overlay.update(cx, |o, cx| {
                o.window = Some(handle.into());
                cx.defer(crate::lifecycle::apply_icon_theme);
                o.native = native;
                if let Some(native) = native {
                    let _ = native.set_frameless();
                    let _ = native.set_tool_window(true);
                    if let Err(error) = apply_styles(native, &o.settings) {
                        o.settings.click_through = false;
                        let _ = native.set_click_through(false);
                        o.warning = Some(
                            format!(
                                "Some overlay settings could not be applied: {}",
                                error.message
                            )
                            .into(),
                        );
                    }
                    o.place(native);
                    o.sync_window(cx);
                    o.capture = apply_capture(native, o.settings.capture_exclusion);
                }
                if o.settings.visible {
                    o.set_visible(true, cx);
                }
                cx.notify();
            });
        })
    }

    /// Moves (no edge) or resizes the overlay with the mouse, then saves
    /// the new bounds.
    pub fn start_gesture(&mut self, edge: Option<Edge>, cx: &mut Context<Self>) {
        let Some(native) = self.native else {
            return;
        };
        if self.gesture.is_some() || !self.interactive() {
            return;
        }
        let scale = native.scale();
        let minimum = (
            (MIN_SIZE.0 as f32 * scale).ceil() as i32,
            (MIN_SIZE.1 as f32 * scale).ceil() as i32,
        );
        let run = cx
            .background_executor()
            .spawn(async move { native.run_gesture(edge, minimum) });
        self.gesture = Some(cx.spawn(async move |this, cx| {
            let result = run.await;
            let _ = this.update(cx, |o, cx| {
                o.gesture = None;
                if let Err(error) = result {
                    o.error = Some(error.message.into());
                }
                o.geometry_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Saves the window's bounds 500 ms after the last move or resize.
    pub fn geometry_changed(&mut self, cx: &mut Context<Self>) {
        self.save_geometry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |o, cx| {
                let Some(bounds) = o.native.and_then(|n| n.bounds().ok()) else {
                    return;
                };
                let bounds = Bounds::from(bounds);
                if bounds != o.settings.bounds() {
                    let _ = o.update(|s| s.set_bounds(bounds), cx);
                }
            });
        }));
    }

    /// Brings the overlay to the front so it can be typed into.
    pub fn focus(&self) {
        if let Some(native) = self.native {
            native.focus();
        }
    }

    pub fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }
}

/// Always-on-top and click-through (`apply` in 1.x).
fn apply_styles(native: NativeWindow, settings: &OverlaySettings) -> Result<(), PlatformError> {
    native.set_click_through(settings.click_through)?;
    native.set_topmost(settings.always_on_top)
}

fn apply_capture(native: NativeWindow, enabled: bool) -> CaptureStatus {
    CaptureStatus::of(native.set_capture_excluded(enabled).map(|_| ()), enabled)
}

/// The overlay's editor style, in the app theme.
pub fn editor_style(settings: &OverlaySettings, theme: &Theme) -> EditorStyle {
    // `EditorStyle::overlay` sizes and spaces the text; the colors follow
    // the app theme, as the 1.x overlay did.
    let overlay = EditorStyle::overlay(
        px(settings.font_size as f32),
        settings.text_opacity as f32,
        theme.accent,
    );
    let mut style = EditorStyle::document(theme.dark, theme.accent);
    style.font_size = overlay.font_size;
    style.line_height = overlay.line_height;
    style.text_opacity = overlay.text_opacity;
    style.padding = overlay.padding;
    style
}

/// A handle the pointer can grab: the header (move) or an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Move,
    Resize(Edge),
}

impl Handle {
    /// `hints` in OverlayWindow.tsx.
    fn hint(self) -> (&'static str, IconName) {
        use Edge::*;
        match self {
            Handle::Move => ("Move", IconName::Move),
            Handle::Resize(North | South) => ("Resize vertically", IconName::MoveVertical),
            Handle::Resize(East | West) => ("Resize horizontally", IconName::MoveHorizontal),
            Handle::Resize(NorthEast | SouthWest) => ("Resize diagonally", IconName::MoveDiagonal),
            Handle::Resize(NorthWest | SouthEast) => ("Resize diagonally", IconName::MoveDiagonal2),
        }
    }
}

/// The overlay window's root view.
pub struct OverlayView {
    overlay: Entity<Overlay>,
    workspace: WeakEntity<Workspace>,
    bound: Option<(TabId, Entity<Editor>)>,
    editor_observer: Option<Subscription>,
    /// The overlay keeps its own Rich/Markdown choice across documents.
    mode: EditorMode,
    hovered: Option<Handle>,
    menu: Option<Point<Pixels>>,
    menu_focus: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl OverlayView {
    /// The component root normally paints an opaque theme background. Only
    /// the overlay surface should paint a backdrop in this transparent window.
    pub fn root(view: Entity<Self>, window: &mut Window, cx: &mut Context<Root>) -> Root {
        Root::new(view, window, cx).bg(gpui::transparent_black())
    }

    pub fn new(
        overlay: Entity<Overlay>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.subscribe_in(
                &workspace,
                window,
                |this, _, event, window, cx| match event {
                    WorkspaceEvent::SelectedChanged(_) | WorkspaceEvent::TabsChanged => {
                        this.sync(window, cx)
                    }
                    WorkspaceEvent::PresenceChanged(id) => {
                        if this.tab() == Some(*id) {
                            this.sync_cursors(cx);
                        }
                    }
                    WorkspaceEvent::QuitResolved => {}
                },
            ),
            cx.observe_in(&overlay, window, |this, _, window, cx| {
                let overlay = this.overlay.read(cx);
                let settings = overlay.settings();
                if this.editor().is_some_and(|editor| {
                    let style = editor.read(cx).style();
                    style.font_size != px(settings.font_size as f32)
                        || style.text_opacity != settings.text_opacity as f32
                }) {
                    this.restyle(window, cx);
                }
                if !this.overlay.read(cx).interactive() {
                    this.hovered = None;
                    this.menu = None;
                }
                cx.notify();
            }),
            cx.observe_global_in::<Theme>(window, |this, window, cx| this.restyle(window, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.menu = None;
                    this.hovered = None;
                    cx.notify();
                }
            }),
        ];
        let mut view = Self {
            overlay,
            workspace: workspace.downgrade(),
            bound: None,
            editor_observer: None,
            mode: EditorMode::Rich,
            hovered: None,
            menu: None,
            menu_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        view.sync(window, cx);
        view
    }

    /// The tab the overlay shows.
    pub fn tab(&self) -> Option<TabId> {
        self.bound.as_ref().map(|(id, _)| *id)
    }

    pub fn editor(&self) -> Option<&Entity<Editor>> {
        self.bound.as_ref().map(|(_, editor)| editor)
    }

    /// The backdrop's alpha: the window opacity setting.
    pub fn background_opacity(&self, cx: &App) -> f32 {
        self.overlay.read(cx).settings().opacity as f32
    }

    /// Follows the selected tab: its own document, or the empty state.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            self.bound = None;
            return;
        };
        let selected = workspace
            .read(cx)
            .selected()
            .filter(|tab| tab.kind == TabKind::Document)
            .map(|tab| (tab.id, tab.doc.clone()));
        match selected {
            Some((id, _)) if self.tab() == Some(id) => {}
            Some((id, doc)) => {
                let style = editor_style(self.overlay.read(cx).settings(), cx.global::<Theme>());
                let mode = self.mode;
                let editor = cx.new(|cx| {
                    let mut editor = Editor::new(doc, style, window, cx);
                    editor.set_mode(mode, cx);
                    editor
                });
                self.editor_observer = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
                self.bound = Some((id, editor));
                self.sync_cursors(cx);
            }
            None => self.bound = None,
        }
        cx.notify();
    }

    fn sync_cursors(&mut self, cx: &mut Context<Self>) {
        let (Some(workspace), Some((id, editor))) = (self.workspace.upgrade(), &self.bound) else {
            return;
        };
        let cursors = workspace
            .read(cx)
            .tabs()
            .iter()
            .find(|t| t.id == *id)
            .map(|t| t.remote_cursors())
            .unwrap_or_default();
        editor.update(cx, |e, cx| e.set_remote_cursors(cursors, cx));
    }

    fn restyle(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let style = editor_style(self.overlay.read(cx).settings(), cx.global::<Theme>());
        if let Some((_, editor)) = &self.bound {
            if editor.read(cx).style() != &style {
                editor.update(cx, |e, cx| e.set_style(style, cx));
            }
        }
        cx.notify();
    }

    fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        self.mode = match self.mode {
            EditorMode::Rich => EditorMode::Markdown,
            EditorMode::Markdown => EditorMode::Rich,
        };
        let mode = self.mode;
        if let Some((_, editor)) = &self.bound {
            editor.update(cx, |e, cx| e.set_mode(mode, cx));
        }
        cx.notify();
    }

    fn grab(&mut self, handle: Handle, cx: &mut Context<Self>) {
        self.menu = None;
        let edge = match handle {
            Handle::Move => None,
            Handle::Resize(edge) => Some(edge),
        };
        self.overlay.update(cx, |o, cx| o.start_gesture(edge, cx));
    }

    fn hover(&mut self, handle: Handle, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.hovered = Some(handle);
        } else if self.hovered == Some(handle) {
            self.hovered = None;
        }
        cx.notify();
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.overlay.read(cx);
        let settings = overlay.settings().clone();
        let interactive = overlay.interactive();
        let excluded = settings.capture_exclusion;
        let recovery = overlay.recovery_available();
        let toggle_available = overlay.toggle_available();
        let capture_test = overlay.capture_test();
        let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
        let workspace = self.workspace.upgrade();
        let tab = self.tab();
        let info = workspace.as_ref().and_then(|w| {
            let w = w.read(cx);
            let tab = w.tabs().iter().find(|t| Some(t.id) == tab)?;
            Some((
                tab.doc.title().trim().to_owned(),
                w.connection(tab.id),
                tab.participants.clone(),
                w.tabs()
                    .iter()
                    .filter(|t| t.kind == TabKind::Document)
                    .map(|t| (t.id, t.doc.title().trim().to_owned(), t.display_dirty()))
                    .collect::<Vec<_>>(),
            ))
        });
        let title: SharedString = match &info {
            Some((title, ..)) if !title.is_empty() => title.clone().into(),
            Some(_) => "Untitled".into(),
            None => "Veil".into(),
        };
        let hint = if excluded && interactive {
            self.hovered.map(Handle::hint)
        } else {
            None
        };

        let mut left = div().flex().items_center().gap(px(8.)).min_w_0().when_some(
            info.as_ref(),
            |d, (_, connection, ..)| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .size(px(7.))
                        .rounded_full()
                        .bg(dot_color(*connection, theme)),
                )
            },
        );
        left = match &info {
            Some((_, _, _, tabs)) if tabs.len() > 1 && interactive => {
                let workspace = self.workspace.clone();
                let tabs = tabs.clone();
                let theme = theme.clone();
                left.child(
                    div()
                        .min_w_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("overlay-switcher")
                                .sized()
                                .ghost()
                                .label(title.clone())
                                .icon(icon(IconName::ChevronDown, 14., theme.fg_muted))
                                .tooltip(format!("Switch document, current: {title}"))
                                .dropdown_menu(move |mut menu, _, _| {
                                    for (id, name, dirty) in tabs.iter().cloned() {
                                        let workspace = workspace.clone();
                                        let label = if name.is_empty() {
                                            "Untitled".to_owned()
                                        } else {
                                            name
                                        };
                                        let label = if dirty {
                                            format!("{label} · Unsaved")
                                        } else {
                                            label
                                        };
                                        let mut item =
                                            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                                let _ =
                                                    workspace.update(cx, |w, cx| w.select(id, cx));
                                            });
                                        if Some(id) == tab {
                                            item = item
                                                .icon(gpui_component::Icon::new(IconName::Check));
                                        }
                                        menu = menu.item(item);
                                    }
                                    menu
                                }),
                        ),
                )
            }
            _ => left.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.clone()),
            ),
        };
        if settings.click_through {
            left = left.child(
                div()
                    .min_w_0()
                    .truncate()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(theme.fg_muted)
                    .when(recovery, |d| {
                        d.child(kbd(keybinds.recover_controls.clone(), theme))
                            .child("to edit")
                    })
                    .when(!recovery, |d| {
                        d.child("Click-through · restore from the tray")
                    }),
            );
        }

        let overlay_entity = self.overlay.clone();
        let right = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .children(hint.map(|(label, glyph)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme.border_strong)
                    .text_size(px(12.))
                    .text_color(theme.fg_muted)
                    .child(icon(glyph, 12., theme.fg_muted))
                    .child(label)
            }))
            .children(info.as_ref().and_then(|(_, connection, people, _)| {
                (*connection != Connection::Local && !capture_test)
                    .then(|| {
                        strip::render(
                            people,
                            tab_local_peer(&workspace, tab, cx),
                            theme,
                            interactive,
                        )
                    })
                    .flatten()
            }))
            .when(info.is_some() && !capture_test && interactive, |d| {
                let markdown = self.mode == EditorMode::Markdown;
                d.child(
                    icon_button(
                        "overlay-markdown",
                        IconName::FileCode,
                        if markdown {
                            "Show rich text"
                        } else {
                            "Show Markdown"
                        },
                        markdown,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mode(cx))),
                )
            })
            .when(!settings.click_through, |d| {
                let tooltip = if toggle_available {
                    format!("Hide overlay ({} to show again)", keybinds.toggle_overlay)
                } else {
                    "Hide overlay (use the tray to show again)".to_owned()
                };
                d.child(
                    icon_button("overlay-close", IconName::X, tooltip, false, theme).on_click(
                        move |_, _, cx| {
                            overlay_entity.update(cx, |o, cx| o.set_visible(false, cx));
                        },
                    ),
                )
            });

        div()
            .id("overlay-header")
            .debug_selector(|| "overlay-header".into())
            .flex_shrink_0()
            .h(px(34.))
            .pl(px(12.))
            .pr(px(4.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(13.))
            .text_color(theme.fg)
            .on_hover(
                cx.listener(|this, hovered: &bool, _, cx| this.hover(Handle::Move, *hovered, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.grab(Handle::Move, cx)),
            )
            .child(left)
            .child(right)
    }

    fn body(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.overlay.read(cx);
        let recover = cx
            .try_global::<Keybinds>()
            .map(|k| k.recover_controls.clone())
            .unwrap_or_else(|| Keybinds::default().recover_controls);
        let content = if overlay.capture_test() {
            capture_card().into_any_element()
        } else if let Some((_, editor)) = &self.bound {
            use crate::document::toolbar;
            use veil_platform::overlay_settings::Formatting;
            let controls = if overlay.interactive() {
                overlay.settings().formatting
            } else {
                Formatting::None
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .when(controls == Formatting::Toolbar, |d| {
                    d.child(toolbar::toolbar(editor, theme, window, cx, true))
                })
                .child(
                    div().flex_1().min_h_0().child(
                        editor
                            .clone()
                            .cached(gpui::StyleRefinement::default().size_full()),
                    ),
                )
                .when(controls == Formatting::Bubble, |d| {
                    d.children(toolbar::bubble(editor, theme, window, cx))
                })
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(20.))
                .py(px(16.))
                .text_size(px(15.))
                .text_color(theme.fg)
                .child("No document open.")
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.fg_muted)
                        .child(format!(
                            "Press {recover} to open Veil, then create or open a document."
                        )),
                )
                .into_any_element()
        };
        div()
            .id("overlay-document")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(content)
    }
}

fn tab_local_peer(workspace: &Option<Entity<Workspace>>, tab: Option<TabId>, cx: &App) -> u64 {
    workspace
        .as_ref()
        .and_then(|w| {
            w.read(cx)
                .tabs()
                .iter()
                .find(|t| Some(t.id) == tab)
                .map(|t| t.doc.peer_id())
        })
        .unwrap_or_default()
}

fn dot_color(connection: Connection, theme: &Theme) -> Hsla {
    match connection {
        Connection::Local => theme.fg_muted,
        Connection::Sharing | Connection::Connected => theme.success,
        Connection::Connecting => theme.warning,
        Connection::Disconnected => theme.danger,
    }
}

fn icon_button(
    id: &'static str,
    glyph: IconName,
    tooltip: impl Into<SharedString>,
    pressed: bool,
    theme: &Theme,
) -> Button {
    Button::new(id)
        .ghost()
        .icon(icon(
            glyph,
            16.,
            if pressed {
                theme.accent
            } else {
                theme.fg_muted
            },
        ))
        .tooltip(tooltip.into())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// The capture test card (`.capture-test-card`): deliberately loud, fixed
/// colors so it is unmistakable in a recording.
fn capture_card() -> impl IntoElement {
    div()
        .m(px(12.))
        .p(px(24.))
        .border(px(6.))
        .border_color(gpui::rgb(0x174faf))
        .bg(gpui::rgb(0xfff36c))
        .text_color(gpui::rgb(0x151515))
        .text_size(px(16.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(gpui::FontWeight::BOLD)
                .child("VEIL CAPTURE TEST"),
        )
        .child("This card is visible on your desktop.")
        .child("Check the recording or remote viewer for this card.")
        .child(
            div()
                .text_size(px(13.))
                .child("Local test card · no document changes"),
        )
}

/// The edge and corner grab areas.
fn resize_handles(cx: &mut Context<OverlayView>) -> Vec<gpui::AnyElement> {
    use Edge::*;
    const EDGE: f32 = 6.;
    const CORNER: f32 = 12.;
    [
        North, South, East, West, NorthEast, NorthWest, SouthEast, SouthWest,
    ]
    .into_iter()
    .map(|edge| {
        let handle = Handle::Resize(edge);
        let base = div()
            .id(SharedString::from(format!("overlay-resize-{edge:?}")))
            .absolute();
        let placed = match edge {
            North => base.top_0().left(px(CORNER)).right(px(CORNER)).h(px(EDGE)),
            South => base
                .bottom_0()
                .left(px(CORNER))
                .right(px(CORNER))
                .h(px(EDGE)),
            West => base.left_0().top(px(CORNER)).bottom(px(CORNER)).w(px(EDGE)),
            East => base
                .right_0()
                .top(px(CORNER))
                .bottom(px(CORNER))
                .w(px(EDGE)),
            NorthWest => base.top_0().left_0().size(px(CORNER)),
            NorthEast => base.top_0().right_0().size(px(CORNER)),
            SouthWest => base.bottom_0().left_0().size(px(CORNER)),
            SouthEast => base.bottom_0().right_0().size(px(CORNER)),
        };
        let cursor = match edge {
            North | South => gpui::CursorStyle::ResizeUpDown,
            East | West => gpui::CursorStyle::ResizeLeftRight,
            NorthWest | SouthEast => gpui::CursorStyle::ResizeUpLeftDownRight,
            NorthEast | SouthWest => gpui::CursorStyle::ResizeUpRightDownLeft,
        };
        placed
            .cursor(cursor)
            .on_hover(
                cx.listener(move |this, hovered: &bool, _, cx| this.hover(handle, *hovered, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.grab(handle, cx)
                }),
            )
            .into_any_element()
    })
    .collect()
}

impl Render for OverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let overlay = self.overlay.read(cx);
        let opacity = overlay.settings().opacity as f32;
        let click_through = overlay.settings().click_through;
        let interactive = overlay.interactive();
        let error = overlay
            .error()
            .cloned()
            .or_else(|| overlay.warning().cloned());
        let menu = self
            .menu
            .filter(|_| interactive)
            .map(|at| visibility_menu::render(at, &self.overlay, &theme, &self.menu_focus, cx));
        div()
            .id("overlay-surface")
            .debug_selector(|| "overlay-surface".into())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(12.))
            // The backdrop fades on its own so the document never inherits
            // the window opacity (`.overlay-surface::before`).
            .bg(theme.surface.opacity(opacity))
            .border_1()
            .border_color(theme.border_strong.opacity(opacity))
            .text_color(theme.fg)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if this.overlay.read(cx).interactive() {
                        window.focus(&this.menu_focus, cx);
                        this.menu = Some(event.position);
                        this.overlay.update(cx, |o, cx| o.dismiss_error(cx));
                        cx.notify();
                    }
                }),
            )
            .child(self.header(&theme, cx))
            .child(self.body(&theme, window, cx))
            .children(error.map(|message| {
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(13.))
                    .text_color(theme.danger)
                    .child(message)
            }))
            .when(!click_through, |d| d.children(resize_handles(cx)))
            .children(menu)
    }
}

impl OverlayView {
    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }
}
