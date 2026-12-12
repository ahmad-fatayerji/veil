//! Live sessions attached to tabs, and the seam that starts them.
//!
//! [`Sharing`] starts sessions; [`SessionControl`] drives one. The real
//! implementations run `veil_net` on the app's tokio runtime; tests swap in
//! fakes or a loopback server through the same traits.

pub mod people;
pub mod share_dialog;

use std::{
    future::Future,
    sync::{Arc, Mutex},
};

use futures::{
    channel::{mpsc, oneshot},
    future::BoxFuture,
    FutureExt,
};
use veil_doc::VeilDoc;
use veil_net::{
    Confirm, JoinMode, LocalPresence, NetError, PendingGuest, SessionEvent, SessionHandle,
    ShareConfig,
};

/// `SERVER_FULL` / `PUBLIC_LIMIT` in capacity.ts: sharing failed because the
/// server has no room, rather than a real error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capacity {
    Full,
    Limit,
}

impl Capacity {
    pub fn of(message: &str) -> Option<Self> {
        if message == veil_net::SERVER_FULL {
            Some(Self::Full)
        } else if message == veil_net::PUBLIC_LIMIT {
            Some(Self::Limit)
        } else {
            None
        }
    }
}

/// Participant colours (`createPeerSession` in packages/collaboration/src/peer.ts).
pub const COLORS: [&str; 4] = ["#7560c9", "#287d69", "#387dc1", "#b54e78"];

pub fn color_for(doc: &VeilDoc) -> String {
    COLORS[(doc.peer_id() % COLORS.len() as u64) as usize].to_owned()
}

/// What the workspace needs from a live session; [`NetSession`] is the real one.
pub trait SessionControl: Send + Sync + 'static {
    fn connection_stats(
        &self,
    ) -> BoxFuture<'static, std::collections::HashMap<u64, veil_net::LinkStats>> {
        async { Default::default() }.boxed()
    }

    /// Ends the session (a host's guests are disconnected).
    fn close(&self) -> BoxFuture<'static, ()>;
    /// Replaces the sharing link, or turns sharing back on.
    fn reset_link(&self) -> BoxFuture<'static, Result<String, String>> {
        async { Err(ENDED.to_owned()) }.boxed()
    }
    /// Revokes the link; admitted guests stay connected.
    fn stop_sharing(&self) -> BoxFuture<'static, Result<(), String>> {
        async { Err(ENDED.to_owned()) }.boxed()
    }
    fn set_join_mode(&self, _mode: JoinMode) -> BoxFuture<'static, Result<(), String>> {
        async { Err(ENDED.to_owned()) }.boxed()
    }
    fn approve(&self, _id: String) -> BoxFuture<'static, Result<(), String>> {
        async { Err(ENDED.to_owned()) }.boxed()
    }
    fn reject(&self, _id: String) -> BoxFuture<'static, Result<(), String>> {
        async { Err(ENDED.to_owned()) }.boxed()
    }
    fn rename(&self, _name: &str) {}
    fn set_presence(&self, _presence: LocalPresence) {}
    /// Re-negotiates links after a network change.
    fn reconnect(&self) -> BoxFuture<'static, ()> {
        async {}.boxed()
    }
}

const ENDED: &str = "This sharing session has ended.";

/// A tab's session.
pub struct Session {
    /// This app hosts it (otherwise it joined as a guest).
    pub hosted: bool,
    /// A host session exists; guests may be connected even with no link.
    pub sharing: bool,
    pub control: Arc<dyn SessionControl>,
    /// The current invite link (host only); `None` while sharing is off.
    pub link: Option<String>,
    pub join_mode: JoinMode,
    /// Guests waiting for approval (host only).
    pub pending: Vec<PendingGuest>,
    pub service_online: bool,
    /// A compatibility warning, shown until dismissed.
    pub warning: Option<String>,
    /// This participant's colour and activity, for presence.
    pub color: String,
    pub activity: veil_net::Activity,
    pub(crate) presence_editor: Option<gpui::WeakEntity<veil_editor::Editor>>,
    pub(crate) idle: Option<gpui::Task<()>>,
    pub(crate) events: Option<gpui::Task<()>>,
}

impl Session {
    pub fn new(hosted: bool, control: Arc<dyn SessionControl>) -> Self {
        Self {
            hosted,
            sharing: hosted,
            control,
            link: None,
            join_mode: JoinMode::Auto,
            pending: Vec::new(),
            service_online: hosted,
            warning: None,
            color: COLORS[0].to_owned(),
            activity: veil_net::Activity::Document,
            presence_editor: None,
            idle: None,
            events: None,
        }
    }
}

/// A started session and its events.
pub struct Started {
    pub control: Arc<dyn SessionControl>,
    pub events: mpsc::UnboundedReceiver<SessionEvent>,
}

/// Starts sessions; [`NetSharing`] is the real one.
pub trait SharingBackend: Send + Sync + 'static {
    /// The version this app advertises to collaborators.
    fn app_version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }
    /// Hosts `doc`; the link arrives as [`SessionEvent::Link`].
    fn share(
        &self,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
    ) -> BoxFuture<'static, Result<Started, String>>;
    /// Joins `link` into the empty `doc`. Dropping the future cancels the join.
    fn join(
        &self,
        link: String,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        confirm: Confirm,
    ) -> BoxFuture<'static, Result<Started, String>>;
}

/// The sharing backend in use.
#[derive(Clone)]
pub struct Sharing(pub Arc<dyn SharingBackend>);

impl gpui::Global for Sharing {}

/// A [`SessionHandle`] run on the app's tokio runtime.
pub struct NetSession(Mutex<Option<Arc<SessionHandle>>>);

impl NetSession {
    pub fn new(handle: SessionHandle) -> Self {
        Self(Mutex::new(Some(Arc::new(handle))))
    }

    fn handle(&self) -> Option<Arc<SessionHandle>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Runs `f` with the handle on the runtime.
    fn run<T: Send + 'static, F>(
        &self,
        f: impl FnOnce(Arc<SessionHandle>) -> F + Send + 'static,
    ) -> BoxFuture<'static, Result<T, String>>
    where
        F: Future<Output = Result<T, NetError>> + Send + 'static,
    {
        let Some(handle) = self.handle() else {
            return async { Err(ENDED.to_owned()) }.boxed();
        };
        let task = crate::runtime().spawn(async move { f(handle).await });
        async move {
            match task.await {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(_) => Err(ENDED.to_owned()),
            }
        }
        .boxed()
    }
}

impl SessionControl for NetSession {
    fn connection_stats(
        &self,
    ) -> BoxFuture<'static, std::collections::HashMap<u64, veil_net::LinkStats>> {
        let stats = self.run(|h| async move { Ok(h.connection_stats().await) });
        async move { stats.await.unwrap_or_default() }.boxed()
    }

    fn close(&self) -> BoxFuture<'static, ()> {
        let handle = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        async move {
            let Some(handle) = handle else { return };
            let _ = crate::runtime()
                .spawn(async move {
                    // A command still in flight holds a clone; dropping the
                    // last one closes the session too.
                    if let Ok(handle) = Arc::try_unwrap(handle) {
                        handle.close(false).await;
                    }
                })
                .await;
        }
        .boxed()
    }

    fn reset_link(&self) -> BoxFuture<'static, Result<String, String>> {
        self.run(|h| async move { h.reset_link().await })
    }

    fn stop_sharing(&self) -> BoxFuture<'static, Result<(), String>> {
        self.run(|h| async move { h.stop_sharing().await })
    }

    fn set_join_mode(&self, mode: JoinMode) -> BoxFuture<'static, Result<(), String>> {
        self.run(move |h| async move { h.set_join_mode(mode).await })
    }

    fn approve(&self, id: String) -> BoxFuture<'static, Result<(), String>> {
        self.run(move |h| async move { h.approve(&id).await })
    }

    fn reject(&self, id: String) -> BoxFuture<'static, Result<(), String>> {
        self.run(move |h| async move { h.reject(&id).await })
    }

    fn rename(&self, name: &str) {
        if let Some(handle) = self.handle() {
            handle.rename(name);
        }
    }

    fn set_presence(&self, presence: LocalPresence) {
        if let Some(handle) = self.handle() {
            handle.set_presence(presence);
        }
    }

    fn reconnect(&self) -> BoxFuture<'static, ()> {
        let result = self.run(|h| async move {
            h.reconnect().await;
            Ok(())
        });
        async move {
            let _ = result.await;
        }
        .boxed()
    }
}

/// Aborts a runtime task when dropped (dropping a tokio `JoinHandle` alone
/// does not cancel it).
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts a session on the runtime with `start` (`SessionHandle::share`,
/// `join`, or their loopback test versions) and forwards its events.
/// Dropping the returned future before it resolves cancels the start; an
/// aborted handle closes its session when dropped.
pub fn spawn_session<F>(start: F) -> BoxFuture<'static, Result<Started, String>>
where
    F: Future<
            Output = Result<
                (
                    SessionHandle,
                    tokio::sync::broadcast::Receiver<SessionEvent>,
                ),
                NetError,
            >,
        > + Send
        + 'static,
{
    let task = AbortOnDrop(crate::runtime().spawn(async move {
        let (handle, mut receiver) = start.await.map_err(|e| e.to_string())?;
        let (sender, events) = mpsc::unbounded();
        tokio::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        if sender.unbounded_send(event).is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
        });
        let control: Arc<dyn SessionControl> = Arc::new(NetSession::new(handle));
        Ok::<_, String>(Started { control, events })
    }));
    async move {
        let mut task = task;
        match (&mut task.0).await {
            Ok(result) => result,
            Err(_) => Err("Could not reach the network service.".to_owned()),
        }
    }
    .boxed()
}

/// The real backend: `veil_net` with the OS credential store.
pub struct NetSharing {
    client: Arc<veil_net::ServerClient>,
}

impl NetSharing {
    pub fn new() -> Self {
        Self {
            client: Arc::new(veil_net::ServerClient::new()),
        }
    }
}

impl Default for NetSharing {
    fn default() -> Self {
        Self::new()
    }
}

impl SharingBackend for NetSharing {
    fn share(
        &self,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
    ) -> BoxFuture<'static, Result<Started, String>> {
        let client = self.client.clone();
        spawn_session(async move { SessionHandle::share(doc, cfg, client).await })
    }

    fn join(
        &self,
        link: String,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        confirm: Confirm,
    ) -> BoxFuture<'static, Result<Started, String>> {
        let client = self.client.clone();
        spawn_session(async move { SessionHandle::join(&link, doc, cfg, client, confirm).await })
    }
}

/// A [`Confirm`] that asks on the GPUI side: each question arrives on the
/// receiver with a reply channel. A dropped reply declines.
pub fn confirm_channel() -> (
    Confirm,
    mpsc::UnboundedReceiver<(String, oneshot::Sender<bool>)>,
) {
    let (sender, receiver) = mpsc::unbounded::<(String, oneshot::Sender<bool>)>();
    let confirm: Confirm = Arc::new(move |message| {
        let (reply, answer) = oneshot::channel();
        let sent = sender.unbounded_send((message, reply)).is_ok();
        async move { sent && answer.await.unwrap_or(false) }.boxed()
    });
    (confirm, receiver)
}

/// `serverHost`: a server address as people recognise it.
pub fn server_host(server: &str) -> String {
    let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if host.is_empty() {
        server.to_owned()
    } else {
        host.to_owned()
    }
}
