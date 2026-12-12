//! Host and guest sharing sessions: a port of `AutomaticSession` from
//! `packages/collaboration/src/automatic.ts`. One actor task owns all state;
//! [`SessionHandle`] talks to it over a channel, and UI code only sees
//! [`SessionEvent`]s. Signaling payloads are end-to-end encrypted with
//! `veil-protocol`; the server only forwards envelopes.
#[cfg(test)]
mod fake;
mod guest;
mod host;
mod links;
#[cfg(test)]
mod tests;

use crate::awareness::{LocalPresence, Participant};
use crate::{DocSync, IceServer, NetError, ServerClient, SignalingSocket};
use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, Notify};
use veil_doc::VeilDoc;
use veil_protocol::{
    compatibility_warning, require_server_compatibility, ClientCompatibility, Exchange,
    InvitationKeys, Role, ServerInvitation, ShareHandshake, ShareIdentity, ShareInvitation,
    SignalCipher, PEER_PROTOCOLS, SERVER_PROTOCOLS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinMode {
    Auto,
    Approval,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingGuest {
    pub id: String,
    pub name: String,
    pub deadline_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    Connecting,
    Connected,
    Disconnected,
    Ended { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Status(SessionStatus),
    Participants(Vec<Participant>),
    Pending(Vec<PendingGuest>),
    /// The current sharing link, or `None` once sharing stops.
    Link(Option<String>),
    ServiceOnline(bool),
    /// User-facing notices and compatibility warnings.
    Warning(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareConfig {
    pub server: String,
    pub display_name: String,
    pub color: String,
    pub app_version: String,
}

/// Asked with the compatibility warning when the host's version differs.
pub type Confirm = Arc<dyn Fn(String) -> BoxFuture<'static, bool> + Send + Sync>;

/// Server access for one session: HTTP requests plus a single signaling
/// socket. `connect` replaces any previous socket.
#[async_trait::async_trait]
pub trait SignalingTransport: Send + Sync + 'static {
    async fn request(
        &self,
        server: &str,
        path: &str,
        method: Method,
        body: Value,
        ticket: Option<&str>,
    ) -> Result<Value, NetError>;
    /// Opens the socket. The receiver ends with `{"kind":"disconnected"}`.
    async fn connect(
        &self,
        server: &str,
        session_id: &str,
        ticket: &str,
    ) -> Result<mpsc::Receiver<Value>, NetError>;
    /// Sends one envelope (`SignalEnvelope` JSON, optionally with `bootstrap`).
    async fn send(&self, envelope: Value) -> Result<(), NetError>;
    async fn disconnect(&self);
}

/// The real transport: [`ServerClient`] and [`SignalingSocket`].
pub struct ServerTransport {
    client: Arc<ServerClient>,
    socket: tokio::sync::Mutex<Option<SignalingSocket>>,
}

impl ServerTransport {
    pub fn new(client: Arc<ServerClient>) -> Self {
        Self {
            client,
            socket: tokio::sync::Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl SignalingTransport for ServerTransport {
    async fn request(
        &self,
        server: &str,
        path: &str,
        method: Method,
        body: Value,
        ticket: Option<&str>,
    ) -> Result<Value, NetError> {
        self.client
            .request(server, path, method, Some(body), ticket)
            .await
    }

    async fn connect(
        &self,
        server: &str,
        session_id: &str,
        ticket: &str,
    ) -> Result<mpsc::Receiver<Value>, NetError> {
        let previous = self.socket.lock().await.take();
        if let Some(previous) = previous {
            previous.close().await;
        }
        let (socket, incoming) = SignalingSocket::connect(server, session_id, ticket).await?;
        *self.socket.lock().await = Some(socket);
        Ok(incoming)
    }

    async fn send(&self, envelope: Value) -> Result<(), NetError> {
        let socket = self.socket.lock().await;
        let socket = socket.as_ref().ok_or("Signaling is disconnected.")?;
        socket.send_value(envelope)
    }

    async fn disconnect(&self) {
        let socket = self.socket.lock().await.take();
        if let Some(socket) = socket {
            socket.close().await;
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn record(value: Value) -> Result<serde_json::Map<String, Value>, NetError> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err("Invalid server response.".into()),
    }
}

fn token(value: Option<&Value>) -> Result<String, NetError> {
    value
        .and_then(Value::as_str)
        .filter(|v| v.len() == 64 && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(str::to_owned)
        .ok_or_else(|| "Invalid server authorization.".into())
}

fn identity(value: Option<&Value>) -> Result<String, NetError> {
    value
        .and_then(Value::as_str)
        .filter(|v| v.len() == 32 && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(str::to_owned)
        .ok_or_else(|| "Invalid server identity.".into())
}

fn stun_servers(value: Option<&Value>) -> Result<Vec<IceServer>, NetError> {
    let invalid = || NetError::from("Invalid discovery configuration.");
    let urls = value.and_then(Value::as_array).ok_or_else(invalid)?;
    if urls.len() > 8 {
        return Err(invalid());
    }
    let urls = urls
        .iter()
        .map(|url| {
            url.as_str()
                .filter(|url| {
                    let rest = url
                        .strip_prefix("stuns:")
                        .or_else(|| url.strip_prefix("stun:"));
                    rest.is_some_and(|rest| {
                        !rest.is_empty()
                            && !rest.contains(|c: char| c.is_whitespace() || c == '@' || c == '/')
                    })
                })
                .map(str::to_owned)
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if urls.is_empty() {
        Vec::new()
    } else {
        vec![IceServer {
            urls,
            ..IceServer::default()
        }]
    })
}

fn validate_sdp(sdp: Option<&Value>) -> Result<String, NetError> {
    let invalid = || NetError::from("Invalid authenticated WebRTC description.");
    let sdp = sdp.and_then(Value::as_str).ok_or_else(invalid)?;
    let fingerprint = sdp.lines().any(|line| {
        line.trim_end_matches('\r')
            .strip_prefix("a=fingerprint:sha-256 ")
            .or_else(|| {
                line.trim_end_matches('\r')
                    .strip_prefix("a=fingerprint:SHA-256 ")
            })
            .is_some_and(|value| {
                value.len() == 95
                    && value.split(':').count() == 32
                    && value.split(':').all(|pair| {
                        pair.len() == 2
                            && pair
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
                    })
            })
    });
    if sdp.len() > 64 * 1024
        || !sdp.starts_with("v=0\r\n")
        || !fingerprint
        || !sdp.contains("m=application ")
        || !sdp.contains("a=sctp-port:")
    {
        return Err(invalid());
    }
    Ok(sdp.to_owned())
}

/// Per-guest signaling state (the TS `Link`).
struct PeerState {
    invite: ServerInvitation,
    cipher: SignalCipher,
    remote_id: Option<u32>,
    generation: u32,
    connection: Option<links::Connection>,
    previous: Option<links::Connection>,
    phase: links::Phase,
    ready: bool,
    migrating: bool,
    retry_count: u32,
    last_migration: u64,
    /// Invalidates scheduled link timers ("clearTimeout").
    timer: u64,
    refresh: u64,
}

impl PeerState {
    fn new(invite: ServerInvitation, keys: InvitationKeys, remote_id: Option<u32>) -> Self {
        Self {
            cipher: SignalCipher::new(invite.clone(), keys),
            invite,
            remote_id,
            generation: 0,
            connection: None,
            previous: None,
            phase: links::Phase::Direct,
            ready: false,
            migrating: false,
            retry_count: 0,
            last_migration: 0,
            timer: 0,
            refresh: 0,
        }
    }
}

/// Pre-admission state for one group guest (the TS `GroupBootstrap`).
struct Bootstrap {
    group: ShareInvitation,
    cipher: SignalCipher,
    exchange: Option<Exchange>,
    exchange_public: String,
    remote_id: u32,
    handshake: Option<ShareHandshake>,
    signature: Option<String>,
    compatibility_signature: Option<String>,
}

struct Pending {
    client_id: u32,
    guest_public: String,
    group_id: String,
    name: String,
    deadline: u64,
    requires_approval: bool,
    requested: bool,
}

enum Command {
    ResetLink(oneshot::Sender<Result<String, NetError>>),
    StopSharing(oneshot::Sender<Result<(), NetError>>),
    SetJoinMode(JoinMode, oneshot::Sender<Result<(), NetError>>),
    Approve(String, oneshot::Sender<Result<(), NetError>>),
    Reject(String, oneshot::Sender<Result<(), NetError>>),
    Rename(String),
    Reconnect(oneshot::Sender<()>),
    Close(oneshot::Sender<()>),
    #[cfg(any(test, feature = "testing"))]
    DropLinks(oneshot::Sender<()>),
}

/// Internal events: timers and link activity, tagged so stale ones are ignored.
enum Internal {
    LinkTimer {
        invite: String,
        timer: u64,
    },
    Retry {
        invite: String,
        timer: u64,
    },
    Refresh {
        invite: String,
        refresh: u64,
    },
    PendingExpired {
        id: String,
        deadline: u64,
    },
    JoinRetry,
    Socket,
    ReportPaths,
    Candidate {
        invite: String,
        connection: String,
        candidate: Value,
    },
    LinkState {
        invite: String,
        connection: String,
        state: crate::LinkState,
    },
}

/// Test-only knobs; production uses the defaults.
#[derive(Clone)]
pub(crate) struct Options {
    pub udp: &'static [&'static str],
    pub peer_protocols: Vec<u32>,
    pub development: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            udp: links::PRODUCTION,
            peer_protocols: PEER_PROTOCOLS.to_vec(),
            development: cfg!(debug_assertions),
        }
    }
}

struct Actor {
    role: Role,
    server: String,
    name: String,
    client_id: u32,
    client: ClientCompatibility,
    compatibility_extension: bool,
    options: Options,
    transport: Arc<dyn SignalingTransport>,
    sync: Arc<DocSync>,
    events: broadcast::Sender<SessionEvent>,
    internal: mpsc::UnboundedSender<Internal>,
    cancel: Arc<Cancel>,
    confirm: Option<Confirm>,

    ticket: String,
    session_id: String,
    discovery: Vec<IceServer>,
    incoming: Option<mpsc::Receiver<Value>>,
    socket_online: bool,
    socket_attempts: u32,
    reconnect_scheduled: bool,
    stopped: bool,
    ended: bool,
    next_link: u64,

    links: HashMap<String, PeerState>,
    bootstraps: HashMap<String, Bootstrap>,
    groups: HashMap<String, (ShareInvitation, ShareIdentity)>,
    active_group: Option<String>,
    sharing_link: String,
    mode: JoinMode,
    pending: HashMap<String, Pending>,

    group_guest_id: Option<String>,
    join_retry_deadline: u64,
    authentication: Option<oneshot::Sender<Result<(), NetError>>>,
    expected_host: Option<Option<ClientCompatibility>>,
    approved_warning: String,
}

/// Lets `close` interrupt a pending user confirmation.
#[derive(Default)]
struct Cancel {
    stopped: AtomicBool,
    notify: Notify,
}

impl Cancel {
    fn cancel(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    async fn cancelled(&self) {
        while !self.stopped.load(Ordering::SeqCst) {
            let notified = self.notify.notified();
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}

fn random_client_id(not: u32) -> u32 {
    loop {
        let id = u32::from_str_radix(&veil_protocol::random_secret(4), 16).expect("random hex u32");
        if id != not {
            return id;
        }
    }
}

impl Actor {
    #[allow(clippy::too_many_arguments)]
    fn new(
        role: Role,
        server: String,
        config: &ShareConfig,
        transport: Arc<dyn SignalingTransport>,
        sync: Arc<DocSync>,
        events: broadcast::Sender<SessionEvent>,
        internal: mpsc::UnboundedSender<Internal>,
        options: Options,
        confirm: Option<Confirm>,
    ) -> Self {
        Self {
            role,
            server,
            name: config.display_name.clone(),
            client_id: random_client_id(0),
            client: ClientCompatibility {
                app_version: config.app_version.clone(),
                server_protocols: SERVER_PROTOCOLS.to_vec(),
                peer_protocols: options.peer_protocols.clone(),
            },
            compatibility_extension: false,
            options,
            transport,
            sync,
            events,
            internal,
            cancel: Arc::new(Cancel::default()),
            confirm,
            ticket: String::new(),
            session_id: String::new(),
            discovery: Vec::new(),
            incoming: None,
            socket_online: false,
            socket_attempts: 0,
            reconnect_scheduled: false,
            stopped: false,
            ended: false,
            next_link: 1,
            links: HashMap::new(),
            bootstraps: HashMap::new(),
            groups: HashMap::new(),
            active_group: None,
            sharing_link: String::new(),
            mode: JoinMode::Auto,
            pending: HashMap::new(),
            group_guest_id: None,
            join_retry_deadline: 0,
            authentication: None,
            expected_host: None,
            approved_warning: String::new(),
        }
    }

    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }

    fn notice(&self, message: impl Into<String>) {
        self.emit(SessionEvent::Warning(message.into()));
    }

    fn later(&self, delay: Duration, event: Internal) {
        let internal = self.internal.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = internal.send(event);
        });
    }

    async fn request(&self, path: &str, body: Value, method: Method) -> Result<Value, NetError> {
        let ticket = (!self.ticket.is_empty()).then_some(self.ticket.as_str());
        self.transport
            .request(&self.server, path, method, body, ticket)
            .await
    }

    async fn post(
        &self,
        path: &str,
        body: Value,
    ) -> Result<serde_json::Map<String, Value>, NetError> {
        record(self.request(path, body, Method::POST).await?)
    }

    fn compatibility_body(&self, mut body: Value) -> Value {
        if self.compatibility_extension {
            body["compatibility"] = json!(self.client);
        }
        body
    }

    async fn prepare_compatibility(&mut self) -> Result<(), NetError> {
        let capabilities = record(
            self.request("/v2/capabilities", json!({}), Method::GET)
                .await?,
        )?;
        match capabilities.get("compatibility") {
            None => self.compatibility_extension = false,
            Some(value) if value == 1 => self.compatibility_extension = true,
            Some(_) => {
                return Err("This server uses an unsupported compatibility contract. Update Veil or ask the operator to update the server.".into());
            }
        }
        if self.compatibility_extension {
            let supported: Vec<u32> = capabilities
                .get("serverProtocols")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|v| v.as_u64().and_then(|v| u32::try_from(v).ok()))
                        .collect()
                })
                .unwrap_or_default();
            require_server_compatibility(&self.client, &supported)?;
        }
        Ok(())
    }

    /// Shows the compatibility warning, asking first when the versions differ.
    async fn approve_host(
        &mut self,
        host: Option<&ClientCompatibility>,
        changed: bool,
    ) -> Result<(), NetError> {
        let warning = compatibility_warning(&self.client, host)?;
        let prompt = if changed {
            format!(
                "Host compatibility information changed after the preview. {}",
                if warning.is_empty() {
                    "Confirm joining this session."
                } else {
                    &warning
                }
            )
        } else {
            warning.clone()
        };
        if !prompt.is_empty() && prompt != self.approved_warning {
            let confirmed = match &self.confirm {
                Some(confirm) => {
                    let cancel = self.cancel.clone();
                    tokio::select! {
                        confirmed = confirm(prompt.clone()) => confirmed,
                        _ = cancel.cancelled() => false,
                    }
                }
                None => true,
            };
            if !confirmed || self.cancel.stopped.load(Ordering::SeqCst) {
                return Err("Joining cancelled.".into());
            }
            self.approved_warning = prompt;
        }
        let visible = if !self.compatibility_extension && host.is_some() {
            format!("Server compatibility could not be verified. {warning}")
                .trim()
                .to_owned()
        } else {
            warning
        };
        if !visible.is_empty() {
            self.notice(visible);
        }
        Ok(())
    }

    async fn open_socket(&mut self) -> Result<(), NetError> {
        self.socket_online = true;
        match self
            .transport
            .connect(&self.server, &self.session_id, &self.ticket)
            .await
        {
            Ok(incoming) => {
                self.incoming = Some(incoming);
                self.socket_attempts = 0;
                self.emit(SessionEvent::ServiceOnline(true));
                Ok(())
            }
            Err(error) => {
                self.socket_online = false;
                Err(error)
            }
        }
    }

    fn schedule_socket(&mut self) {
        if self.stopped || self.ended || self.reconnect_scheduled {
            return;
        }
        self.reconnect_scheduled = true;
        let delay = 1000u64 * (1 << self.socket_attempts.min(5));
        self.later(Duration::from_millis(delay.min(30_000)), Internal::Socket);
    }

    async fn reopen_socket(&mut self) {
        self.reconnect_scheduled = false;
        if self.stopped || self.ended {
            return;
        }
        if let Err(error) = self.open_socket().await {
            let message = error.to_string().to_ascii_lowercase();
            if message.contains("authorization") || message.contains("rejected") {
                self.reject_authentication("Join request is no longer available.");
                self.end("Session authorization is no longer valid. Keep this document open to copy unsaved content.").await;
            } else {
                self.socket_attempts += 1;
                self.schedule_socket();
            }
        }
    }

    fn reject_authentication(&mut self, message: &str) {
        if let Some(authentication) = self.authentication.take() {
            let _ = authentication.send(Err(NetError::from(message.to_owned())));
        }
    }

    async fn end(&mut self, reason: &str) {
        self.ended = true;
        self.pending.clear();
        self.publish_pending();
        self.close_all_links().await;
        self.notice(reason);
        self.emit(SessionEvent::ServiceOnline(false));
        self.emit(SessionEvent::Status(SessionStatus::Ended {
            reason: reason.to_owned(),
        }));
    }

    fn publish_pending(&self) {
        let mut pending: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| p.requires_approval)
            .map(|(id, p)| PendingGuest {
                id: id.clone(),
                name: p.name.clone(),
                deadline_ms: p.deadline,
            })
            .collect();
        pending.sort_by_key(|guest| guest.deadline_ms);
        self.emit(SessionEvent::Pending(pending));
    }

    /// Handles one socket message; errors are reported, never fatal.
    async fn receive(&mut self, message: Value) {
        if self.stopped || self.ended {
            return;
        }
        if let Err(error) = self.dispatch(message).await {
            let text = error.to_string();
            self.reject_authentication(&text);
            self.notice(text);
        }
    }

    async fn dispatch(&mut self, message: Value) -> Result<(), NetError> {
        let message = record(message)?;
        let kind = message.get("kind").and_then(Value::as_str).unwrap_or("");
        match kind {
            "admission-ended" if self.role == Role::Guest => {
                self.reject_authentication(
                    "Join request expired or was cancelled. Try joining again.",
                );
            }
            "ended" => {
                self.reject_authentication("The session ended before joining.");
                self.end("The server session ended or restarted. Your local document remains available to copy.").await;
            }
            "disconnected" => {
                self.socket_online = false;
                self.incoming = None;
                self.emit(SessionEvent::ServiceOnline(false));
                self.notice("Signaling disconnected. Healthy peer connections continue; reconnecting automatically.");
                self.schedule_socket();
            }
            "ready" => self.ready().await,
            "left" if self.role == Role::Host => {
                let id = identity(message.get("inviteId"))?;
                self.guest_left(&id).await;
            }
            "admitted" if self.role == Role::Host => {
                if message.contains_key("groupId") {
                    self.admit_group(&message).await?;
                }
            }
            "signal" => {
                let envelope = message.get("envelope").cloned().unwrap_or(Value::Null);
                let bootstrap = envelope.get("bootstrap") == Some(&Value::Bool(true));
                let envelope: veil_protocol::SignalEnvelope = serde_json::from_value(envelope)
                    .map_err(|_| NetError::from("Invalid signaling."))?;
                if bootstrap {
                    self.receive_bootstrap(envelope).await?;
                } else {
                    self.receive_signal(envelope).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn ready(&mut self) {
        self.send_join_request().await;
        if self.role == Role::Guest {
            let ids: Vec<_> = self.links.keys().cloned().collect();
            for id in ids {
                let client = self.client_id;
                let _ = self
                    .signal(&id, json!({"kind":"request","clientId":client}))
                    .await;
            }
        } else {
            let stalled: Vec<_> = self
                .links
                .iter()
                .filter(|(_, link)| !link.ready && link.connection.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            for id in stalled {
                if let Some(link) = self.links.get_mut(&id) {
                    link.retry_count = 0;
                }
                self.begin(&id, links::Phase::Direct, false).await;
            }
        }
    }

    async fn handle_internal(&mut self, event: Internal) {
        if self.stopped || self.ended {
            return;
        }
        match event {
            Internal::LinkTimer { invite, timer } => {
                let current = self
                    .links
                    .get(&invite)
                    .filter(|link| link.timer == timer)
                    .and_then(|link| link.connection.as_ref().map(|c| c.id.clone()));
                if let Some(connection) = current {
                    self.failed(&invite, &connection).await;
                }
            }
            Internal::Retry { invite, timer } => {
                let due = self.links.get(&invite).is_some_and(|l| l.timer == timer);
                if due && self.socket_online {
                    self.begin(&invite, links::Phase::Direct, false).await;
                }
            }
            Internal::Refresh { invite, refresh } => self.refresh_due(&invite, refresh).await,
            Internal::PendingExpired { id, deadline } => {
                if self
                    .pending
                    .get(&id)
                    .is_some_and(|p| p.deadline == deadline)
                {
                    let _ = self.reject_guest(&id).await;
                }
            }
            Internal::JoinRetry => self.send_join_request().await,
            Internal::Socket => self.reopen_socket().await,
            Internal::ReportPaths => self.report_paths().await,
            Internal::Candidate {
                invite,
                connection,
                candidate,
            } => self.send_candidate(&invite, &connection, candidate).await,
            Internal::LinkState {
                invite,
                connection,
                state,
            } => self.link_state(&invite, &connection, state).await,
        }
    }

    async fn handle_command(&mut self, command: Command) -> bool {
        match command {
            Command::ResetLink(reply) => {
                let _ = reply.send(self.enable_sharing(true).await);
            }
            Command::StopSharing(reply) => {
                let _ = reply.send(self.stop_sharing().await);
            }
            Command::SetJoinMode(mode, reply) => {
                let _ = reply.send(self.set_join_mode(mode).await);
            }
            Command::Approve(id, reply) => {
                let _ = reply.send(self.approve_guest(&id).await);
            }
            Command::Reject(id, reply) => {
                let _ = reply.send(self.reject_guest(&id).await);
            }
            Command::Rename(name) => self.rename(name).await,
            Command::Reconnect(reply) => {
                self.reconnect().await;
                let _ = reply.send(());
            }
            #[cfg(any(test, feature = "testing"))]
            Command::DropLinks(reply) => {
                let links: Vec<_> = self
                    .links
                    .values()
                    .filter_map(|link| link.connection.as_ref()?.link.clone())
                    .collect();
                for link in links {
                    link.close().await;
                }
                let _ = reply.send(());
            }
            Command::Close(reply) => {
                self.close().await;
                let _ = reply.send(());
                return false;
            }
        }
        true
    }

    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command>,
        mut internal: mpsc::UnboundedReceiver<Internal>,
    ) {
        let mut paths = tokio::time::interval(Duration::from_secs(30));
        paths.tick().await;
        loop {
            let message = async {
                match self.incoming.as_mut() {
                    Some(incoming) => incoming.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else {
                        self.close().await;
                        break;
                    };
                    if !self.handle_command(command).await {
                        break;
                    }
                }
                Some(event) = internal.recv() => self.handle_internal(event).await,
                message = message => match message {
                    Some(message) => self.receive(message).await,
                    None => {
                        self.incoming = None;
                        self.receive(json!({"kind":"disconnected"})).await;
                    }
                },
                _ = paths.tick() => self.report_paths().await,
            }
        }
    }

    async fn close(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.cancel.cancel();
        self.reject_authentication("Joining cancelled.");
        self.pending.clear();
        if !self.session_id.is_empty() && !self.ended {
            match self.role {
                Role::Host => {
                    let path = format!("/v2/sessions/{}", self.session_id);
                    let _ = self.request(&path, json!({}), Method::DELETE).await;
                }
                Role::Guest => {
                    let mut ids: Vec<String> = self.links.keys().cloned().collect();
                    ids.extend(self.bootstraps.keys().cloned());
                    ids.extend(self.group_guest_id.clone());
                    ids.sort();
                    ids.dedup();
                    for id in ids {
                        let body = json!({"sessionId": self.session_id, "inviteId": id});
                        let _ = self.post("/v2/leave", body).await;
                    }
                }
            }
        }
        self.transport.disconnect().await;
        self.close_all_links().await;
        self.links.clear();
        self.bootstraps.clear();
        self.groups.clear();
        self.emit(SessionEvent::ServiceOnline(false));
        self.emit(SessionEvent::Status(SessionStatus::Disconnected));
    }
}

/// Controls one sharing session. Dropping it closes the session.
pub struct SessionHandle {
    commands: mpsc::UnboundedSender<Command>,
    sync: Arc<DocSync>,
    cancel: Arc<Cancel>,
    events: broadcast::Sender<SessionEvent>,
}

type Started = (SessionHandle, broadcast::Receiver<SessionEvent>);

impl SessionHandle {
    /// Local-only measurements keyed by the remote document peer.
    pub async fn connection_stats(&self) -> HashMap<u64, crate::LinkStats> {
        self.sync.connection_stats().await
    }

    /// Starts hosting `doc` and publishes a short sharing link (see [`SessionEvent::Link`]).
    pub async fn share(
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        client: Arc<ServerClient>,
    ) -> Result<Started, NetError> {
        let transport = Arc::new(ServerTransport::new(client));
        Self::share_with(doc, cfg, transport, Options::default()).await
    }

    /// Joins a `veil://` share link with an empty `doc`.
    pub async fn join(
        link: &str,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        client: Arc<ServerClient>,
        confirm: Confirm,
    ) -> Result<Started, NetError> {
        let transport = Arc::new(ServerTransport::new(client));
        Self::join_with(link, doc, cfg, transport, confirm, Options::default()).await
    }

    fn spawn(
        actor: Actor,
        sync: Arc<DocSync>,
        internal: mpsc::UnboundedReceiver<Internal>,
    ) -> SessionHandle {
        let (commands, receiver) = mpsc::unbounded_channel();
        let handle = SessionHandle {
            commands,
            sync: sync.clone(),
            cancel: actor.cancel.clone(),
            events: actor.events.clone(),
        };
        let mut participants = sync.participants();
        // Presence refreshes on its own task, so this participant's entry may
        // already be in the watch and count as seen. Send the current list
        // first, or a host alone in a session never learns about itself.
        participants.mark_changed();
        let events = actor.events.clone();
        tokio::spawn(async move {
            while participants.changed().await.is_ok() {
                let list = participants.borrow_and_update().clone();
                let _ = events.send(SessionEvent::Participants(list));
            }
        });
        tokio::spawn(actor.run(receiver, internal));
        handle
    }

    pub(crate) async fn share_with(
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        transport: Arc<dyn SignalingTransport>,
        options: Options,
    ) -> Result<Started, NetError> {
        let server = veil_protocol::normalize_server(&cfg.server, options.development)?;
        let (events, receiver) = broadcast::channel(256);
        let (internal_tx, internal) = mpsc::unbounded_channel();
        let sync = Arc::new(DocSync::new(doc));
        sync.set_presence(presence(&cfg));
        let mut actor = Actor::new(
            Role::Host,
            server,
            &cfg,
            transport,
            sync.clone(),
            events,
            internal_tx,
            options,
            None,
        );
        let started = async {
            let capabilities = record(
                actor
                    .request("/v2/capabilities", json!({}), Method::GET)
                    .await?,
            )?;
            if capabilities.get("groupSharing") != Some(&json!(1))
                || capabilities.get("shortInvitations") != Some(&json!(1))
            {
                return Err(NetError::from("This server needs an update to support short sharing links. Update the server, then retry."));
            }
            actor.start_host().await?;
            actor.enable_sharing(false).await
        }
        .await;
        match started {
            Ok(link) => {
                actor.emit(SessionEvent::Link(Some(link)));
                actor.emit(SessionEvent::Status(SessionStatus::Connected));
                Ok((Self::spawn(actor, sync, internal), receiver))
            }
            Err(error) => {
                actor.close().await;
                Err(error)
            }
        }
    }

    pub(crate) async fn join_with(
        link: &str,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        transport: Arc<dyn SignalingTransport>,
        confirm: Confirm,
        options: Options,
    ) -> Result<Started, NetError> {
        let (events, receiver) = broadcast::channel(256);
        let (internal_tx, internal) = mpsc::unbounded_channel();
        let sync = Arc::new(DocSync::new(doc));
        sync.set_presence(presence(&cfg));
        let (group, short) = guest::resolve_link(link, transport.as_ref(), &options).await?;
        let mut actor = Actor::new(
            Role::Guest,
            group.server.clone(),
            &cfg,
            transport,
            sync.clone(),
            events,
            internal_tx,
            options,
            Some(confirm),
        );
        let (authenticated, waiting) = oneshot::channel();
        match actor.start_group_guest(group, short, authenticated).await {
            Ok(timeout) => {
                actor.emit(SessionEvent::Status(SessionStatus::Connecting));
                let handle = Self::spawn(actor, sync, internal);
                let outcome = tokio::time::timeout(timeout, waiting).await;
                let result = match outcome {
                    Ok(Ok(result)) => result,
                    Ok(Err(_)) => Err(NetError::from("Joining cancelled.")),
                    Err(_) => Err(NetError::from(if short {
                        "Join request expired. Try joining again."
                    } else {
                        "Host authentication timed out. Ask the host to keep Veil open and retry."
                    })),
                };
                match result {
                    Ok(()) => Ok((handle, receiver)),
                    Err(error) => {
                        handle.close_now().await;
                        Err(error)
                    }
                }
            }
            Err(error) => {
                actor.close().await;
                Err(error)
            }
        }
    }

    async fn call<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T, NetError>>) -> Command,
    ) -> Result<T, NetError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(command(reply))
            .map_err(|_| NetError::from("This sharing session has ended."))?;
        response
            .await
            .map_err(|_| NetError::from("This sharing session has ended."))?
    }

    /// Replaces the sharing link; pending requests are cancelled, admitted guests stay.
    pub async fn reset_link(&self) -> Result<String, NetError> {
        let link = self.call(Command::ResetLink).await?;
        let _ = self.events.send(SessionEvent::Link(Some(link.clone())));
        Ok(link)
    }

    /// Revokes the link; admitted guests stay connected.
    pub async fn stop_sharing(&self) -> Result<(), NetError> {
        self.call(Command::StopSharing).await?;
        let _ = self.events.send(SessionEvent::Link(None));
        Ok(())
    }

    pub async fn set_join_mode(&self, mode: JoinMode) -> Result<(), NetError> {
        self.call(|reply| Command::SetJoinMode(mode, reply)).await
    }

    pub async fn approve(&self, id: &str) -> Result<(), NetError> {
        let id = id.to_owned();
        self.call(|reply| Command::Approve(id, reply)).await
    }

    pub async fn reject(&self, id: &str) -> Result<(), NetError> {
        let id = id.to_owned();
        self.call(|reply| Command::Reject(id, reply)).await
    }

    pub fn rename(&self, name: &str) {
        let _ = self.commands.send(Command::Rename(name.to_owned()));
    }

    pub fn set_presence(&self, presence: LocalPresence) {
        self.sync.set_presence(presence);
    }

    /// Re-negotiates links after a network change.
    pub async fn reconnect(&self) {
        let (reply, done) = oneshot::channel();
        if self.commands.send(Command::Reconnect(reply)).is_ok() {
            let _ = done.await;
        }
    }

    async fn close_now(&self) {
        self.cancel.cancel();
        let (reply, done) = oneshot::channel();
        if self.commands.send(Command::Close(reply)).is_ok() {
            let _ = done.await;
        }
    }

    /// Ends the session. The document is owned by the caller and is never
    /// cleared here; `preserve_document` is accepted for API parity.
    pub async fn close(self, preserve_document: bool) {
        let _ = preserve_document;
        self.close_now().await;
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        let (reply, _) = oneshot::channel();
        let _ = self.commands.send(Command::Close(reply));
    }
}

fn presence(cfg: &ShareConfig) -> LocalPresence {
    LocalPresence {
        name: cfg.display_name.clone(),
        color: cfg.color.clone(),
        activity: crate::Activity::Document,
        cursor: None,
        markdown: None,
    }
}

/// Hooks for end-to-end tests; not part of the supported API.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub mod testing {
    use super::*;

    pub struct TestOptions {
        /// Advertised peer protocol generations.
        pub peer_protocols: Vec<u32>,
    }

    impl Default for TestOptions {
        fn default() -> Self {
            Self {
                peer_protocols: PEER_PROTOCOLS.to_vec(),
            }
        }
    }

    fn options(test: TestOptions) -> Options {
        Options {
            udp: crate::link::LOOPBACK,
            peer_protocols: test.peer_protocols,
            development: true,
        }
    }

    /// [`SessionHandle::share`] over loopback UDP with a local development server.
    pub async fn share(
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        client: Arc<ServerClient>,
        test: TestOptions,
    ) -> Result<Started, NetError> {
        let transport = Arc::new(ServerTransport::new(client));
        SessionHandle::share_with(doc, cfg, transport, options(test)).await
    }

    /// [`SessionHandle::join`] over loopback UDP with a local development server.
    pub async fn join(
        link: &str,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        client: Arc<ServerClient>,
        confirm: Confirm,
        test: TestOptions,
    ) -> Result<Started, NetError> {
        let transport = Arc::new(ServerTransport::new(client));
        SessionHandle::join_with(link, doc, cfg, transport, confirm, options(test)).await
    }

    /// Closes every peer connection, as if the network dropped them.
    pub async fn drop_links(handle: &SessionHandle) {
        let (reply, done) = oneshot::channel();
        if handle.commands.send(Command::DropLinks(reply)).is_ok() {
            let _ = done.await;
        }
    }
}
