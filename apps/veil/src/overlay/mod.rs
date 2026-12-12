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

use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, AnimationExt as _, AnyWindowHandle, App, Context, Entity, EventEmitter,
    Focusable, Global, Hsla, MouseButton, MouseDownEvent, SharedString, Subscription, Task,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    Root, Sizable as _,
};
use veil_editor::{Editor, EditorEvent, EditorMode, EditorStyle};
use veil_platform::{
    capture_support,
    overlay_settings::{self, Bounds, OverlaySettings, DEFAULTS_RESTORED, MIN_SIZE},
    CaptureSupport, Edge, NativeWindow, PlatformError,
};

use crate::{
    app::AppDirs,
    keybinds::Keybinds,
    motion,
    theme::Theme,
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
    window: Option<AnyWindowHandle>,
    native: Option<NativeWindow>,
    cloaked: bool,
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
            window: None,
            native: None,
            cloaked: false,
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
                // Leave confirmed protection untouched across visibility changes.
                let exclude = self.settings.capture_exclusion;
                if !exclude || !native.capture_excluded() {
                    self.capture = apply_capture(native, exclude);
                    if exclude && self.capture.status == "error" {
                        self.error = Some(self.capture.message.clone());
                        cx.notify();
                        return;
                    }
                }
            }
            // Only undo our own cloak, including when settings changed while hidden.
            let result = if self.cloaked {
                if visible {
                    native
                        .set_overlay_cloaked(false)
                        .map(|()| self.cloaked = false)
                } else {
                    Ok(())
                }
            } else if !visible && native.is_visible() && native.capture_excluded() {
                // Preserve the composed surface instead of hiding the protected HWND.
                native
                    .set_overlay_cloaked(true)
                    .map(|()| self.cloaked = true)
                    .or_else(|_| native.set_visible(false))
            } else {
                native.set_visible(visible)
            };
            if let Err(error) = result {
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
        self.apply_bounds_in(
            Bounds {
                x: base.x + default.x,
                y: base.y + default.y,
                ..default.bounds()
            },
            &areas,
            cx,
        );
    }

    fn minimum_size(&self) -> (u32, u32) {
        let scale = self.native.map_or(1., |native| native.scale());
        (
            (MIN_SIZE.0 as f32 * scale).ceil() as u32,
            (MIN_SIZE.1 as f32 * scale).ceil() as u32,
        )
    }

    fn resize(&mut self, width: Option<u32>, height: Option<u32>, cx: &mut Context<Self>) {
        let mut bounds = self.settings.bounds();
        let minimum = self.minimum_size();
        if let Some(width) = width {
            bounds.width = width.max(minimum.0).min(4096);
        }
        if let Some(height) = height {
            bounds.height = height.max(minimum.1).min(4096);
        }
        let areas: Vec<_> = veil_platform::work_areas()
            .into_iter()
            .map(Bounds::from)
            .collect();
        self.apply_bounds_in(bounds, &areas, cx);
    }

    fn apply_bounds_in(&mut self, bounds: Bounds, areas: &[Bounds], cx: &mut Context<Self>) {
        let bounds = overlay_settings::visible_bounds(bounds, areas);
        let previous = self.settings.bounds();
        if let Some(native) = self.native {
            if let Err(error) = native.set_bounds(bounds.into()) {
                self.error = Some(error.message.into());
                cx.notify();
                return;
            }
            self.sync_window(cx);
        }
        if self.update(|s| s.set_bounds(bounds), cx).is_err() {
            if let Some(native) = self.native {
                let _ = native.set_bounds(previous.into());
            }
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
        let (width, height) = self.minimum_size();
        let minimum = (width as i32, height as i32);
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
    // The top strip supplies the space above the text.
    style.padding.top = px(4.);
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

/// Leave a resize band's worth of space above and below the header buttons.
const HEADER_BUTTON_SIZE: f32 = 20.;
const STRIP_HEIGHT: f32 = HEADER_BUTTON_SIZE + 2. * EDGE;
/// The edge and corner resize zones (`resize_handles`): the header's
/// controls stay clear of them so a press never resizes by surprise.
const EDGE: f32 = 6.;
const CORNER: f32 = 12.;

/// The overlay window's root view.
pub struct OverlayView {
    overlay: Entity<Overlay>,
    workspace: WeakEntity<Workspace>,
    bound: Option<(TabId, Entity<Editor>)>,
    editor_observer: Option<Subscription>,
    selection_menu: Option<(Entity<PopupMenu>, Subscription)>,
    /// Keeps the overlay's caret and the main editor's in step.
    selection_links: Vec<Subscription>,
    /// The overlay keeps its own Rich/Markdown choice across documents.
    mode: EditorMode,
    hovered: Option<Handle>,
    /// The pointer is on the top strip.
    strip_hovered: bool,
    /// The pointer is over the overlay.
    surface_hovered: bool,
    /// Header menus and popovers now open.
    open_menus: u8,
    _subscriptions: Vec<Subscription>,
}

/// Leave room for the formatting submenu when a small adjustment suffices.
/// For selections near the right edge, keep the menu at the selection and
/// let GPUI open children on the left using their actual measured bounds.
fn selection_menu_x(head: gpui::Pixels, width: gpui::Pixels) -> gpui::Pixels {
    // Budget 240 logical pixels per column including gap and edge padding.
    let latest = width - px(2. * 240.);
    if latest >= px(8.) && head > latest && head - latest <= px(64.) {
        latest
    } else {
        head
    }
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
        let overlay_window = window.window_handle();
        let subscriptions = vec![
            // Bound actions such as Ctrl+A are consumed before key-down
            // listeners run. Observe them after the editor handles them.
            cx.observe_keystrokes(move |this, event, window, cx| {
                if window.window_handle() == overlay_window {
                    this.selection_key(event, window, cx);
                }
            }),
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
                    WorkspaceEvent::RevealMatch { tab, range, mode } => {
                        if this.tab() == Some(*tab) {
                            if let Some(editor) = this.editor().cloned() {
                                if editor.read(cx).mode() == *mode {
                                    editor.update(cx, |e, cx| e.reveal(range.clone(), cx));
                                }
                            }
                        }
                    }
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
                if !this.selection_menu_enabled(cx) {
                    this.selection_menu = None;
                }
                if !this.overlay.read(cx).interactive() {
                    this.presence(&EditorEvent::Blurred, window, cx);
                    this.hovered = None;
                    // Its menus close with the header; their close
                    // callbacks may never run.
                    this.strip_hovered = false;
                    this.open_menus = 0;
                }
                cx.notify();
            }),
            cx.observe_global_in::<Theme>(window, |this, window, cx| this.restyle(window, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                this.presence(&EditorEvent::Focused, window, cx);
                if !window.is_window_active() {
                    this.selection_menu = None;
                    this.hovered = None;
                    this.open_menus = 0;
                    cx.notify();
                }
            }),
        ];
        let mut view = Self {
            overlay,
            workspace: workspace.downgrade(),
            bound: None,
            editor_observer: None,
            selection_menu: None,
            selection_links: Vec::new(),
            mode: EditorMode::Rich,
            hovered: None,
            strip_hovered: false,
            surface_hovered: false,
            open_menus: 0,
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
                self.selection_menu = None;
                self.editor_observer = Some(cx.observe(&editor, |this, editor, cx| {
                    if this.selection_menu.is_some() && editor.read(cx).selection().is_caret() {
                        this.selection_menu = None;
                    }
                    cx.notify();
                }));
                let main = workspace
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| t.editor.clone());
                self.selection_links = main
                    .map(|main| {
                        mirror_selection(&main, &editor.downgrade(), cx);
                        vec![
                            link_selection(&main, &editor, cx),
                            link_selection(&editor, &main, cx),
                        ]
                    })
                    .unwrap_or_default();
                self.selection_links.push(cx.subscribe_in(
                    &editor,
                    window,
                    |this, _, event: &EditorEvent, window, cx| {
                        this.presence(event, window, cx);
                    },
                ));
                self.bound = Some((id, editor));
                self.sync_cursors(cx);
            }
            None => {
                self.bound = None;
                self.selection_menu = None;
                self.selection_links.clear();
            }
        }
        cx.notify();
    }

    fn presence(&self, event: &EditorEvent, window: &Window, cx: &mut Context<Self>) {
        let Some((id, editor)) = &self.bound else {
            return;
        };
        let active = self.overlay.read(cx).interactive()
            && window.is_window_active()
            && editor.focus_handle(cx).is_focused(window);
        let _ = self.workspace.update(cx, |w, cx| {
            w.on_editor_event(*id, editor, event, active, cx)
        });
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
        self.selection_menu = None;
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

    /// Whether the header shows: the pointer is over the overlay, or one of
    /// the header's menus is open (it must outlive the pointer leaving).
    fn header_visible(&self, cx: &App) -> bool {
        self.overlay.read(cx).interactive()
            && (self.surface_hovered || self.strip_hovered || self.open_menus > 0)
    }

    fn menu_open_changed(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_menus = self.open_menus.saturating_add(1);
        } else {
            self.open_menus = self.open_menus.saturating_sub(1);
        }
        cx.notify();
    }

    fn strip_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.strip_hovered = hovered;
        self.hover(Handle::Move, hovered, cx);
    }

    /// The thin strip above the text that holds the header while the pointer
    /// is over the overlay. The header lives inside the strip, so it never
    /// covers text; pressing an empty part of it moves the overlay.
    fn top_strip(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let interactive = self.overlay.read(cx).interactive();
        let visible = self.header_visible(cx);
        div()
            .id("overlay-strip")
            .debug_selector(|| "overlay-strip".into())
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(STRIP_HEIGHT))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.strip_hover(*hovered, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.grab(Handle::Move, cx)),
            )
            .when(interactive, |d| {
                d.child(self.header(visible, theme, window, cx))
                    // While the header is hidden its buttons must not take a
                    // press: this cover takes hover and drag instead.
                    .when(!visible, |d| {
                        d.child(
                            div()
                                .id("overlay-strip-cover")
                                .absolute()
                                .inset_0()
                                .occlude()
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.strip_hover(*hovered, cx)
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.grab(Handle::Move, cx)
                                    }),
                                ),
                        )
                    })
            })
    }

    fn header(
        &self,
        visible: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let overlay = self.overlay.read(cx);
        let toggle_available = overlay.toggle_available();
        let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
        let workspace = self.workspace.upgrade();
        let tab = self.tab();
        let narrow = window.viewport_size().width < px(300.);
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
        let view = cx.entity().downgrade();
        let on_open = move |open: &bool, _: &mut Window, cx: &mut App| {
            let open = *open;
            let _ = view.update(cx, |this, cx| this.menu_open_changed(open, cx));
        };

        let mut left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .children(info.as_ref().map(|(_, connection, ..)| {
                div()
                    .flex_shrink_0()
                    .size(px(6.))
                    .rounded_full()
                    .bg(dot_color(*connection, theme))
            }));
        left = match &info {
            Some((_, _, _, tabs)) if tabs.len() > 1 => {
                let workspace = self.workspace.clone();
                let tabs = tabs.clone();
                let theme = theme.clone();
                left.child(
                    div()
                        .flex()
                        .min_w_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("overlay-switcher")
                                .ghost()
                                .xsmall()
                                .max_w_full()
                                .label(title.clone())
                                .icon(icon(IconName::ChevronDown, 12., theme.fg_muted))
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
                                })
                                .on_open_change(on_open.clone()),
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

        let people = info.as_ref().and_then(|(_, connection, people, _)| {
            (*connection != Connection::Local && !narrow)
                .then(|| {
                    strip::render(
                        people,
                        tab_local_peer(&workspace, tab, cx),
                        theme,
                        true,
                        on_open.clone(),
                    )
                })
                .flatten()
        });
        let markdown = self.mode == EditorMode::Markdown;
        let has_doc = info.is_some();
        let more_view = cx.entity().downgrade();
        let hide_overlay = self.overlay.clone();
        let more = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                header_button("overlay-more", IconName::Ellipsis, "More", theme)
                    .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                        let view = more_view.clone();
                        let hide = hide_overlay.clone();
                        let menu = if has_doc {
                            menu.item(
                                PopupMenuItem::new(if markdown {
                                    "Show rich text"
                                } else {
                                    "Show Markdown"
                                })
                                .icon(gpui_component::Icon::new(IconName::FileCode))
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.toggle_mode(cx));
                                }),
                            )
                            .separator()
                        } else {
                            menu
                        };
                        menu.item(
                            PopupMenuItem::new("Hide overlay")
                                .icon(gpui_component::Icon::new(IconName::EyeOff))
                                .on_click(move |_, _, cx| {
                                    hide.update(cx, |o, cx| o.set_visible(false, cx));
                                }),
                        )
                    })
                    .on_open_change(on_open.clone()),
            );
        let close_tooltip = if toggle_available {
            format!("Hide overlay ({} to show again)", keybinds.toggle_overlay)
        } else {
            "Hide overlay (use the tray to show again)".to_owned()
        };
        let close_overlay = self.overlay.clone();
        let close = header_button("overlay-close", IconName::X, close_tooltip, theme)
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                close_overlay.update(cx, |o, cx| o.set_visible(false, cx));
            });

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .gap(px(4.))
            // Below the top resize band and inside the corner zones.
            .pt(px(EDGE))
            .pb(px(EDGE - 1.)) // The bottom divider occupies the last pixel.
            .pl(px(CORNER))
            .pr(px(CORNER))
            .bg(theme.surface_raised)
            // The card clips to a rectangle, so round the header's own top
            // corners to stay inside the card's.
            .rounded_t(px(12.))
            .border_b_1()
            .border_color(theme.fg.opacity(0.08))
            .text_size(px(12.))
            .text_color(theme.fg)
            .when(visible, |d| d.debug_selector(|| "overlay-header".into()))
            .child(left)
            .children(people)
            .child(more)
            .child(close)
            .with_spring(
                "overlay-header-fade",
                motion::toward(visible),
                |d, shown: f32| d.opacity(shown).top(px(-4. * (1. - shown))),
            )
    }

    fn selection_menu_enabled(&self, cx: &App) -> bool {
        let o = self.overlay.read(cx);
        o.interactive()
            && o.settings().formatting != veil_platform::overlay_settings::Formatting::None
    }

    /// Build the same menu as a right click, but leave keyboard focus on the
    /// editor so typing or a shortcut can still replace or format the range.
    fn show_selection_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor() else { return };
        if !self.selection_menu_enabled(cx)
            || editor.read(cx).selection().is_caret()
            || !editor.focus_handle(cx).is_focused(window)
        {
            return;
        }
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            crate::document::context_menu::build(menu, Some(editor), window, cx)
        });
        let dismiss = cx.subscribe(&menu, |this, _, _: &gpui::DismissEvent, cx| {
            this.selection_menu = None;
            cx.notify();
        });
        self.selection_menu = Some((menu, dismiss));
        cx.notify();
    }

    fn selection_key(
        &mut self,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if self.selection_menu.take().is_some() {
            cx.notify();
        }
        if (key.modifiers.control && key.key == "a")
            || (key.modifiers.shift
                && matches!(
                    key.key.as_str(),
                    "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
                ))
        {
            self.show_selection_menu(window, cx);
        }
    }

    fn body(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recover = cx
            .try_global::<Keybinds>()
            .map(|k| k.recover_controls.clone())
            .unwrap_or_else(|| Keybinds::default().recover_controls);
        let content = if let Some((_, editor)) = &self.bound {
            div()
                .size_full()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.show_selection_menu(window, cx);
                    }),
                )
                .child(
                    editor
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
                .when_some(self.selection_menu.as_ref(), |d, (menu, _)| {
                    let e = editor.read(cx);
                    let head = e.window_point_for_offset(e.selection().head);
                    let below = head.y < window.viewport_size().height / 2.;
                    let y = if below {
                        head.y + e.style().font_size * 1.6
                    } else {
                        head.y - px(6.)
                    };
                    d.child(gpui::deferred(
                        gpui::anchored()
                            .position(gpui::point(
                                selection_menu_x(head.x, window.viewport_size().width),
                                y,
                            ))
                            .anchor(if below {
                                gpui::Anchor::TopLeft
                            } else {
                                gpui::Anchor::BottomLeft
                            })
                            .snap_to_window_with_margin(px(8.))
                            .child(menu.clone()),
                    ))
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

fn header_button(
    id: &'static str,
    glyph: IconName,
    tooltip: impl Into<SharedString>,
    theme: &Theme,
) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .size(px(HEADER_BUTTON_SIZE))
        .rounded(px(6.))
        .icon(icon(glyph, 14., theme.fg_muted))
        .tooltip(tooltip.into())
}

/// Keeps the pointer the default arrow over the whole window: a pointer that
/// changes shape over empty-looking screen would give a capture-excluded
/// overlay away. A window-level cursor beats every element's own (buttons,
/// menus, resize edges).
fn arrow_cursor() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        |_, _, window, _| window.set_window_cursor_style(gpui::CursorStyle::Arrow),
    )
    .absolute()
    .size_0()
}

/// Copies `from`'s caret and selection to `to` whenever `from`'s changes.
fn link_selection(
    from: &Entity<Editor>,
    to: &Entity<Editor>,
    cx: &mut Context<OverlayView>,
) -> Subscription {
    let to = to.downgrade();
    cx.subscribe(from, move |_, from, event: &EditorEvent, cx| {
        if matches!(event, EditorEvent::SelectionChanged) {
            mirror_selection(&from, &to, cx);
        }
    })
}

/// Both windows show one document, so they show one caret; the copy jumps
/// rather than glides, so only the window you type in animates. Only in rich
/// text on both sides: each Markdown view has offsets of its own. Selecting
/// an equal selection emits nothing, so the two links never loop.
fn mirror_selection(from: &Entity<Editor>, to: &gpui::WeakEntity<Editor>, cx: &mut App) {
    let (selection, mode) = {
        let from = from.read(cx);
        (from.selection(), from.mode())
    };
    if mode != EditorMode::Rich {
        return;
    }
    let _ = to.update(cx, |to, cx| {
        if to.mode() == EditorMode::Rich && to.selection() != selection {
            to.select_snapped(selection, cx);
        }
    });
}

/// The edge and corner grab areas.
fn resize_handles(excluded: bool, cx: &mut Context<OverlayView>) -> Vec<gpui::AnyElement> {
    use Edge::*;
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
            .when(!excluded, |d| d.cursor(cursor))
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
        let excluded = overlay.settings().capture_exclusion;
        let interactive = overlay.interactive();
        let recovery = overlay.recovery_available();
        let error = overlay
            .error()
            .cloned()
            .or_else(|| overlay.warning().cloned());
        let menu_overlay = self.overlay.clone();
        let menu_editor = self.editor().cloned();
        let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
        // The Move / Resize hints stand in for the cursor shapes that
        // exclusion turns off.
        let hint = self
            .hovered
            .filter(|_| excluded && interactive)
            .map(Handle::hint);
        let hovered = self.surface_hovered && interactive;
        let edge_theme = theme.clone();
        // The edge is drawn at full strength whatever the background
        // opacity, so you can always see where the clickable card ends.
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(px(12.))
            .border_1()
            .when(click_through, |d| d.border_dashed())
            .with_spring(
                "overlay-edge",
                motion::toward(hovered),
                move |d, amount: f32| d.border_color(edge_theme.fg.opacity(0.18 + 0.16 * amount)),
            );
        let chip = |theme: &Theme| {
            div()
                .absolute()
                .bottom(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .bg(theme.surface_raised.opacity(0.92))
                .border_1()
                .border_color(theme.fg.opacity(0.12))
                .text_size(px(11.))
                .text_color(theme.fg_muted)
        };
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
            .text_color(theme.fg)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.surface_hovered = *hovered;
                cx.notify();
            }))
            .child(self.top_strip(&theme, window, cx))
            .child(self.body(&theme, window, cx))
            .children(error.map(|message| {
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(13.))
                    .text_color(theme.danger)
                    .child(message)
            }))
            .children(hint.map(|(label, glyph)| {
                chip(&theme)
                    .left(px(8.))
                    .child(icon(glyph, 12., theme.fg_muted))
                    .child(label)
            }))
            .when(click_through, |d| {
                d.child(
                    chip(&theme)
                        .debug_selector(|| "overlay-unlock-chip".into())
                        .right(px(8.))
                        .when(recovery, |d| {
                            d.child(kbd(keybinds.recover_controls.clone(), &theme))
                                .child("to edit")
                        })
                        .when(!recovery, |d| d.child("Restore from the tray")),
                )
            })
            .child(edge)
            .when(!click_through, |d| d.children(resize_handles(excluded, cx)))
            .when(excluded, |d| d.child(arrow_cursor()))
            // Drawn inside this window, so it shares its capture exclusion.
            .context_menu(move |menu, window, cx| {
                if !menu_overlay.read(cx).interactive() {
                    return menu;
                }
                menu_overlay.update(cx, |o, cx| o.dismiss_error(cx));
                crate::document::context_menu::build(menu, menu_editor.as_ref(), window, cx)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{px, selection_menu_x};

    #[test]
    fn selection_menu_leaves_room_for_submenus_without_drifting_from_text() {
        let width = px(853.);
        assert_eq!(selection_menu_x(px(410.), width), px(373.));
        assert_eq!(selection_menu_x(px(100.), width), px(100.));
        assert_eq!(selection_menu_x(px(740.), width), px(740.));
        assert_eq!(selection_menu_x(px(100.), px(400.)), px(100.));
    }
}
