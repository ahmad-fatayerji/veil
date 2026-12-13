use super::*;
use crate::{
    app::{AppDirs, MainWindow},
    workspace::{TabKind, Workspace},
};
use anyhow::Context as _;
use gpui::{App, AppContext, Context, Entity, Global};
use std::fs::File;

const INTERVAL: Duration = Duration::from_secs(6 * 3600);
const BLOCKED: &str =
    "Save your documents and close all tabs and sessions before installing an update.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Checking,
    Available,
    Downloading,
    ReadyToInstall,
    Failed,
    Launching,
}

struct UpdateGate {
    document: bool,
    session: bool,
}
impl UpdateGate {
    fn read(w: &Workspace) -> Self {
        Self {
            document: w.tabs().iter().any(|t| t.kind == TabKind::Document),
            session: w.joining().is_some()
                || w.share.busy
                || w.tabs().iter().any(|t| t.session.is_some()),
        }
    }
    fn blocked(&self) -> bool {
        self.session || self.document
    }
}

pub struct UpdateService {
    dir: PathBuf,
    pub channel: Channel,
    pub stage: Stage,
    pub candidate: Option<UpdateInfo>,
    // Never pass an unconfirmed downgrade to the usual download actions.
    pub(crate) stable_offer: Option<UpdateInfo>,
    pub(crate) returning: bool,
    pub completion: Option<receipt::Completion>,
    pub message: String,
    pub install_error: String,
    pub progress: Option<f32>,
    /// Bytes downloaded and the installer's size, when known.
    pub bytes: (u64, Option<u64>),
    /// When the last check finished without an error.
    pub checked_at: Option<std::time::SystemTime>,
    cancel: Option<watch::Sender<bool>>,
    ready: Option<Installer>,
}
struct Updates(Entity<UpdateService>);
impl Global for Updates {}

// Keep the verified file locked against writes and deletion on Windows between
// verification and CreateProcess. Drop the temporary file on cancel or quit.
struct Installer {
    _lock: File,
    path: tempfile::TempPath,
}
impl Installer {
    fn lock(path: tempfile::TempPath, info: &UpdateInfo) -> anyhow::Result<Self> {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let lock = options.open(&path)?;
        let bytes = std::fs::read(&path)?;
        download::verify(
            &bytes,
            &info.signature,
            key::PUBLIC_KEY,
            &info.version.to_string(),
        )
        .map_err(|e| anyhow::Error::msg(e.message()))?;
        Ok(Self { _lock: lock, path })
    }
}

impl UpdateService {
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Updates>().map(|u| u.0.clone())
    }
    pub fn attention(&self) -> bool {
        self.candidate.is_some() || self.completion.as_ref().is_some_and(|c| !c.success)
    }
    pub fn busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Checking | Stage::Downloading | Stage::Launching
        )
    }
    fn new(dir: PathBuf) -> Self {
        let channel = load_channel(&dir.join("update-channel.json"));
        let completion = receipt::read(&dir.join("update-receipt.json"), env!("VEIL_APP_VERSION"))
            .unwrap_or_else(|message| {
                Some(receipt::Completion {
                    success: false,
                    message,
                })
            });
        Self {
            dir,
            stage: if channel.is_ok() {
                Stage::Idle
            } else {
                Stage::Failed
            },
            install_error: String::new(),
            progress: None,
            bytes: (0, None),
            checked_at: None,
            message: channel.as_ref().err().cloned().unwrap_or_default(),
            channel: channel.unwrap_or_default(),
            candidate: None,
            stable_offer: None,
            returning: false,
            completion,
            cancel: None,
            ready: None,
        }
    }
    pub fn start(cx: &mut App) {
        let dir = cx.global::<AppDirs>().config.clone();
        let service = cx.new(|_| Self::new(dir));
        cx.set_global(Updates(service.clone()));
        service.update(cx, |s, cx| {
            if s.stage == Stage::Idle {
                s.refresh(cx);
            }
            Self::schedule(cx, Self::refresh);
        });
    }
    fn schedule(
        cx: &mut Context<Self>,
        mut tick: impl FnMut(&mut Self, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(INTERVAL).await;
            if this.update(cx, &mut tick).is_err() {
                break;
            }
        })
        .detach();
    }
    fn changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }
    fn fail(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        self.stage = Stage::Failed;
        self.message = error.to_string();
        self.changed(cx);
    }
    pub fn choose(&mut self, channel: Channel, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if channel == Channel::Stable && Self::prerelease() {
            self.check_channel(true, cx);
        } else if self.select(channel, cx) {
            self.refresh(cx);
        }
    }

    pub fn prerelease() -> bool {
        Version::parse(env!("VEIL_APP_VERSION")).is_ok_and(|v| !v.pre.is_empty())
    }

    fn select(&mut self, channel: Channel, cx: &mut Context<Self>) -> bool {
        if let Err(e) = save_channel(&self.dir.join("update-channel.json"), channel) {
            self.fail(e, cx);
            return false;
        }
        self.channel = channel;
        self.ready = None;
        self.candidate = None;
        self.returning = false;
        self.stable_offer = None;
        self.checked_at = None;
        self.stage = Stage::Idle;
        self.message.clear();
        true
    }

    pub fn wait_for_stable(&mut self, cx: &mut Context<Self>) {
        if !self.busy() && self.stable_offer.is_some() && self.select(Channel::Stable, cx) {
            self.changed(cx);
        }
    }

    pub fn switch_now(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(info) = self.stable_offer.clone() else {
            return;
        };
        if self.select(Channel::Stable, cx) {
            self.returning = true;
            self.candidate = Some(info);
            self.download(cx);
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.ready.is_some() || self.stable_offer.is_some() || self.returning {
            return;
        }
        self.check_channel(false, cx);
    }

    fn check_channel(&mut self, switching: bool, cx: &mut Context<Self>) {
        let channel = if switching {
            Channel::Stable
        } else {
            self.channel
        };
        if switching {
            self.ready = None;
            self.candidate = None;
            self.stable_offer = None;
            self.returning = false;
            self.checked_at = None;
        }
        self.stage = Stage::Checking;
        self.message = "Checking for updates...".into();
        self.changed(cx);
        let work = crate::runtime().spawn(async move {
            let current = Version::parse(env!("VEIL_APP_VERSION"))?;
            if switching {
                let bytes = feed_bytes(Channel::Stable)
                    .await?
                    .context("No stable release is available.")?;
                let info = parse_feed(&bytes, &current, true)?
                    .context("No stable release is available.")?;
                let older = info.version.cmp_precedence(&current).is_lt();
                Ok::<_, anyhow::Error>((Some(info), older))
            } else {
                Ok((check(channel, &current).await?, false))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |s, cx| match result {
                Err(e) => s.fail(e, cx),
                Ok((offer, true)) => {
                    s.stable_offer = offer;
                    s.stage = Stage::Idle;
                    s.message = "Stable release available".into();
                    s.changed(cx);
                }
                Ok((candidate, false)) => {
                    if switching && !s.select(Channel::Stable, cx) {
                        return;
                    }
                    s.candidate = candidate;
                    s.checked_at = Some(std::time::SystemTime::now());
                    (s.stage, s.message) = if s.candidate.is_some() {
                        (Stage::Available, "An update is available.".into())
                    } else {
                        (Stage::Idle, "Veil is up to date.".into())
                    };
                    s.changed(cx);
                }
            });
        })
        .detach();
    }
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(send) = &self.cancel {
            let _ = send.send(true);
            self.message = "Cancelling...".into();
            self.changed(cx);
        }
    }
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.stable_offer.take().is_some() {
            self.stage = Stage::Idle;
            self.message.clear();
            self.changed(cx);
            return;
        }
        if let Err(e) = receipt::remove(&self.dir.join("update-receipt.json")) {
            self.message = e;
        } else {
            self.completion = None;
            self.returning = false;
            self.candidate = None;
            self.ready = None;
            self.stage = Stage::Idle;
            self.message.clear();
        }
        self.changed(cx);
    }
    pub fn download(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.ready.is_some() {
            return;
        }
        let Some(info) = self.candidate.clone() else {
            return;
        };
        let (send, cancel) = watch::channel(false);
        self.cancel = Some(send);
        self.stage = Stage::Downloading;
        self.progress = None;
        self.bytes = (0, None);
        self.message = "Downloading update...".into();
        self.changed(cx);
        let (progress, mut rx) = watch::channel((String::new(), None, (0, None)));
        let work = crate::runtime().spawn(async move {
            let path = fetch(&info, cancel, |n, total, attempt, retry| {
                let text = if let Some(at) = retry {
                    format!(
                        "Retrying in {} seconds...",
                        at.saturating_sub(download::now())
                    )
                } else if let Some(size) = total.filter(|s| *s > 0) {
                    format!("Downloading {}% (attempt {attempt})", 100 * n / size)
                } else {
                    format!("Downloading {} KiB", n / 1024)
                };
                let fraction = total
                    .filter(|s| *s > 0)
                    .map(|size| (n as f32 / size as f32).min(1.));
                progress.send_if_modified(|old| {
                    // Redraw at most every 64 KiB so the bar moves smoothly.
                    if old.0 != text || n.saturating_sub(old.2 .0) >= 64 * 1024 {
                        *old = (text, fraction, (n, total));
                        true
                    } else {
                        false
                    }
                });
            })
            .await?;
            tokio::task::spawn_blocking(move || Installer::lock(path, &info)).await?
        });
        cx.spawn(async move |this, cx| {
            while rx.changed().await.is_ok() {
                let (text, fraction, bytes) = rx.borrow_and_update().clone();
                let _ = this.update(cx, |s, cx| {
                    s.progress = fraction;
                    s.bytes = bytes;
                    s.message = text;
                    s.changed(cx);
                });
            }
            let result = work.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |s, cx| {
                if s.cancel.take().is_some_and(|tx| *tx.borrow()) {
                    s.stage = Stage::Available;
                    s.message = download::Failure::Cancelled.message();
                } else {
                    match result {
                        Ok(file) => {
                            s.install_error.clear();
                            s.ready = Some(file);
                            s.stage = Stage::ReadyToInstall;
                            s.message = "Update verified and ready to install.".into();
                        }
                        Err(e) => return s.fail(e, cx),
                    }
                }
                s.changed(cx);
            });
        })
        .detach();
    }
    pub fn blocked(cx: &App) -> Option<&'static str> {
        let workspace = cx
            .try_global::<MainWindow>()
            .and_then(|m| m.workspace.upgrade());
        if workspace.is_none_or(|w| UpdateGate::read(w.read(cx)).blocked()) {
            return Some(BLOCKED);
        }
        if env!("VEIL_APP_VERSION") == "0.0.0" {
            return Some("Installation is unavailable in this unversioned development build.");
        }
        None
    }
    pub fn install(&mut self, cx: &mut Context<Self>) {
        if self.stage != Stage::ReadyToInstall || Self::blocked(cx).is_some() {
            return;
        }
        let (Some(info), Some(file)) = (&self.candidate, &self.ready) else {
            return;
        };
        if self.returning {
            if let Err(error) = backup::snapshot(cx.global::<AppDirs>()) {
                self.install_error = format!("Could not back up Veil data. {error}");
                self.changed(cx);
                return;
            }
        }
        let path = self.dir.join("update-receipt.json");
        let receipt = receipt::Receipt {
            from_version: env!("VEIL_APP_VERSION").into(),
            to_version: info.version.to_string(),
        };
        if let Err(e) = save_json(&path, &receipt) {
            self.install_error = e;
        } else if let Err(e) = run_installer(&file.path) {
            let _ = receipt::remove(&path);
            self.install_error = format!("Could not launch the installer. {e}");
        } else {
            self.stage = Stage::Launching;
            self.message = "Starting installer...".into();
            cx.defer(crate::lifecycle::request_quit);
        }
        self.changed(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_blocked_during_session() {
        assert!(UpdateGate {
            document: false,
            session: true
        }
        .blocked());
        assert!(UpdateGate {
            document: true,
            session: false
        }
        .blocked());
        assert!(!UpdateGate {
            document: false,
            session: false
        }
        .blocked());
    }
    #[test]
    fn badge_persists_until_installed_or_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = UpdateService::new(dir.path().into());
        assert!(!s.attention());
        s.candidate = parse(include_bytes!("latest-1.0.1.json"), &Version::new(1, 0, 0)).unwrap();
        s.stage = Stage::Checking;
        assert!(s.attention());
        s.stage = Stage::Failed;
        assert!(s.attention());
        s.candidate = None;
        s.completion = Some(receipt::Completion {
            success: false,
            message: String::new(),
        });
        assert!(s.attention());
        s.completion.as_mut().unwrap().success = true;
        assert!(!s.attention());
    }
    #[gpui::test]
    fn opening_settings_keeps_the_badge_until_dismissed(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = AppDirs {
            config: dir.path().to_owned(),
            data: dir.path().to_owned(),
        };
        let updates = cx.update(|cx| {
            crate::app::init(Default::default(), dirs, cx);
            let entity = cx.new(|_| {
                let mut s = UpdateService::new(dir.path().into());
                s.candidate =
                    parse(include_bytes!("latest-1.0.1.json"), &Version::new(1, 0, 0)).unwrap();
                s.stage = Stage::Available;
                s
            });
            cx.set_global(Updates(entity.clone()));
            entity
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Workspace::new(window, cx));
            cx.set_global(MainWindow {
                window: window.window_handle(),
                workspace: view.downgrade(),
            });
            view.update(cx, |w, cx| {
                w.new_document(window, cx);
                w.open_settings(crate::settings::Section::Updates, window, cx);
            });
            gpui_component::Root::new(view, window, cx)
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(UpdateService::blocked(cx), Some(BLOCKED));
            assert!(super::super::attention(cx));
            updates.update(cx, UpdateService::dismiss);
            assert!(!super::super::attention(cx));
        });
    }

    #[gpui::test]
    fn stable_offer_requires_a_choice_and_wait_survives_restart(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-channel.json");
        save_channel(&path, Channel::Beta).unwrap();
        let service = cx.new(|_| UpdateService::new(dir.path().into()));
        let current = Version::parse("1.1.0-beta.2").unwrap();
        let offer = parse_feed(include_bytes!("latest-1.0.1.json"), &current, true).unwrap();
        service.update(cx, |s, cx| {
            s.stable_offer = offer.clone();
            s.refresh(cx);
            assert!(s.stage == Stage::Idle && s.candidate.is_none());
            s.dismiss(cx);
            assert!(s.stable_offer.is_none());
            assert_eq!(load_channel(&path).unwrap(), Channel::Beta);
            s.stable_offer = offer;
            s.wait_for_stable(cx);
            assert!(s.stable_offer.is_none() && s.candidate.is_none() && !s.returning);
            assert_eq!(
                UpdateService::new(dir.path().into()).channel,
                Channel::Stable
            );
        });
    }

    #[gpui::test]
    fn checks_every_six_hours(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let service = cx.new(|cx| {
            UpdateService::schedule(cx, |s, _| s.message.push('x'));
            UpdateService::new(dir.path().into())
        });
        cx.run_until_parked();
        for (elapsed, expected) in [(21599, ""), (1, "x"), (21600, "xx")] {
            cx.executor().advance_clock(Duration::from_secs(elapsed));
            cx.run_until_parked();
            service.read_with(cx, |s, _| assert_eq!(s.message, expected));
        }
    }
}
