//! Peer negotiation over encrypted signaling: offers, answers, trickled
//! candidates, direct→relay fallback, retries and relay credential renewal.
use super::{identity, now_ms, validate_sdp, Actor, Internal, SessionEvent, SessionStatus};
use crate::{IceServer, Link, LinkState, NetError, PathKind};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use veil_protocol::{random_secret, Role, SignalEnvelope};

pub(crate) const PRODUCTION: &[&str] = &["0.0.0.0:0"];
const DIRECT_TIMEOUT: Duration = Duration::from_millis(6_000);
const RELAY_TIMEOUT: Duration = Duration::from_millis(20_000);
const RELAY_REFRESH: Duration = Duration::from_millis(480_000);
const MIGRATION_INTERVAL_MS: u64 = 300_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Direct,
    Relay,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Direct => "direct",
            Phase::Relay => "relay",
        }
    }
}

/// One negotiated (or negotiating) WebRTC connection of a guest link.
pub(crate) struct Connection {
    pub id: String,
    pub link: Option<Arc<Link>>,
    pub sync_id: u64,
    /// Local candidates gathered before the offer/answer was sent.
    pub held: Option<Vec<Value>>,
}

impl Actor {
    fn peer_role(&self) -> Role {
        match self.role {
            Role::Host => Role::Guest,
            Role::Guest => Role::Host,
        }
    }

    fn active(&self, invite: &str) -> bool {
        !self.stopped && !self.ended && self.links.contains_key(invite)
    }

    fn current(&self, invite: &str, connection: &str) -> bool {
        self.active(invite)
            && self
                .links
                .get(invite)
                .and_then(|link| link.connection.as_ref())
                .is_some_and(|c| c.id == connection)
    }

    /// Seals and sends a signal on an established link.
    pub(super) async fn signal(&mut self, invite: &str, payload: Value) -> Result<(), NetError> {
        if !self.active(invite) {
            return Ok(());
        }
        if !self.socket_online {
            return Err("Signaling is unavailable; pending document edits remain local.".into());
        }
        let role = self.role;
        let link = self.links.get_mut(invite).expect("active link");
        let envelope = link.cipher.seal(role, link.generation, &payload)?;
        self.transport
            .send(serde_json::to_value(envelope).map_err(|_| "Invalid signaling.")?)
            .await
    }

    pub(super) async fn close_connection(&mut self, connection: Option<Connection>) {
        let Some(connection) = connection else {
            return;
        };
        self.sync.detach(connection.sync_id);
        if let Some(link) = connection.link {
            link.close().await;
        }
    }

    pub(super) async fn close_all_links(&mut self) {
        let mut closing = Vec::new();
        for link in self.links.values_mut() {
            link.timer += 1;
            link.refresh += 1;
            closing.extend(link.connection.take());
            closing.extend(link.previous.take());
        }
        for connection in closing {
            self.close_connection(Some(connection)).await;
        }
    }

    fn arm(&mut self, invite: &str, delay: Duration) {
        let Some(link) = self.links.get_mut(invite) else {
            return;
        };
        link.timer += 1;
        let timer = link.timer;
        self.later(
            delay,
            Internal::LinkTimer {
                invite: invite.to_owned(),
                timer,
            },
        );
    }

    fn clear_timer(&mut self, invite: &str) {
        if let Some(link) = self.links.get_mut(invite) {
            link.timer += 1;
        }
    }

    /// Watches a link's candidates and state, reporting them to the actor.
    fn watch_link(&self, invite: &str, connection: &str, link: &Arc<Link>) {
        let mut candidates = link.local_candidates();
        let internal = self.internal.clone();
        let (invite_id, connection_id) = (invite.to_owned(), connection.to_owned());
        tokio::spawn(async move {
            while let Some(candidate) = candidates.recv().await {
                let event = Internal::Candidate {
                    invite: invite_id.clone(),
                    connection: connection_id.clone(),
                    candidate,
                };
                if internal.send(event).is_err() {
                    break;
                }
            }
        });
        let mut state = link.state();
        let internal = self.internal.clone();
        let (invite_id, connection_id) = (invite.to_owned(), connection.to_owned());
        tokio::spawn(async move {
            loop {
                let current = *state.borrow_and_update();
                if current != LinkState::Connecting {
                    let _ = internal.send(Internal::LinkState {
                        invite: invite_id.clone(),
                        connection: connection_id.clone(),
                        state: current,
                    });
                }
                if matches!(current, LinkState::Failed | LinkState::Closed)
                    || state.changed().await.is_err()
                {
                    break;
                }
            }
        });
    }

    async fn servers(&mut self, invite: &str) -> Result<Vec<IceServer>, NetError> {
        let link = self.links.get(invite).ok_or("Connection setup failed.")?;
        if link.phase == Phase::Direct {
            return Ok(self.discovery.clone());
        }
        let body = json!({"sessionId": self.session_id, "inviteId": invite});
        let value = self.post("/v2/relay", body).await?;
        let invalid = || NetError::from("Invalid relay configuration.");
        let urls: Vec<String> = value
            .get("urls")
            .and_then(Value::as_array)
            .filter(|urls| urls.len() <= 8)
            .ok_or_else(invalid)?
            .iter()
            .map(|url| {
                url.as_str()
                    .filter(|url| valid_turn_url(url))
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            })
            .collect::<Result<_, _>>()?;
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|v| v.len() <= 256)
                .map(str::to_owned)
                .ok_or_else(invalid)
        };
        let (username, credential) = (text("username")?, text("credential")?);
        let expires = value
            .get("expiresAt")
            .and_then(Value::as_u64)
            .ok_or_else(invalid)?;
        if expires <= now_ms() {
            return Err(invalid());
        }
        let mut servers = self.discovery.clone();
        servers.push(IceServer {
            urls,
            username: Some(username),
            credential: Some(credential),
        });
        Ok(servers)
    }

    fn notice_phase(&self, phase: Phase, host: bool) {
        self.notice(match (phase, host) {
            (Phase::Relay, _) => "Trying a relay\u{2026}",
            (Phase::Direct, true) => "Connecting directly\u{2026}",
            (Phase::Direct, false) => "Connecting to host\u{2026}",
        });
    }

    /// Host: starts (or restarts) negotiation with a guest.
    pub(super) async fn begin(&mut self, invite: &str, phase: Phase, migrate: bool) {
        if !self.active(invite) || self.role != Role::Host || self.links[invite].remote_id.is_none()
        {
            return;
        }
        self.clear_timer(invite);
        let link = self.links.get_mut(invite).expect("active link");
        link.refresh += 1;
        let keep_previous = link.ready && migrate;
        let previous = link.connection.take();
        let (stale, kept) = if keep_previous {
            (link.previous.take(), previous)
        } else {
            (previous, link.previous.take())
        };
        link.previous = kept;
        link.migrating = migrate;
        link.phase = phase;
        link.ready = false;
        link.generation += 1;
        let generation = link.generation;
        let connection = random_secret(16);
        link.connection = Some(Connection {
            id: connection.clone(),
            link: None,
            sync_id: 0,
            held: Some(Vec::new()),
        });
        self.close_connection(stale).await;
        self.notice_phase(phase, true);
        if phase == Phase::Relay {
            self.arm(invite, RELAY_TIMEOUT);
        }
        let result = async {
            let servers = self.servers(invite).await?;
            if !self.current(invite, &connection) || self.links[invite].generation != generation {
                return Ok(None);
            }
            if phase == Phase::Direct {
                self.arm(invite, DIRECT_TIMEOUT);
            }
            let (link, offer) = Link::offer_on(
                servers,
                match phase {
                    Phase::Direct => crate::Phase::Direct,
                    Phase::Relay => crate::Phase::Relay,
                },
                self.options.udp,
            )
            .await?;
            Ok::<_, NetError>(Some((Arc::new(link), offer)))
        }
        .await;
        match result {
            Ok(Some((link, offer))) => {
                if !self.current(invite, &connection) || self.links[invite].generation != generation
                {
                    link.close().await;
                    return;
                }
                self.watch_link(invite, &connection, &link);
                if let Some(current) = self
                    .links
                    .get_mut(invite)
                    .and_then(|l| l.connection.as_mut())
                {
                    current.link = Some(link);
                }
                let client = self.client_id;
                let sent = self
                    .signal(
                        invite,
                        json!({"kind":"offer","phase":phase.as_str(),"connectionId":connection,
                            "clientId":client,"sdp":offer,"migrate":migrate}),
                    )
                    .await;
                if let Err(error) = sent {
                    self.setup_failed(invite, &connection, error).await;
                    return;
                }
                self.release_candidates(invite, &connection).await;
            }
            Ok(None) => {}
            Err(error) => self.setup_failed(invite, &connection, error).await,
        }
    }

    async fn setup_failed(&mut self, invite: &str, connection: &str, error: NetError) {
        if !self.current(invite, connection) {
            return;
        }
        if self.links[invite].previous.is_some() {
            self.cancel_migration(invite).await;
            self.notice("Replacement connection failed; the existing relay remains active.");
            return;
        }
        let taken = self
            .links
            .get_mut(invite)
            .and_then(|link| link.connection.take());
        self.close_connection(taken).await;
        self.notice(error.to_string());
        self.schedule_peer(invite);
    }

    /// Sends candidates held back until the offer or answer went out.
    async fn release_candidates(&mut self, invite: &str, connection: &str) {
        let held = self
            .links
            .get_mut(invite)
            .and_then(|link| link.connection.as_mut())
            .filter(|c| c.id == connection)
            .and_then(|c| c.held.take())
            .unwrap_or_default();
        for candidate in held {
            self.send_candidate(invite, connection, candidate).await;
        }
    }

    pub(super) async fn send_candidate(
        &mut self,
        invite: &str,
        connection: &str,
        candidate: Value,
    ) {
        if !self.current(invite, connection) {
            return;
        }
        if let Some(held) = self
            .links
            .get_mut(invite)
            .and_then(|link| link.connection.as_mut())
            .and_then(|c| c.held.as_mut())
        {
            held.push(candidate);
            return;
        }
        let payload = json!({"kind":"candidate","connectionId":connection,"candidate":candidate});
        if self.signal(invite, payload).await.is_err() && self.current(invite, connection) {
            self.notice(
                "Signaling is unavailable. Connection recovery will resume when the server returns.",
            );
        }
    }

    pub(super) async fn link_state(&mut self, invite: &str, connection: &str, state: LinkState) {
        if !self.current(invite, connection) {
            return;
        }
        match state {
            LinkState::Open => self.synced(invite, connection).await,
            LinkState::Failed | LinkState::Closed => self.failed(invite, connection).await,
            LinkState::Connecting => {}
        }
    }

    /// The data channel is open: start document sync and mark the link ready.
    async fn synced(&mut self, invite: &str, connection: &str) {
        let sync_id = self.next_link;
        self.next_link += 1;
        let relay = self.role == Role::Host;
        let link = self.links.get_mut(invite).expect("current link");
        let current = link.connection.as_mut().expect("current connection");
        let Some(transport) = current.link.clone() else {
            return;
        };
        current.sync_id = sync_id;
        link.timer += 1;
        link.ready = true;
        link.retry_count = 0;
        link.migrating = false;
        let previous = link.previous.take();
        self.sync.attach(sync_id, transport, relay);
        self.close_connection(previous).await;
        self.refresh_relay(invite);
        self.notice("Connected.");
        self.emit(SessionEvent::Status(SessionStatus::Connected));
        let _ = connection;
        self.later(Duration::from_millis(1_500), Internal::ReportPaths);
    }

    pub(super) async fn failed(&mut self, invite: &str, connection: &str) {
        if !self.current(invite, connection) {
            return;
        }
        self.clear_timer(invite);
        let (migrating, has_previous) = {
            let link = &self.links[invite];
            (link.migrating, link.previous.is_some())
        };
        if migrating && has_previous {
            let payload = json!({"kind":"cancel","connectionId":connection});
            if self.signal(invite, payload).await.is_err() {
                self.notice("Signaling unavailable; the existing relay remains active.");
            }
            self.cancel_migration(invite).await;
            return;
        }
        if self.role == Role::Guest {
            let taken = self.links.get_mut(invite).and_then(|l| {
                l.ready = false;
                l.connection.take()
            });
            self.close_connection(taken).await;
            let client = self.client_id;
            let _ = self
                .signal(
                    invite,
                    json!({"kind":"request","clientId":client,"restart":true}),
                )
                .await;
            return;
        }
        let link = self.links.get_mut(invite).expect("current link");
        let was_ready = link.ready;
        link.ready = false;
        if !was_ready && link.phase == Phase::Direct {
            self.begin(invite, Phase::Relay, false).await;
            return;
        }
        let taken = link.connection.take();
        self.close_connection(taken).await;
        if was_ready {
            self.begin(invite, Phase::Direct, false).await;
        } else {
            self.notice(
                "No working connection or relay capacity available. Unsent edits remain local.",
            );
            self.schedule_peer(invite);
        }
    }

    async fn cancel_migration(&mut self, invite: &str) {
        if !self.active(invite) {
            return;
        }
        let link = self.links.get_mut(invite).expect("active link");
        let replacement = link.connection.take();
        link.connection = link.previous.take();
        link.ready = link.connection.is_some();
        link.migrating = false;
        link.phase = Phase::Relay;
        link.timer += 1;
        self.close_connection(replacement).await;
        self.refresh_relay(invite);
    }

    pub(super) fn schedule_peer(&mut self, invite: &str) {
        if !self.active(invite) {
            return;
        }
        let link = self.links.get_mut(invite).expect("active link");
        link.timer += 1;
        link.retry_count += 1;
        if link.retry_count > 5 {
            return;
        }
        let delay = (1000u64 << link.retry_count).min(30_000);
        let timer = link.timer;
        self.later(
            Duration::from_millis(delay),
            Internal::Retry {
                invite: invite.to_owned(),
                timer,
            },
        );
    }

    fn refresh_relay(&mut self, invite: &str) {
        let Some(link) = self.links.get_mut(invite) else {
            return;
        };
        link.refresh += 1;
        if !link.ready || link.phase != Phase::Relay {
            return;
        }
        let refresh = link.refresh;
        self.later(
            RELAY_REFRESH,
            Internal::Refresh {
                invite: invite.to_owned(),
                refresh,
            },
        );
    }

    /// Renews TURN credentials with a new transport, only if the path is relayed.
    pub(super) async fn refresh_due(&mut self, invite: &str, refresh: u64) {
        let Some(link) = self.links.get(invite).filter(|l| l.refresh == refresh) else {
            return;
        };
        let path = match link.connection.as_ref().and_then(|c| c.link.clone()) {
            Some(link) => link.path().await,
            None => return,
        };
        if path != PathKind::Relay || self.role != Role::Host {
            return;
        }
        self.begin(invite, Phase::Relay, true).await;
    }

    async fn migrate(&mut self, invite: &str) {
        let Some(link) = self.links.get_mut(invite) else {
            return;
        };
        if !link.ready
            || link.phase != Phase::Relay
            || now_ms().saturating_sub(link.last_migration) < MIGRATION_INTERVAL_MS
        {
            return;
        }
        link.last_migration = now_ms();
        self.begin(invite, Phase::Direct, true).await;
    }

    /// Network changed: hosts migrate relayed links or restart stalled ones;
    /// guests ask the host to renegotiate.
    pub(super) async fn reconnect(&mut self) {
        if self.stopped || self.ended {
            return;
        }
        let ids: Vec<String> = self.links.keys().cloned().collect();
        for id in ids {
            let Some(link) = self.links.get_mut(&id) else {
                continue;
            };
            if self.role == Role::Host {
                if link.ready {
                    self.migrate(&id).await;
                } else if link.remote_id.is_some() {
                    link.retry_count = 0;
                    self.begin(&id, Phase::Direct, false).await;
                }
            } else {
                let (client, ready) = (self.client_id, link.ready);
                let _ = self
                    .signal(
                        &id,
                        json!({"kind":"request","clientId":client,"migrate":ready}),
                    )
                    .await;
            }
        }
    }

    pub(super) async fn report_paths(&mut self) {
        if self.role != Role::Host || self.stopped || self.ended || !self.socket_online {
            return;
        }
        let targets: Vec<_> = self
            .links
            .iter()
            .filter(|(_, link)| link.remote_id.is_some())
            .map(|(id, link)| {
                (
                    id.clone(),
                    link.connection.as_ref().and_then(|c| c.link.clone()),
                )
            })
            .collect();
        for (invite, link) in targets {
            let path = match link {
                Some(link) => match link.path().await {
                    PathKind::Relay => "relay",
                    PathKind::Direct | PathKind::Stun => "direct",
                    PathKind::Unknown => "checking",
                },
                None => "checking",
            };
            let body = json!({"sessionId": self.session_id, "inviteId": invite, "path": path});
            let _ = self.post("/v2/path", body).await;
        }
    }

    pub(super) async fn guest_left(&mut self, invite: &str) {
        self.forget_pending(invite);
        let Some(mut link) = self.links.remove(invite) else {
            return;
        };
        self.bootstraps.remove(invite);
        let (current, previous) = (link.connection.take(), link.previous.take());
        self.close_connection(current).await;
        self.close_connection(previous).await;
        if !self.links.values().any(|l| l.remote_id.is_some()) {
            self.notice("No guests connected. Waiting for someone to join.");
        }
    }

    /// Handles an encrypted signal on an established link.
    pub(super) async fn receive_signal(
        &mut self,
        envelope: SignalEnvelope,
    ) -> Result<(), NetError> {
        let invite = envelope.invite_id.clone();
        if !self.links.contains_key(&invite) {
            return Ok(());
        }
        let expected = self.peer_role();
        let payload = self
            .links
            .get_mut(&invite)
            .expect("known link")
            .cipher
            .open(&envelope, expected)?;
        let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("");
        let client = payload.get("clientId").and_then(Value::as_u64);
        let flag = |key: &str| payload.get(key) == Some(&Value::Bool(true));
        let link = &self.links[&invite];
        if kind == "request" && self.role == Role::Host {
            if flag("restart") && envelope.generation != link.generation {
                return Ok(());
            }
            if client != link.remote_id.map(u64::from) {
                return Err("Guest identity does not match authenticated signaling.".into());
            }
            if flag("migrate") {
                self.migrate(&invite).await;
            } else if flag("restart") || (!link.ready && link.connection.is_none()) {
                self.begin(&invite, Phase::Direct, false).await;
            }
            return Ok(());
        }
        if kind == "offer" && self.role == Role::Guest {
            let phase = match payload.get("phase").and_then(Value::as_str) {
                Some("direct") => Some(Phase::Direct),
                Some("relay") => Some(Phase::Relay),
                _ => None,
            };
            let (Some(phase), true, true) = (
                phase,
                envelope.generation > link.generation,
                client == Some(u64::from(link.invite.host_client_id)),
            ) else {
                return Err("Obsolete or invalid peer negotiation.".into());
            };
            let connection = identity(payload.get("connectionId"))?;
            let sdp = validate_sdp(payload.get("sdp"))?;
            let migrate = flag("migrate");
            self.answer(
                &invite,
                envelope.generation,
                connection,
                phase,
                migrate,
                sdp,
            )
            .await;
            return Ok(());
        }
        let connection = payload
            .get("connectionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if envelope.generation != link.generation
            || link.connection.as_ref().map(|c| c.id.as_str()) != Some(connection)
        {
            return Ok(());
        }
        let current = link.connection.as_ref().and_then(|c| c.link.clone());
        match kind {
            "answer" if self.role == Role::Host => {
                if client != link.remote_id.map(u64::from) {
                    return Err("Authenticated guest identity changed.".into());
                }
                let sdp = validate_sdp(payload.get("sdp"))?;
                if let Some(current) = current {
                    current.accept_answer(&sdp).await?;
                }
            }
            "candidate" => {
                let candidate = payload.get("candidate").cloned().unwrap_or(Value::Null);
                let valid = candidate
                    .get("candidate")
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.len() <= 4096);
                if !valid {
                    return Err("Invalid ICE candidate.".into());
                }
                if let Some(current) = current {
                    current.add_candidate(candidate).await?;
                }
            }
            "cancel" => self.cancel_migration(&invite).await,
            _ => {}
        }
        Ok(())
    }

    /// Guest: answers a host offer.
    async fn answer(
        &mut self,
        invite: &str,
        generation: u32,
        connection: String,
        phase: Phase,
        migrate: bool,
        sdp: String,
    ) {
        let link = self.links.get_mut(invite).expect("known link");
        link.timer += 1;
        link.refresh += 1;
        let keep_previous = link.ready && migrate;
        let previous = link.connection.take();
        let (stale, kept) = if keep_previous {
            (link.previous.take(), previous)
        } else {
            (previous, link.previous.take())
        };
        link.previous = kept;
        link.generation = generation;
        link.phase = phase;
        link.migrating = migrate;
        link.ready = false;
        link.connection = Some(Connection {
            id: connection.clone(),
            link: None,
            sync_id: 0,
            held: Some(Vec::new()),
        });
        self.close_connection(stale).await;
        self.notice_phase(phase, false);
        let result = async {
            let servers = self.servers(invite).await?;
            let rtc_phase = match phase {
                Phase::Direct => crate::Phase::Direct,
                Phase::Relay => crate::Phase::Relay,
            };
            Link::answer_on(servers, rtc_phase, &sdp, self.options.udp).await
        }
        .await;
        let (link, answer) = match result {
            Ok(created) => created,
            Err(error) => {
                self.notice(error.to_string());
                return;
            }
        };
        if !self.current(invite, &connection) {
            link.close().await;
            return;
        }
        let link = Arc::new(link);
        self.watch_link(invite, &connection, &link);
        if let Some(current) = self
            .links
            .get_mut(invite)
            .and_then(|l| l.connection.as_mut())
        {
            current.link = Some(link);
        }
        let client = self.client_id;
        let _ = self
            .signal(
                invite,
                json!({"kind":"answer","connectionId":connection,"clientId":client,"sdp":answer}),
            )
            .await;
        self.release_candidates(invite, &connection).await;
    }
}

fn valid_turn_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("turns:")
        .or_else(|| url.strip_prefix("turn:"))
    else {
        return false;
    };
    let (host, query) = match rest.split_once('?') {
        Some((host, query)) => (host, Some(query)),
        None => (rest, None),
    };
    !host.is_empty()
        && !host.contains(|c: char| c.is_whitespace() || c == '@' || c == '/' || c == '?')
        && query.is_none_or(|q| q == "transport=udp" || q == "transport=tcp")
}

#[cfg(test)]
mod tests {
    #[test]
    fn turn_urls_match_the_typescript_rule() {
        for url in [
            "turn:relay.example:3478",
            "turns:relay.example:5349?transport=tcp",
        ] {
            assert!(super::valid_turn_url(url), "{url}");
        }
        for url in [
            "stun:x",
            "turn:",
            "turn:a b",
            "turn:u@h",
            "turn:h?transport=sctp",
            "turn:h/p",
        ] {
            assert!(!super::valid_turn_url(url), "{url}");
        }
    }
}
