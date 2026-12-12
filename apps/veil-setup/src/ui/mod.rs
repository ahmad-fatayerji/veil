//! The setup window: one compact card whose content changes in place.
//! The engine runs on a background thread and reports progress here.

pub mod assets;
pub mod caption;
pub mod screen;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::StreamExt as _;
use gpui::{
    div, prelude::FluentBuilder as _, px, relative, size, svg, App, AppContext as _, Bounds,
    ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    WindowAppearance, WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{Root, TitleBar};
use veil_theme::{system_palette, Theme, FONT_DISPLAY, FONT_UI};

use crate::cli::Exit;
use crate::engine::detect::classify;
use crate::engine::identity::{installed, EXE};
use crate::engine::install::{install, Failure, Options, Payload, Progress};
use crate::engine::lock::{is_locked, wait_unlocked};
use crate::engine::uninstall::uninstall;
use crate::layout::{Layout, VERSION};
use crate::log::Log;
use crate::run::single_instance;
use screen::{install_folder, whats_new_url, Screen};

/// What the window was opened for.
pub enum Start {
    Setup(&'static dyn Payload),
    /// The uninstaller, for the installation in this folder.
    Uninstall(PathBuf),
}

pub fn title(layout: &Layout) -> &'static str {
    if layout.is_preview() {
        "Veil Preview Setup"
    } else {
        "Veil Setup"
    }
}

/// Opens the window and runs until it closes. A second copy brings the
/// first to the front instead.
pub fn open(layout: Layout, start: Start, log: Log) -> Exit {
    let Some(lock) = single_instance(&layout) else {
        focus_existing(title(&layout));
        return Exit::Ok;
    };
    // Held until the process exits.
    std::mem::forget(lock);
    let log = Arc::new(log);
    gpui_platform::application()
        .with_assets(assets::SetupAssets)
        .run(move |cx| {
            gpui_component::init(cx);
            apply_theme(cx.window_appearance(), cx);
            let bounds = Bounds::centered(None, size(px(340.), px(400.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_decorations: Some(WindowDecorations::Client),
                is_resizable: false,
                ..TitleBar::window_options()
            };
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(title(&layout));
                window
                    .observe_window_appearance(|window, cx| apply_theme(window.appearance(), cx))
                    .detach();
                let view = cx.new(|_| Setup::new(layout, start, log));
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |setup, _| setup.should_close())
                        .unwrap_or(true)
                });
                cx.new(|cx| Root::new(view, window, cx))
            });
            cx.spawn(async move |_| {
                if opened.await.is_err() {
                    std::process::exit(Exit::Failed as i32);
                }
            })
            .detach();
        });
    Exit::Ok
}

fn apply_theme(appearance: WindowAppearance, cx: &mut App) {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    Theme::new(dark, None, system_palette().as_deref()).install(cx);
    cx.refresh_windows();
}

fn focus_existing(title: &str) {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
    // SAFETY: a lookup by title and a focus request on the found window.
    unsafe {
        if let Ok(window) = FindWindowW(PCWSTR::null(), &HSTRING::from(title)) {
            let _ = SetForegroundWindow(window);
        }
    }
}

fn windows_build() -> String {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_string("CurrentBuild"))
        .unwrap_or_else(|_| "unknown".into())
}

/// The work running in the background, and how to describe it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Install { updated: bool },
    Uninstall,
}

struct Setup {
    layout: Layout,
    payload: Option<&'static dyn Payload>,
    /// Opened as the uninstaller: nothing to go back to.
    uninstaller: bool,
    log: Arc<Log>,
    screen: Screen,
    dir: PathBuf,
    startup: bool,
    desktop: bool,
    remove_settings: bool,
    job: Option<Job>,
    cancel: Arc<AtomicBool>,
    closing: bool,
}

impl Setup {
    fn new(layout: Layout, start: Start, log: Arc<Log>) -> Self {
        let (payload, uninstaller, screen) = match start {
            Start::Setup(payload) => (Some(payload), false, Self::detect(&layout)),
            Start::Uninstall(dir) => (None, true, Screen::ConfirmUninstall { dir }),
        };
        Setup {
            dir: layout.default_dir.clone(),
            layout,
            payload,
            uninstaller,
            log,
            screen,
            startup: false,
            desktop: false,
            remove_settings: false,
            job: None,
            cancel: Arc::new(AtomicBool::new(false)),
            closing: false,
        }
    }

    fn detect(layout: &Layout) -> Screen {
        let version = semver::Version::parse(VERSION).expect("valid setup version");
        Screen::opening(classify(installed(layout), &version))
    }

    /// Closing while work runs cancels it; the engine guarantees nothing has
    /// changed before it swaps files in, and finishes once it has.
    fn should_close(&mut self) -> bool {
        if self.job.is_some() {
            self.closing = true;
            self.cancel.store(true, Ordering::SeqCst);
            return false;
        }
        std::process::exit(self.exit_code() as i32);
    }

    fn exit_code(&self) -> Exit {
        match self.screen {
            Screen::Error { .. } => Exit::Failed,
            _ => Exit::Ok,
        }
    }

    fn primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen.clone() {
            Screen::Install => {
                let opts = Options {
                    dir: self.dir.clone(),
                    startup: Some(self.startup),
                    desktop: Some(self.desktop),
                };
                self.start_install(opts, false, cx);
            }
            Screen::Update(found) | Screen::Installed(found) => {
                let updated = matches!(self.screen, Screen::Update(_));
                let opts = Options {
                    dir: found.dir,
                    startup: None,
                    desktop: None,
                };
                self.start_install(opts, updated, cx);
            }
            Screen::Waiting => self.cancel.store(true, Ordering::SeqCst),
            Screen::Working { .. } => {}
            Screen::Done { .. } => {
                if let Err(e) = crate::engine::install::launch(&self.dir.join(EXE)).spawn() {
                    self.log.line(&format!("Couldn't start Veil: {e}"));
                }
                window.remove_window();
                std::process::exit(Exit::Ok as i32);
            }
            Screen::ConfirmUninstall { dir } => self.start_uninstall(dir, cx),
            Screen::Newer(_) | Screen::Uninstalled | Screen::Error { .. } => {
                std::process::exit(self.exit_code() as i32);
            }
        }
    }

    fn change_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Install here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(chosen) = paths.into_iter().next() {
                    let _ = this.update(cx, |setup, cx| {
                        setup.dir = install_folder(&chosen);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn start_install(&mut self, opts: Options, updated: bool, cx: &mut Context<Self>) {
        let Some(payload) = self.payload else { return };
        self.dir = opts.dir.clone();
        let label = if updated {
            "Updating Veil"
        } else {
            "Installing Veil"
        };
        self.begin(Job::Install { updated }, label, cx);
        let (layout, cancel, log) = (self.layout.clone(), self.cancel.clone(), self.log.clone());
        log.line(&format!("{label} in {}", opts.dir.display()));
        self.run_job(cx, move |send| {
            install(&layout, payload, &opts, None, &cancel, &mut |p| send(p))
        });
    }

    fn start_uninstall(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.dir = dir.clone();
        self.begin(Job::Uninstall, "Uninstalling Veil", cx);
        let remove_settings = self.remove_settings;
        let (layout, cancel, log) = (self.layout.clone(), self.cancel.clone(), self.log.clone());
        log.line(&format!(
            "Uninstalling {} (remove settings: {remove_settings})",
            dir.display()
        ));
        self.run_job(cx, move |send| {
            let exe = dir.join(EXE);
            if is_locked(&exe) {
                send(Progress::Waiting(exe.clone()));
                wait_unlocked(&exe, None, &cancel)?;
                send(Progress::Registering);
            }
            uninstall(&layout, &dir, remove_settings, None, &cancel)
        });
    }

    fn begin(&mut self, job: Job, label: &'static str, cx: &mut Context<Self>) {
        self.job = Some(job);
        self.cancel.store(false, Ordering::SeqCst);
        self.screen = Screen::Working {
            label,
            done: 0,
            total: 0,
        };
        cx.notify();
    }

    /// Runs `work` on a background thread, forwarding its progress.
    fn run_job(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&dyn Fn(Progress)) -> Result<(), Failure> + Send + 'static,
    ) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let task = cx.background_spawn(async move {
            let send = move |p: Progress| {
                let _ = tx.unbounded_send(p);
            };
            work(&send)
        });
        cx.spawn(async move |this, cx| {
            while let Some(progress) = rx.next().await {
                let _ = this.update(cx, |setup, cx| {
                    setup.progress(progress);
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = this.update(cx, |setup, cx| {
                setup.finish(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn progress(&mut self, progress: Progress) {
        let label = match self.screen {
            Screen::Working { label, .. } => label,
            _ => match self.job {
                Some(Job::Uninstall) => "Uninstalling Veil",
                Some(Job::Install { updated: true }) => "Updating Veil",
                _ => "Installing Veil",
            },
        };
        self.screen = match progress {
            Progress::Waiting(_) => Screen::Waiting,
            Progress::Copying { done, total } => Screen::Working { label, done, total },
            Progress::Registering => Screen::Working {
                label,
                done: 1,
                total: 1,
            },
        };
    }

    fn finish(&mut self, result: Result<(), Failure>) {
        let job = self.job.take();
        if self.closing {
            std::process::exit(match &result {
                Ok(()) => Exit::Ok,
                Err(failure) => failure.exit(),
            } as i32);
        }
        self.screen = match (result, job) {
            (Ok(()), Some(Job::Install { updated })) => {
                self.log.line("Done.");
                Screen::Done { updated }
            }
            (Ok(()), _) => {
                self.log.line("Uninstalled.");
                Screen::Uninstalled
            }
            (Err(Failure::Cancelled), _) if self.uninstaller => {
                self.log.line("Cancelled.");
                Screen::ConfirmUninstall {
                    dir: self.dir.clone(),
                }
            }
            (Err(Failure::Cancelled), _) => {
                self.log.line("Cancelled.");
                Self::detect(&self.layout)
            }
            (Err(failure), _) => {
                self.log.line(&format!("Failed: {failure}"));
                let message = match &failure {
                    Failure::NotAllowed => {
                        "This preview can only install into its own folder.".to_owned()
                    }
                    Failure::Io { step, .. } => format!("Setup couldn't {step}."),
                    other => other.to_string(),
                };
                let details = format!(
                    "{failure}\nVeil setup {VERSION}\nWindows build {}\nLog: {}",
                    windows_build(),
                    self.log.path().display()
                );
                Screen::Error { message, details }
            }
        };
    }
}

fn link(
    id: &'static str,
    text: &'static str,
    color: gpui::Hsla,
    cx: &mut Context<Setup>,
    on: impl Fn(&mut Setup, &mut Window, &mut Context<Setup>) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .text_size(px(12.))
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(cx.listener(move |setup, _, window, cx| on(setup, window, cx)))
        .child(text)
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let muted = |text: SharedString| {
            div()
                .text_size(px(12.))
                .text_color(theme.fg_muted)
                .child(text)
        };
        let title_text: SharedString = match &self.screen {
            Screen::Install => "Veil".into(),
            Screen::Update(_) => "Update Veil".into(),
            Screen::Installed(_) => "Veil is installed".into(),
            Screen::Newer(_) => "A newer Veil is installed".into(),
            Screen::Waiting => "Quit Veil to continue".into(),
            Screen::Working { label, .. } => (*label).into(),
            Screen::Done { updated: true } => "Veil is updated".into(),
            Screen::Done { updated: false } => "Veil is installed".into(),
            Screen::ConfirmUninstall { .. } => "Uninstall Veil?".into(),
            Screen::Uninstalled => "Veil is uninstalled".into(),
            Screen::Error { .. } => "Setup didn't finish".into(),
        };
        let version = |found: &crate::engine::identity::Installed| {
            found
                .version
                .as_ref()
                .map_or("an unknown version".to_owned(), |v| v.to_string())
        };
        let subtitle: Option<SharedString> = match &self.screen {
            Screen::Install => Some(format!("Version {VERSION}").into()),
            Screen::Update(found) => {
                Some(format!("Version {} is installed. This is {VERSION}.", version(found)).into())
            }
            Screen::Installed(found) => {
                Some(format!("Version {VERSION}, in {}", found.dir.display()).into())
            }
            Screen::Newer(found) => Some(
                format!("Version {} is installed. This setup is {VERSION}.", version(found)).into(),
            ),
            Screen::Waiting => {
                Some("Right-click Veil in the system tray and choose Quit.".into())
            }
            Screen::Working { .. } => Some(format!("In {}", self.dir.display()).into()),
            Screen::ConfirmUninstall { .. } => Some(
                "Removes the app, its shortcuts and file associations. Your documents stay where they are."
                    .into(),
            ),
            Screen::Error { message, .. } => Some(message.clone().into()),
            _ => None,
        };

        let mut body = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .px(px(24.))
            .pb(px(20.))
            .text_center()
            .child(
                div()
                    .size(px(56.))
                    .rounded(px(12.))
                    .bg(theme.brand_tile)
                    .border_1()
                    .border_color(theme.brand_tile_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("veil.svg")
                            .size(px(34.))
                            .text_color(theme.brand_glyph),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_DISPLAY)
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title_text),
            )
            .when_some(subtitle, |d, text| d.child(muted(text)));

        match &self.screen {
            Screen::Install => {
                let folder = div()
                    .w_full()
                    .mt(px(6.))
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.fg_muted)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(self.dir.display().to_string()),
                    )
                    .when(!self.layout.is_preview(), |d| {
                        d.child(link("change", "Change", theme.accent, cx, |s, _, cx| {
                            s.change_folder(cx)
                        }))
                    });
                body = body.child(folder).child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .text_left()
                        .gap(px(8.))
                        .py(px(4.))
                        .child(
                            Checkbox::new("startup")
                                .label("Start Veil when I sign in")
                                .checked(self.startup)
                                .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                    s.startup = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("desktop")
                                .label("Desktop shortcut")
                                .checked(self.desktop)
                                .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                    s.desktop = *checked;
                                    cx.notify();
                                })),
                        ),
                );
            }
            Screen::Update(_) if !self.layout.is_preview() => {
                body = body.child(link(
                    "whats-new",
                    "What's new",
                    theme.accent,
                    cx,
                    |_, _, cx| cx.open_url(&whats_new_url(VERSION)),
                ));
            }
            Screen::Working { done, total, .. } => {
                let bar = div()
                    .w_full()
                    .h(px(4.))
                    .mt(px(14.))
                    .rounded(px(2.))
                    .bg(theme.border_strong)
                    .overflow_hidden();
                let fraction = if *total == 0 {
                    0.08
                } else {
                    *done as f32 / *total as f32
                };
                body = body.child(
                    bar.child(
                        div()
                            .h_full()
                            .rounded(px(2.))
                            .bg(theme.accent)
                            .w(relative(fraction.clamp(0.02, 1.))),
                    ),
                );
            }
            Screen::ConfirmUninstall { .. } => {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .text_left()
                        .py(px(4.))
                        .child(
                            Checkbox::new("remove-settings")
                                .label("Also remove my settings and sign-ins")
                                .checked(self.remove_settings)
                                .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                    s.remove_settings = *checked;
                                    cx.notify();
                                })),
                        ),
                );
            }
            _ => {}
        }

        if let Some(label) = self.screen.primary_label() {
            let button = Button::new("primary")
                .label(label)
                .w_full()
                .h(px(32.))
                .rounded(px(6.))
                .mt(px(4.))
                .on_click(cx.listener(|s, _, window, cx| s.primary(window, cx)));
            let button = match &self.screen {
                Screen::ConfirmUninstall { .. } => button.danger(),
                Screen::Newer(_) | Screen::Waiting | Screen::Uninstalled | Screen::Error { .. } => {
                    button
                }
                _ => button.primary(),
            };
            body = body.child(button);
        }

        let secondary = |id: &'static str, label: &'static str| {
            Button::new(id)
                .label(label)
                .ghost()
                .w_full()
                .h(px(28.))
                .rounded(px(6.))
        };
        match &self.screen {
            Screen::Done { .. } => {
                body = body.child(secondary("close", "Close").on_click(cx.listener(
                    |s, _, _, _| {
                        std::process::exit(s.exit_code() as i32);
                    },
                )));
            }
            Screen::ConfirmUninstall { .. } => {
                body = body.child(secondary("cancel", "Cancel").on_click(cx.listener(
                    |s, _, _, cx| {
                        if s.uninstaller {
                            std::process::exit(Exit::Ok as i32);
                        }
                        s.screen = Setup::detect(&s.layout);
                        cx.notify();
                    },
                )));
            }
            Screen::Error { message, details } => {
                let copied = format!("{message}\n{details}");
                body = body.child(
                    div()
                        .flex()
                        .gap(px(16.))
                        .child(link(
                            "copy",
                            "Copy details",
                            theme.accent,
                            cx,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                            },
                        ))
                        .child(link(
                            "open-log",
                            "Open log",
                            theme.accent,
                            cx,
                            |s, _, cx| cx.open_with_system(s.log.path()),
                        )),
                );
            }
            _ => {}
        }
        if self.screen.offers_uninstall() && self.payload.is_some() {
            body = body.child(link(
                "uninstall",
                "Uninstall Veil",
                theme.danger,
                cx,
                |s, _, cx| {
                    if let Screen::Update(found) | Screen::Installed(found) | Screen::Newer(found) =
                        &s.screen
                    {
                        s.screen = Screen::ConfirmUninstall {
                            dir: found.dir.clone(),
                        };
                        cx.notify();
                    }
                },
            ));
        }

        let _ = window;
        div()
            .id("setup")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .text_color(theme.fg)
            .font_family(FONT_UI)
            .text_size(px(13.))
            .child(caption::caption(&theme))
            .child(body)
    }
}
