//! The Settings dialog (`dialogs/SettingsDialog.tsx`, `SettingRow.tsx`,
//! `HostingChoice.tsx`, `KeybindSettings.tsx` and `Updates.tsx`).

mod keybinds;
mod updates;

use gpui::{
    div, prelude::FluentBuilder, px, AnimationExt as _, AnyElement, App, AppContext, Context,
    Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
    Disableable, Sizable,
};

use crate::{
    app::{self, Prefs},
    hosting::Hosting,
    motion,
    prefs::{normalize_accent, ThemeChoice},
    theme::{self, Theme},
    ui::ButtonExt as _,
    ui::{icon, IconName},
    workspace::Workspace,
};

/// `SELF_HOSTING_URL` in capacity.ts.
const SELF_HOSTING_URL: &str = "https://github.com/ahmad-fatayerji/veil-server";
const VEIL_BLUE: &str = "#0f62d6";
/// `windowsColors` in packages/ui/src/appearance.ts.
const WINDOWS_COLORS: [&str; 48] = [
    "#ffb900", "#ff8c00", "#f7630c", "#ca5010", "#da3b01", "#ef6950", "#d13438", "#ff4343",
    "#e74856", "#e81123", "#ea005e", "#c30052", "#e3008c", "#bf0077", "#c239b3", "#9a0089",
    "#0078d4", "#0063b1", "#8e8cd8", "#6b69d6", "#8764b8", "#744da9", "#b146c2", "#881798",
    "#0099bc", "#2d7d9a", "#00b7c3", "#038387", "#00b294", "#018574", "#00cc6a", "#10893e",
    "#7a7574", "#5d5a58", "#68768a", "#515c6b", "#567c73", "#486860", "#498205", "#107c10",
    "#767676", "#4c4a48", "#69797e", "#4a5459", "#647c64", "#525e54", "#847545", "#7e735f",
];
const PUBLIC_LIMITS: [&str; 5] = [
    "Up to 5 guests per document",
    "Up to 3 active sessions per IP address",
    "Up to 6 session creation attempts per minute per IP address",
    "Limited relay for strict networks",
    "No uptime guarantee",
];
const NAME_MAX: usize = 40;
const BAD_ACCENT: &str = "Enter a color like #0f62d6.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Sharing,
    Overlay,
    Keybinds,
    Updates,
}

impl Section {
    const ALL: [(Section, &'static str, IconName); 5] = [
        (Section::General, "General", IconName::Monitor),
        (Section::Sharing, "Sharing", IconName::Share2),
        (Section::Overlay, "Overlay", IconName::PictureInPicture2),
        (Section::Keybinds, "Keybinds", IconName::Keyboard),
        (Section::Updates, "About & updates", IconName::Info),
    ];
}

/// `HostingMode` in HostingChoice.tsx.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostingMode {
    Public,
    Custom,
}

/// `HostingForm`; the credential lives only in its masked input, and only
/// until it is saved or Settings closes.
pub struct HostingState {
    pub server: Entity<InputState>,
    pub credential: Entity<InputState>,
    mode: HostingMode,
    saved_server: String,
    saved_public: bool,
    official: String,
    status: SharedString,
    testing: bool,
    saving: bool,
}

pub struct SettingsView {
    pub(crate) share_setup: bool,
    workspace: WeakEntity<Workspace>,
    section: Section,
    name: Entity<InputState>,
    custom_accent: Entity<InputState>,
    accent_error: Option<&'static str>,
    startup: Result<bool, veil_platform::PlatformError>,
    startup_error: Option<String>,
    colors_open: bool,
    pub hosting: HostingState,
    keys: keybinds::KeybindState,
    overlay: crate::overlay::controls::ControlsState,
    scroll: motion::SmoothScroll,
    _subscriptions: Vec<Subscription>,
}

fn same_server(a: &str, b: &str) -> bool {
    a.trim_end_matches('/')
        .eq_ignore_ascii_case(b.trim_end_matches('/'))
}

impl SettingsView {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = cx.global::<Prefs>().0.clone();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. Alex")
                .default_value(prefs.display_name.clone().unwrap_or_default())
        });
        let color = prefs
            .accent
            .as_deref()
            .filter(|s| s.starts_with('#'))
            .unwrap_or(VEIL_BLUE);
        let custom_accent = cx.new(|cx| InputState::new(window, cx).placeholder(color.to_owned()));
        let saved = cx.global::<Hosting>().0.load();
        // Until another server is saved, sharing setup suggests the public servers.
        let public = saved.server.is_empty()
            || (same_server(&saved.server, &saved.official) && !saved.credential);
        let server_value = if saved.server.is_empty() {
            saved.official.clone()
        } else {
            saved.server.clone()
        };
        let server = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://signal.example.com")
                .default_value(server_value)
        });
        let credential = cx.new(|cx| InputState::new(window, cx).masked(true));
        let keys = keybinds::KeybindState::new(cx);
        // Recording stops when the rebind control loses focus (`onBlur`).
        let blur = cx.on_blur(&keys.focus, window, |s, _, cx| {
            s.keys.recording = None;
            cx.notify();
        });
        let subscriptions = vec![
            blur,
            cx.subscribe_in(&name, window, |this, input, event, window, cx| {
                if let InputEvent::Change = event {
                    let value = input.read(cx).value();
                    let next: String = value.chars().take(NAME_MAX).collect();
                    if next != value.as_ref() {
                        input.update(cx, |i, cx| i.set_value(next.clone(), window, cx));
                    }
                    this.update_prefs(cx, |p| {
                        p.display_name = (!next.is_empty()).then_some(next);
                    });
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &custom_accent,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let value = input.read(cx).value().trim().to_owned();
                        let _ = this.set_accent(&value, window, cx);
                    }
                    InputEvent::Change => {
                        this.accent_error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            // Save and Test enable as soon as there is a server address.
            cx.observe(&server, |_, _, cx| cx.notify()),
            cx.subscribe(&server, |this, _, event, cx| {
                if let InputEvent::Change = event {
                    this.hosting.status = SharedString::default();
                    cx.notify();
                }
            }),
            cx.subscribe(&credential, |this, _, event, cx| {
                if let InputEvent::Change = event {
                    this.hosting.status = SharedString::default();
                    cx.notify();
                }
            }),
        ];
        let overlay = crate::overlay::controls::ControlsState::new(window, cx);
        Self {
            workspace,
            section,
            share_setup: false,
            name,
            custom_accent,
            accent_error: None,
            startup: veil_platform::startup::status(),
            startup_error: None,
            colors_open: false,
            keys,
            overlay,
            hosting: HostingState {
                server,
                credential,
                mode: if public {
                    HostingMode::Public
                } else {
                    HostingMode::Custom
                },
                saved_public: !saved.server.is_empty() && public,
                saved_server: saved.server,
                official: saved.official,
                status: SharedString::default(),
                testing: false,
                saving: false,
            },
            scroll: motion::SmoothScroll::default(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn overlay_controls(&self) -> &crate::overlay::controls::ControlsState {
        &self.overlay
    }

    pub(crate) fn overlay_controls_mut(&mut self) -> &mut crate::overlay::controls::ControlsState {
        &mut self.overlay
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section == Section::Overlay && section != self.section {
            self.overlay.finish_drag(cx);
        }
        if section == Section::General {
            self.startup = veil_platform::startup::status();
            self.startup_error = None;
        }
        if section != self.section {
            // Each section opens at its top.
            self.scroll.reset();
        }
        self.section = section;
        self.keys.recording = None;
        cx.notify();
    }

    fn update_prefs(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::prefs::AppPrefs),
    ) {
        if let Err(error) = app::update_prefs(cx, f) {
            self.notify_workspace(cx, |w, cx| w.fail(error, cx));
        }
    }

    fn notify_workspace(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Workspace, &mut Context<Workspace>),
    ) {
        let _ = self.workspace.update(cx, f);
    }

    // Appearance ----------------------------------------------------------

    pub fn set_theme(&mut self, choice: ThemeChoice, cx: &mut Context<Self>) {
        self.update_prefs(cx, |p| p.theme = choice);
        cx.notify();
    }

    /// `veil`, `windows` or `#rrggbb`; anything else is refused unchanged.
    pub fn set_accent(
        &mut self,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let Some(accent) = normalize_accent(value) else {
            self.accent_error = Some(BAD_ACCENT);
            cx.notify();
            return Err(BAD_ACCENT);
        };
        self.accent_error = None;
        self.custom_accent.update(cx, |i, cx| {
            let color = if accent.starts_with('#') {
                &accent
            } else {
                VEIL_BLUE
            };
            i.set_placeholder(color.to_owned(), window, cx);
            i.set_value("", window, cx);
        });
        self.update_prefs(cx, |p| p.accent = Some(accent));
        cx.notify();
        Ok(())
    }

    // Hosting -------------------------------------------------------------

    pub fn hosting_mode(&self) -> HostingMode {
        self.hosting.mode
    }

    pub fn hosting_status(&self) -> &str {
        &self.hosting.status
    }

    pub fn saved_server(&self) -> &str {
        &self.hosting.saved_server
    }

    pub(crate) fn busy(&self) -> bool {
        self.hosting.testing || self.hosting.saving
    }

    /// `changeHostingMode`: returning to another server restores the saved one.
    pub fn set_hosting_mode(
        &mut self,
        mode: HostingMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = &mut self.hosting;
        h.mode = mode;
        let server = match mode {
            HostingMode::Public => h.official.clone(),
            HostingMode::Custom if h.saved_public => String::new(),
            HostingMode::Custom => h.saved_server.clone(),
        };
        h.status = SharedString::default();
        self.hosting
            .server
            .update(cx, |i, cx| i.set_value(server, window, cx));
        self.clear_credential(window, cx);
        if mode == HostingMode::Custom {
            self.hosting.server.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    fn clear_credential(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hosting
            .credential
            .update(cx, |i, cx| i.set_value("", window, cx));
    }

    fn credential(&self, cx: &App) -> Option<String> {
        let value = self.hosting.credential.read(cx).value();
        (!value.is_empty()).then(|| value.to_string())
    }

    pub(crate) fn target_server(&self, cx: &App) -> String {
        match self.hosting.mode {
            HostingMode::Public => self.hosting.official.clone(),
            HostingMode::Custom => self.hosting.server.read(cx).value().trim().to_owned(),
        }
    }

    pub fn test_hosting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.hosting.testing = true;
        self.hosting.status = "Testing connection...".into();
        let test = cx
            .global::<Hosting>()
            .0
            .test(self.target_server(cx), self.credential(cx));
        let public = self.hosting.mode == HostingMode::Public;
        cx.spawn_in(window, async move |this, cx| {
            let result = test.await;
            let _ = this.update(cx, |s, cx| {
                s.hosting.testing = false;
                s.hosting.status = match result {
                    Ok(()) if public => {
                        "Connection successful. Public hosting is available.".into()
                    }
                    Ok(()) => "Connection successful. Host credential accepted.".into(),
                    Err(error) => error.into(),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `saveServer`, then the saved notice.
    pub fn save_hosting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.target_server(cx).is_empty() {
            return;
        }
        self.hosting.saving = true;
        self.hosting.status = "Checking settings before saving...".into();
        let backend = cx.global::<Hosting>().0.clone();
        let public = self.hosting.mode == HostingMode::Public;
        let server = self.target_server(cx);
        let credential = if public { None } else { self.credential(cx) };
        let official = self.hosting.official.clone();
        cx.spawn_in(window, async move |this, cx| {
            // Public mode never uses a credential saved earlier for the same address.
            let result = async {
                if public {
                    backend.forget(official).await?;
                }
                backend.configure(server, credential).await
            }
            .await;
            let _ = this.update_in(cx, |s, window, cx| {
                s.hosting.saving = false;
                match result {
                    Ok(saved) => {
                        s.hosting.status = SharedString::default();
                        s.hosting
                            .server
                            .update(cx, |i, cx| i.set_value(saved.clone(), window, cx));
                        s.hosting.saved_server = saved;
                        s.hosting.saved_public = public;
                        s.clear_credential(window, cx);
                        let _ = s.workspace.update(cx, |w, cx| {
                            if s.share_setup {
                                w.hosting_saved(window, cx);
                            } else {
                                w.show_notice("Hosting settings saved on this device.", cx);
                            }
                        });
                    }
                    Err(error) => s.hosting.status = error.into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn forget_credential(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.hosting.saved_server.is_empty() {
            return;
        }
        let forget = cx
            .global::<Hosting>()
            .0
            .forget(self.hosting.saved_server.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = forget.await;
            let _ = this.update_in(cx, |s, window, cx| {
                s.clear_credential(window, cx);
                s.hosting.status = SharedString::default();
                match result {
                    Ok(()) => s.notify_workspace(cx, |w, cx| {
                        w.show_notice("Saved host credential removed.", cx)
                    }),
                    Err(error) => s.notify_workspace(cx, |w, cx| w.fail(error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `discardHostingChanges`, when Settings closes.
    pub(crate) fn discard_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.finish_edit(window, cx);
        self.overlay.finish_drag(cx);
        self.clear_credential(window, cx);
        self.hosting.status = SharedString::default();
        if self.hosting.saved_server.is_empty() {
            return;
        }
        self.hosting.mode = if self.hosting.saved_public {
            HostingMode::Public
        } else {
            HostingMode::Custom
        };
        let saved = self.hosting.saved_server.clone();
        self.hosting
            .server
            .update(cx, |i, cx| i.set_value(saved, window, cx));
    }
}

// Rendering ------------------------------------------------------------------

pub(crate) fn group(title: &'static str, theme: &Theme) -> gpui::Div {
    div().flex().flex_col().gap(px(10.)).child(
        div()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.fg_muted)
            .child(title),
    )
}

pub(crate) fn card(theme: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_raised.blend(theme.fg.opacity(0.02)))
}

pub(crate) fn row(
    label: &'static str,
    description: Option<&'static str>,
    control: impl IntoElement,
    first: bool,
    theme: &Theme,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(20.))
        .min_h(px(60.))
        .py(px(12.))
        .px(px(16.))
        .when(!first, |d| d.border_t_1().border_color(theme.border))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .children(description.map(|d| muted(d, theme))),
        )
        .child(control)
}

pub(crate) fn muted(text: impl Into<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(theme.fg_muted)
        .child(text.into())
}

fn swatch(color: Hsla, size: f32, theme: &Theme) -> gpui::Div {
    div()
        .size(px(size))
        .rounded(px(4.))
        .bg(color)
        .border_1()
        .border_color(theme.fg.opacity(0.14))
}

impl SettingsView {
    fn segmented(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let current = cx.global::<Prefs>().0.theme;
        let options = [
            (ThemeChoice::System, "System", "theme-system"),
            (ThemeChoice::Light, "Light", "theme-light"),
            (ThemeChoice::Dark, "Dark", "theme-dark"),
        ];
        Self::choices(theme, current, &options, Self::set_theme, window, cx)
    }

    /// The nav's accent bar: one bar that morphs from item to item. Its top
    /// and bottom edges follow separate springs, the leading edge first, so
    /// it stretches toward the new section and settles back to size.
    fn nav_bar(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui::SpringAnimation;
        // Items are 36px tall, 2px apart, inside 12px of padding.
        let index = Section::ALL
            .iter()
            .position(|(section, _, _)| *section == self.section)
            .unwrap_or(0);
        let travel = window.use_keyed_state("settings-nav-travel", cx, |_, _| (index, true));
        let downward = travel.update(cx, |(last, down), _| {
            if *last != index {
                *down = index > *last;
                *last = index;
            }
            *down
        });
        let top = 12. + index as f32 * 38. + 10.;
        let bottom = top + 16.;
        let (top_spring, bottom_spring) = if downward {
            (motion::TRAIL, motion::LEAD)
        } else {
            (motion::LEAD, motion::TRAIL)
        };
        let accent = theme.accent;
        div().absolute().inset_0().with_spring(
            "settings-nav-bar-top",
            SpringAnimation::new(top_spring).to(top),
            move |d, top: f32| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(accent)
                        .with_spring(
                            "settings-nav-bar-bottom",
                            SpringAnimation::new(bottom_spring).to(bottom),
                            move |d, bottom: f32| d.top(px(top)).h(px((bottom - top).max(3.))),
                        ),
                )
            },
        )
    }

    /// Whether the name field has the caret.
    pub fn editing_name(&self, window: &Window, cx: &gpui::App) -> bool {
        use gpui::Focusable as _;
        self.name.focus_handle(cx).contains_focused(window, cx)
    }

    pub(crate) fn choices<T: Copy + Eq + 'static>(
        theme: &Theme,
        current: T,
        options: &[(T, &'static str, &'static str)],
        select: fn(&mut Self, T, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = options
            .iter()
            .position(|(choice, _, _)| *choice == current)
            .unwrap_or(0);
        let key = options
            .first()
            .map_or("choices", |(_, _, selector)| *selector);
        let segments = options
            .iter()
            .copied()
            .map(|(choice, label, selector)| {
                div()
                    .id(selector)
                    .debug_selector(move || selector.into())
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| select(s, choice, cx)))
            })
            .collect();
        crate::ui::segmented(key, selected, segments, theme, window, cx).into_any_element()
    }

    fn accent_rows(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let accent = cx
            .global::<Prefs>()
            .0
            .accent
            .clone()
            .unwrap_or_else(|| "windows".into());
        let palette = theme::system_palette();
        let mut rows = Vec::new();
        if let Some(palette) = palette.as_ref().filter(|p| p.len() >= 7) {
            let system = theme::hex(&palette[3]).unwrap_or(theme.accent);
            let current = palette[3].clone();
            rows.push(
                row(
                    "Match Windows accent color",
                    Some("Follows your Windows accent, including later changes."),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(swatch(system, 20., theme))
                        .child(
                            Switch::new("accent-windows")
                                .checked(accent == "windows")
                                .on_click(cx.listener(move |s, checked: &bool, window, cx| {
                                    // Turning matching off keeps the current Windows
                                    // color as a choice and opens the colors.
                                    let value = if *checked {
                                        "windows"
                                    } else {
                                        current.as_str()
                                    };
                                    let _ = s.set_accent(value, window, cx);
                                    s.colors_open = !*checked;
                                })),
                        ),
                    false,
                    theme,
                )
                .into_any_element(),
            );
        }
        if accent != "windows" || palette.is_none() {
            let shown = theme::hex(&accent).unwrap_or_else(|| theme::hex(VEIL_BLUE).unwrap());
            let name: SharedString = if accent.starts_with('#') {
                accent.to_uppercase().into()
            } else {
                "Veil blue".into()
            };
            let open = self.colors_open;
            // A select-like trigger: same size open or closed.
            let hover = motion::Hover::of("accent-trigger", window, cx);
            let t = theme.clone();
            let chevron = icon(IconName::ChevronDown, 14., theme.fg_muted).with_spring(
                "accent-chevron",
                motion::toward(open),
                |i, v: f32| i.rotate(gpui::Radians(v * std::f32::consts::PI)),
            );
            let toggle = div()
                .id("accent-trigger")
                .w(px(156.))
                .h(px(32.))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .cursor_pointer()
                .text_size(px(13.))
                .on_hover(hover.listener())
                .child(swatch(shown, 16., theme).rounded_full())
                .child(div().flex_1().truncate().child(name))
                .child(chevron)
                .on_click(cx.listener(|s, _, _, cx| {
                    s.colors_open = !s.colors_open;
                    cx.notify();
                }))
                .with_spring(
                    "accent-trigger",
                    motion::toward(hover.hovered(cx) || open),
                    move |d, v: f32| {
                        let (base, lifted, _) = t.button_fills();
                        d.bg(base.blend(lifted.opacity(v))).border_color(
                            t.border_strong
                                .blend(t.accent.opacity(if open { 0.7 } else { 0. })),
                        )
                    },
                );
            let mut body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pb(px(if self.colors_open { 16. } else { 0. }))
                .child(
                    row(
                        "Accent color",
                        Some("Used for buttons, highlights and selections in both windows."),
                        div()
                            .flex_none()
                            .debug_selector(|| "accent-disclosure".into())
                            .child(toggle),
                        false,
                        theme,
                    )
                    .debug_selector(|| "accent-header".into()),
                );
            if self.colors_open {
                let options = std::iter::once(("veil", VEIL_BLUE))
                    .chain(WINDOWS_COLORS.iter().map(|c| (*c, *c)));
                let ring = theme.accent;
                let grid = div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    // Veil blue and the 48 Windows colours fill a 7 × 7 grid.
                    .w(px(7. * 30. + 6. * 6.))
                    .children(options.enumerate().map(|(index, (value, color))| {
                        let checked = value == accent;
                        let fill = theme::hex(color).unwrap_or(theme.accent);
                        let label = if value == "veil" {
                            "Veil blue (default)".to_owned()
                        } else {
                            value.to_uppercase()
                        };
                        // A 2px ring with a 2px gap marks the choice.
                        let hover_ring = theme.fg.opacity(0.35);
                        div()
                            .id(("accent", index))
                            .size(px(30.))
                            .p(px(2.))
                            .rounded_full()
                            .border_2()
                            .border_color(if checked { ring } else { ring.opacity(0.) })
                            .when(!checked, |d| d.hover(move |s| s.border_color(hover_ring)))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(fill)
                                    .border_1()
                                    .border_color(theme.fg.opacity(0.12))
                                    .when(checked, |d| {
                                        let mark = if fill.l > 0.6 {
                                            gpui::black()
                                        } else {
                                            gpui::white()
                                        };
                                        d.child(icon(IconName::Check, 12., mark))
                                    }),
                            )
                            .managed_tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(label.clone())
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |s, _, window, cx| {
                                let _ = s.set_accent(value, window, cx);
                            }))
                    }));
                let typed = self.custom_accent.read(cx).value().trim().to_owned();
                let preview = crate::prefs::normalize_accent(&typed)
                    .filter(|v| v.starts_with('#'))
                    .and_then(|v| theme::hex(&v));
                body = body.child(motion::rise_in(
                    "accent-palette",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .mx(px(16.))
                        .p(px(14.))
                        .rounded(px(8.))
                        .bg(theme.surface_sunken)
                        .child(div().debug_selector(|| "accent-grid".into()).child(grid))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Custom"),
                                )
                                .child(
                                    swatch(preview.unwrap_or(theme.surface), 20., theme)
                                        .rounded_full(),
                                )
                                .child(
                                    div()
                                        .w(px(120.))
                                        .child(Input::new(&self.custom_accent).small()),
                                )
                                .child(
                                    Button::new("accent-apply")
                                        .slim()
                                        .label("Apply")
                                        .off(typed.is_empty(), theme)
                                        .on_click(cx.listener(|s, _, window, cx| {
                                            let value =
                                                s.custom_accent.read(cx).value().trim().to_owned();
                                            let _ = s.set_accent(&value, window, cx);
                                        })),
                                )
                                .children(self.accent_error.map(|e| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(13.))
                                        .text_color(theme.danger)
                                        .child(icon(IconName::CircleAlert, 14., theme.danger))
                                        .child(e)
                                })),
                        ),
                    -6.,
                    std::time::Duration::ZERO,
                ));
            }
            rows.push(body.into_any_element());
        }
        rows
    }

    fn set_close_behavior(&mut self, choice: veil_platform::CloseBehavior, cx: &mut Context<Self>) {
        if let Some(overlay) = crate::overlay::Overlay::global(cx) {
            let result = overlay.update(cx, |o, cx| {
                o.update(|settings| settings.close_behavior = choice, cx)
            });
            if let Err(error) = result {
                self.notify_workspace(cx, |w, cx| w.fail(error, cx));
            }
            cx.notify();
        }
    }

    fn isolated_preview() -> bool {
        cfg!(debug_assertions) && std::env::var_os("VEIL_TEST_SETTINGS_DIR").is_some()
    }

    fn set_startup(&mut self, checked: bool, cx: &mut Context<Self>) {
        if Self::isolated_preview() {
            return;
        }
        self.startup_error = veil_platform::startup::configure(checked)
            .err()
            .map(|e| format!("Could not change Windows startup registration: {e}"));
        self.startup = veil_platform::startup::status();
        cx.notify();
    }

    fn discord(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use crate::discord::{Discord, Preferences};
        let snapshot = cx.try_global::<Discord>()?.snapshot();
        let prefs = snapshot.preferences;
        let toggle =
            |id: &'static str, checked: bool, disabled: bool, set: fn(&mut Preferences, bool)| {
                Switch::new(id)
                    .checked(checked)
                    .disabled(disabled)
                    .on_click(cx.listener(move |_, value: &bool, _, cx| {
                        cx.global::<Discord>().configure(|prefs| set(prefs, *value));
                        cx.notify();
                    }))
            };
        Some(
            group("Discord", theme)
                .child(
                    card(theme)
                        .child(row(
                            "Discord Rich Presence",
                            Some("Share your editing activity on Discord."),
                            toggle("discord-enabled", prefs.enabled, false, |p, value| {
                                p.enabled = value
                            }),
                            true,
                            theme,
                        ))
                        .child(row(
                            "Show document title",
                            Some("Include the current document title in your activity."),
                            toggle(
                                "discord-title",
                                prefs.show_document_title,
                                !prefs.enabled,
                                |p, value| p.show_document_title = value,
                            ),
                            false,
                            theme,
                        ))
                        .child(row(
                            "Show participant count",
                            Some("Show how many others are editing with you."),
                            toggle(
                                "discord-count",
                                prefs.show_participant_count,
                                !prefs.enabled,
                                |p, value| p.show_participant_count = value,
                            ),
                            false,
                            theme,
                        )),
                )
                .children(snapshot.warning.map(|message| muted(message, theme))),
        )
    }

    fn general(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use veil_platform::CloseBehavior::{Quit, Tray};
        let tray = crate::lifecycle::tray_available(cx);
        let close = crate::overlay::Overlay::global(cx)
            .map(|overlay| overlay.read(cx).settings().close_behavior)
            .unwrap_or_default();
        let preview = Self::isolated_preview();
        let startup_error = self
            .startup
            .as_ref()
            .err()
            .map(|e| format!("Could not read Windows startup registration: {e}"))
            .or_else(|| self.startup_error.clone());
        let recovery = self
            .workspace
            .upgrade()
            .is_some_and(|w| w.read(cx).recovery_enabled());
        let workspace = self.workspace.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(heading("General"))
            .child(group("Profile", theme).child(card(theme).child(row(
                "Your name",
                Some("Shown to people in your documents."),
                div()
                    .debug_selector(|| "settings-name".into())
                    .w(px(220.))
                    .child(Input::new(&self.name)),
                true,
                theme,
            ))))
            .child(
                group("Appearance", theme).child(
                    card(theme)
                        .child(row(
                            "Theme",
                            Some("Applies to the control panel and the overlay."),
                            self.segmented(theme, window, cx),
                            true,
                            theme,
                        ))
                        .children(self.accent_rows(theme, window, cx))
                        .child(row(
                            "Smooth cursor",
                            Some("The text cursor glides as you type."),
                            div().debug_selector(|| "smooth-caret".into()).child(
                                Switch::new("smooth-caret")
                                    .checked(cx.global::<crate::app::Prefs>().0.smooth_caret)
                                    .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                        let checked = *checked;
                                        s.update_prefs(cx, |p| p.smooth_caret = checked);
                                        cx.notify();
                                    })),
                            ),
                            false,
                            theme,
                        )),
                ),
            )

            .child(group("Documents", theme).child(card(theme).child(row(
                "Reopen tabs and unsaved drafts",
                Some(
                    "Reopen saved files and recover drafts after an unexpected exit. Draft contents are stored locally on this device. Quitting still asks you to save or discard changes.",
                ),
                div().debug_selector(|| "restore-tabs".into()).child(
                    Switch::new("restore-tabs")
                        .checked(recovery)
                        .on_click(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            let _ = workspace.update(cx, |w, cx| w.set_recovery(checked, cx));
                        }),
                ),
                true,
                theme,
            ))))
            .child(
                group("Startup and closing", theme)
                    .child(
                        card(theme)
                            .child(row(
                                "Start Veil with Windows",
                                Some(if preview {
                                    "Windows startup is unavailable in this isolated preview."
                                } else {
                                    "Launch quietly in the system tray when you sign in."
                                }),
                                Switch::new("windows-startup")
                                    .checked(!preview && matches!(self.startup, Ok(true)))
                                    .disabled(preview || !cfg!(windows) || self.startup.is_err() || (!tray && !matches!(self.startup, Ok(true))))
                                    .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                        s.set_startup(*checked, cx);
                                    })),
                                true,
                                theme,
                            ))
                            .child(row(
                                "When closing the main window",
                                Some("Minimize to tray keeps your document, connections and overlay running."),
                                if tray {
                                    Self::choices(theme, close, &[(Tray, "Minimize to tray", "close-tray"), (Quit, "Quit app", "close-quit")],
                                        Self::set_close_behavior, window, cx)
                                } else {
                                    muted("Quit app", theme).into_any_element()
                                },
                                false,
                                theme,
                            )),
                    )
                    .children(startup_error.map(|error| muted(error, theme)))
                    .when(!tray, |d| d.child(muted("The system tray is unavailable. Closing the window will ask you to save changes and quit.", theme))),
            )
            .into_any_element()
    }

    fn hosting_option(
        &self,
        mode: HostingMode,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (selector, glyph, title, description, recommended) = match mode {
            HostingMode::Public => (
                "hosting-public",
                IconName::Globe,
                "Veil public servers",
                "Free and ready to use. No setup or credential needed.",
                false,
            ),
            HostingMode::Custom => (
                "hosting-custom",
                IconName::Server,
                "My own server",
                "A server you run, or one an operator gives you access to.",
                true,
            ),
        };
        let checked = self.hosting.mode == mode;
        let busy = self.busy();
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if checked { theme.accent } else { theme.border })
            .bg(if checked {
                theme.surface_raised.blend(theme.accent_soft.opacity(0.6))
            } else {
                theme.surface_raised.blend(theme.fg.opacity(0.02))
            })
            .when(!checked && !busy, |d| {
                let (border, fill) = (
                    theme.border_strong,
                    theme.surface_raised.blend(theme.fg.opacity(0.05)),
                );
                d.cursor_pointer()
                    .hover(move |s| s.border_color(border).bg(fill))
            })
            .when(busy, |d| d.opacity(0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(theme.accent_soft)
                            .child(icon(glyph, 16., theme.accent)),
                    )
                    .child(div().flex_1())
                    .when(recommended, |d| {
                        d.child(
                            div()
                                .px(px(8.))
                                .py(px(1.))
                                .rounded_full()
                                .bg(theme.accent_soft)
                                .text_color(theme.accent)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Recommended"),
                        )
                    })
                    .child(
                        div()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(if checked {
                                theme.accent
                            } else {
                                theme.border_strong
                            })
                            .when(checked, |d| {
                                d.bg(theme.accent).child(icon(
                                    IconName::Check,
                                    12.,
                                    theme.on_accent,
                                ))
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(muted(description, theme))
            .when(!busy && !checked, |d| {
                d.on_click(
                    cx.listener(move |s, _, window, cx| s.set_hosting_mode(mode, window, cx)),
                )
            })
    }

    fn sharing(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy();
        let has_server = !self.target_server(cx).is_empty();
        let details = match self.hosting.mode {
            HostingMode::Public => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .py(px(12.))
                .px(px(16.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Veil public server limits"),
                )
                .children(PUBLIC_LIMITS.iter().map(|limit| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child("•")
                        .child(div().flex_1().min_w_0().child(*limit))
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(13.))
                        .text_color(theme.fg_muted)
                        .child("For reliable or larger sessions, use your own server.")
                        .child(
                            div()
                                .id("self-hosting")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(theme.accent)
                                .hover(|s| s.underline())
                                .child("Self-hosting guide")
                                .child(icon(IconName::ExternalLink, 12., theme.accent))
                                .on_click(|_, _, cx| cx.open_url(SELF_HOSTING_URL)),
                        ),
                )
                .into_any_element(),
            HostingMode::Custom => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .py(px(12.))
                .px(px(16.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child("Server address"))
                        .child(Input::new(&self.hosting.server).disabled(busy)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .text_size(px(13.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("Host access credential"))
                                .child(div().text_color(theme.fg_muted).child("Optional")),
                        )
                        .child(Input::new(&self.hosting.credential).disabled(busy))
                        .child(muted(
                            "Your server's operator provides it when required. Leave empty to keep a saved credential.",
                            theme,
                        )),
                )
                .child(
                    div().child(
                        Button::new("hosting-test")
                            .slim()
                            .label(if self.hosting.testing {
                                "Testing…"
                            } else {
                                "Test connection"
                            })
                            .off(busy || !has_server, theme)
                            .on_click(cx.listener(|s, _, window, cx| s.test_hosting(window, cx))),
                    ),
                )
                .into_any_element(),
        };
        let options = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(self.hosting_option(HostingMode::Public, theme, cx))
                    .child(self.hosting_option(HostingMode::Custom, theme, cx)),
            )
            .child(details)
            .when(!self.hosting.status.is_empty(), |d| {
                d.child(muted(self.hosting.status.clone(), theme))
            });
        if self.share_setup {
            return options.into_any_element();
        }
        let actions = div()
            .flex()
            .gap(px(8.))
            .child(
                div().debug_selector(|| "hosting-save".into()).child(
                    Button::new("hosting-save")
                        .sized()
                        .primary()
                        .label("Save settings")
                        .loading(self.hosting.saving)
                        .off(busy || !has_server, theme)
                        .on_click(cx.listener(|s, _, window, cx| s.save_hosting(window, cx))),
                ),
            )
            .when(self.hosting.mode == HostingMode::Custom, |d| {
                d.child(
                    Button::new("hosting-forget")
                        .sized()
                        .ghost()
                        .label("Forget credential")
                        .disabled(busy || self.hosting.saved_server.is_empty())
                        .on_click(cx.listener(|s, _, window, cx| s.forget_credential(window, cx))),
                )
            });
        div().flex().flex_col().gap(px(16.))
            .child(heading("Sharing"))
            .child(group("Hosting server", theme)
                .child(muted("Choose where your shared documents are hosted. Guests only need your link.", theme))
                .child(options).child(actions)
                .child(muted("Changes apply when you start sharing a new document.", theme)))
            .children(self.discord(theme, cx))
            .into_any_element()
    }
}

fn heading(text: &'static str) -> impl IntoElement {
    div()
        .font_family(theme::FONT_DISPLAY)
        .text_size(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scroll.step(window);
        let theme = cx.global::<Theme>().clone();
        let content = match self.section {
            Section::Updates => self.updates(&theme, window, cx),
            Section::General => self.general(&theme, window, cx),
            Section::Sharing => self.sharing(&theme, cx),
            Section::Overlay => crate::overlay::controls::render(self, &theme, window, cx),
            Section::Keybinds => self.keybinds(&theme, cx),
        };
        if self.share_setup {
            return content;
        }
        let workspace = self.workspace.clone();
        let narrow = window.viewport_size().width <= px(700.);
        let height = (f32::from(window.viewport_size().height) - 120.).clamp(240., 560.);
        let release = workspace.clone();
        let card = div()
            .id("settings")
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                let _ = release.update(cx, |w, cx| w.release_field(window, cx));
            })
            .debug_selector(|| "settings-card".into())
            .w(px(760.))
            .max_w(window.viewport_size().width - px(32.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(20.))
                    .pb(px(16.))
                    .px(px(24.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(heading("Settings"))
                    .child(
                        crate::ui::IconButton::new("settings-close", IconName::X)
                            .selector("settings-close")
                            .tooltip("Close")
                            .on_click(move |_, window, cx| {
                                let _ = workspace.update(cx, |w, cx| w.close_settings(window, cx));
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .h(px(height))
                    .when(narrow, |d| d.flex_col())
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .when(!narrow, |d| d.flex_col().w(px(204.)).border_r_1())
                            .when(narrow, |d| d.flex_wrap().w_full().border_b_1())
                            .gap(px(2.))
                            .p(px(if narrow { 6. } else { 12. }))
                            .border_color(theme.border)
                            .children(Section::ALL.into_iter().map(|(section, label, glyph)| {
                                let current = section == self.section;
                                div()
                                    .id(label)
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .h(px(36.))
                                    .px(px(12.))
                                    .rounded(px(6.))
                                    .text_size(px(14.))
                                    .text_color(if current { theme.fg } else { theme.fg_muted })
                                    .hover(|s| s.bg(theme.hover_fill(1.)).text_color(theme.fg))
                                    .when(current, |d| {
                                        d.bg(theme.hover_fill(1.)).font_weight(FontWeight::MEDIUM)
                                    })
                                    .child(icon(
                                        glyph,
                                        16.,
                                        if current {
                                            theme.accent
                                        } else {
                                            theme.fg_muted
                                        },
                                    ))
                                    .child(label)
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.set_section(section, cx)),
                                    )
                            }))
                            .when(!narrow, |d| {
                                d.relative().child(self.nav_bar(&theme, window, cx))
                            }),
                    )
                    .child(
                        div()
                            .id(("settings-content", self.section as usize))
                            .debug_selector(|| "settings-content".into())
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .track_scroll(self.scroll.handle())
                            .overflow_y_scroll()
                            .child(
                                // The wheel is caught here, on the content, so
                                // it runs before the scroller's own handler;
                                // the padding lives here so the content still
                                // covers the whole scroller.
                                div()
                                    .id("settings-scroll-content")
                                    .min_h_full()
                                    .pt(px(16.))
                                    .px(px(24.))
                                    .pb(px(24.))
                                    .on_scroll(cx.listener(|s, event, window, cx| {
                                        if s.scroll.wheel(event, window, cx) {
                                            cx.stop_propagation();
                                            cx.notify();
                                        }
                                    }))
                                    .child(motion::rise_in(
                                        ("settings-section", self.section as usize),
                                        div().child(content),
                                        6.,
                                        std::time::Duration::ZERO,
                                    )),
                            ),
                    ),
            );
        motion::rise_in("settings-enter", card, 12., std::time::Duration::ZERO).into_any_element()
    }
}
