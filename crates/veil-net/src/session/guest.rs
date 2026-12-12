//! Guest side: resolving a share link, compatibility preflight, admission and
//! verifying the host's signed handshake.
use super::{
    now_ms, record, stun_servers, token, Actor, Bootstrap, Internal, Options, PeerState,
    SignalingTransport,
};
use crate::NetError;
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::time::Duration;
use tokio::sync::oneshot;
use veil_protocol::{
    client_compatibility, create_exchange, decrypt_short_invitation, establish_link,
    invitation_keys, link_invitation, parse_share_link, random_secret, share_admission,
    short_link_lookup, verify_admission_status, verify_compatibility, verify_handshake,
    AdmissionState, AdmissionStatus, ClientCompatibility, ParsedLink, Role, ShareHandshake,
    ShareInvitation, SignalCipher, SignalEnvelope,
};

const JOIN_RETRY: Duration = Duration::from_secs(2);

fn capabilities_supported(value: &Value, key: &str) -> bool {
    value.get(key) == Some(&json!(1))
}

/// Parses a `veil://` link; short links are resolved through the server.
pub(super) async fn resolve_link(
    link: &str,
    transport: &dyn SignalingTransport,
    options: &Options,
) -> Result<(ShareInvitation, bool), NetError> {
    let link = link.trim();
    if !link.starts_with("veil://") {
        return Err("Invalid Veil link.".into());
    }
    match parse_share_link(link, options.development)? {
        ParsedLink::Full(group) => Ok((group, false)),
        ParsedLink::Short(short) => {
            let capabilities = transport
                .request(
                    &short.server,
                    "/v2/capabilities",
                    Method::GET,
                    json!({}),
                    None,
                )
                .await?;
            if !capabilities_supported(&capabilities, "shortInvitations") {
                return Err("This server needs an update to support short sharing links.".into());
            }
            let (reference, lookup) = short_link_lookup(&short)?;
            let record = transport
                .request(
                    &short.server,
                    "/v3/invitations/resolve",
                    Method::POST,
                    json!({"reference": reference, "lookup": lookup}),
                    None,
                )
                .await?;
            Ok((
                decrypt_short_invitation(&short, &record, options.development)?,
                true,
            ))
        }
    }
}

fn host_compatibility(value: Option<&Value>) -> Result<Option<ClientCompatibility>, NetError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(client_compatibility(value)?)),
    }
}

impl Actor {
    async fn preflight(&mut self, group: &ShareInvitation) -> Result<(), NetError> {
        self.prepare_compatibility().await?;
        let mut host = None;
        if self.compatibility_extension {
            let body = self.compatibility_body(json!({
                "sessionId": group.session_id,
                "admission": share_admission(group),
                "groupId": group.group_id,
            }));
            let data = self.post("/v3/compatibility", body).await?;
            if data.get("hostClientId").and_then(Value::as_u64) != Some(group.host_client_id.into())
            {
                return Err("Server substituted the invited host identity.".into());
            }
            let selected = |key: &str, supported: &[u32]| {
                data.get(key)
                    .and_then(Value::as_u64)
                    .is_some_and(|v| supported.iter().any(|s| u64::from(*s) == v))
            };
            if !selected("serverProtocol", &self.client.server_protocols)
                || !selected("peerProtocol", &self.client.peer_protocols)
            {
                return Err(
                    "The server selected an unsupported protocol. Update Veil or the server."
                        .into(),
                );
            }
            host = host_compatibility(data.get("hostCompatibility"))?;
        }
        self.approve_host(host.as_ref(), false).await?;
        self.expected_host = Some(host);
        Ok(())
    }

    /// Registers as a guest and opens signaling. Returns how long to wait for
    /// the host's authenticated handshake.
    pub(super) async fn start_group_guest(
        &mut self,
        group: ShareInvitation,
        short: bool,
        authenticated: oneshot::Sender<Result<(), NetError>>,
    ) -> Result<Duration, NetError> {
        self.client_id = super::random_client_id(group.host_client_id);
        self.preflight(&group).await?;
        let invite_id = random_secret(16);
        let exchange = create_exchange();
        let mut body = json!({
            "sessionId": group.session_id,
            "groupId": group.group_id,
            "admission": share_admission(&group),
            "inviteId": invite_id,
            "clientId": self.client_id,
            "guestPublic": exchange.public_key,
        });
        if short {
            body["approvalProtocol"] = json!(1);
        }
        let body = self.compatibility_body(body);
        let data = self.post("/v3/join", body).await?;
        self.ticket = token(data.get("ticket"))?;
        self.session_id = group.session_id.clone();
        self.discovery = stun_servers(data.get("stunUrls"))?;
        let invite = link_invitation(&group, &invite_id);
        let keys = invitation_keys(&invite);
        self.group_guest_id = Some(invite_id.clone());
        self.bootstraps.insert(
            invite_id,
            Bootstrap {
                remote_id: group.host_client_id,
                cipher: SignalCipher::new(invite, keys),
                exchange_public: exchange.public_key.clone(),
                exchange: Some(exchange),
                group: group.clone(),
                handshake: None,
                signature: None,
                compatibility_signature: None,
            },
        );
        if data.get("hostClientId").and_then(Value::as_u64) != Some(group.host_client_id.into()) {
            return Err("Server substituted the invited host identity.".into());
        }
        if self.compatibility_extension {
            let host = host_compatibility(data.get("hostCompatibility"))?;
            let changed = self.expected_host.as_ref() != Some(&host);
            self.approve_host(host.as_ref(), changed).await?;
            self.expected_host = Some(host);
        }
        let wait = Duration::from_millis(if short { 120_000 } else { 30_000 });
        self.join_retry_deadline = now_ms() + wait.as_millis() as u64;
        self.authentication = Some(authenticated);
        self.open_socket().await?;
        Ok(wait)
    }

    /// Re-sends a fresh encrypted handshake request until admitted: the server
    /// drops signals to an offline host.
    pub(super) async fn send_join_request(&mut self) {
        let Some(id) = self.group_guest_id.clone() else {
            return;
        };
        if self.stopped
            || self.ended
            || self.links.contains_key(&id)
            || now_ms() >= self.join_retry_deadline
        {
            return;
        }
        if self.socket_online {
            let name: String = self.name.trim().chars().take(80).collect();
            let payload = json!({"kind":"handshake","clientId":self.client_id,"name":name});
            // A transient failure must not abort admission; retry within the deadline.
            let _ = self.bootstrap_send(&id, payload).await;
        }
        self.later(JOIN_RETRY, Internal::JoinRetry);
    }

    /// Uses a new display name for join requests the host may still be deciding on.
    pub(super) async fn rename(&mut self, name: String) {
        if name == self.name {
            return;
        }
        self.name = name;
        if self.role == Role::Guest && self.socket_online {
            self.send_join_request().await;
        }
    }

    pub(super) async fn receive_bootstrap(
        &mut self,
        envelope: SignalEnvelope,
    ) -> Result<(), NetError> {
        let id = envelope.invite_id.clone();
        if envelope.generation != 0 {
            return Ok(());
        }
        let expected = match self.role {
            Role::Host => Role::Guest,
            Role::Guest => Role::Host,
        };
        let Some(bootstrap) = self.bootstraps.get_mut(&id) else {
            return Ok(());
        };
        let payload = record(bootstrap.cipher.open(&envelope, expected)?)?;
        match self.role {
            Role::Host => self.host_bootstrap(&id, &payload).await,
            Role::Guest => self.guest_bootstrap(&id, &payload).await,
        }
    }

    async fn guest_bootstrap(
        &mut self,
        id: &str,
        payload: &Map<String, Value>,
    ) -> Result<(), NetError> {
        if self.links.contains_key(id) {
            return Ok(());
        }
        let bootstrap = &self.bootstraps[id];
        if let Some(status) = payload.get("status") {
            let state = match status.get("state").and_then(Value::as_str) {
                Some("waiting") => AdmissionState::Waiting,
                Some("rejected") => AdmissionState::Rejected,
                _ => return Err("Invalid host approval status.".into()),
            };
            let (Some(deadline), Some(signature)) = (
                status
                    .get("deadline")
                    .and_then(Value::as_u64)
                    .filter(|d| *d <= 9_007_199_254_740_991),
                payload.get("signature").and_then(Value::as_str),
            ) else {
                return Err("Invalid host approval status.".into());
            };
            let status = AdmissionStatus {
                version: 1,
                session_id: self.session_id.clone(),
                group_id: bootstrap.group.group_id.clone(),
                invite_id: id.to_owned(),
                host_client_id: bootstrap.remote_id,
                guest_client_id: self.client_id,
                guest_public: bootstrap.exchange_public.clone(),
                state,
                deadline,
            };
            verify_admission_status(&bootstrap.group, &status, signature)?;
            if state == AdmissionState::Rejected {
                self.reject_authentication("The host declined this join request.");
            } else {
                self.notice("Waiting for the host to approve your request.");
            }
            return Ok(());
        }
        let host_exchange = payload
            .get("handshake")
            .and_then(|h| h.get("hostExchange"))
            .and_then(Value::as_str);
        let signature = payload.get("signature").and_then(Value::as_str);
        let (Some(host_exchange), Some(signature)) = (host_exchange, signature) else {
            return Err("Invalid host handshake.".into());
        };
        // Rebuild the transcript from locally expected identities and keys.
        let handshake = ShareHandshake {
            version: 1,
            session_id: self.session_id.clone(),
            group_id: bootstrap.group.group_id.clone(),
            invite_id: id.to_owned(),
            host_client_id: bootstrap.remote_id,
            guest_client_id: self.client_id,
            guest_public: bootstrap.exchange_public.clone(),
            host_exchange: host_exchange.to_owned(),
        };
        verify_handshake(&bootstrap.group, &handshake, signature)?;
        self.join_retry_deadline = 0;
        let host = match payload.get("hostCompatibility") {
            Some(value) => {
                let host = client_compatibility(value)?;
                let signature = payload
                    .get("compatibilitySignature")
                    .and_then(Value::as_str)
                    .ok_or("Missing host compatibility signature.")?;
                verify_compatibility(&bootstrap.group, &handshake, &host, signature)?;
                Some(host)
            }
            None if matches!(self.expected_host, Some(Some(_))) => {
                return Err(
                    "The host did not authenticate its advertised compatibility information."
                        .into(),
                );
            }
            None => None,
        };
        // No document negotiation has started; confirmation has no timeout.
        let changed = matches!(&self.expected_host, Some(Some(_)))
            && self.expected_host.as_ref() != Some(&host);
        self.approve_host(host.as_ref(), changed).await?;
        if self.stopped {
            return Ok(());
        }
        let bootstrap = self.bootstraps.get_mut(id).expect("guest bootstrap");
        let exchange = bootstrap.exchange.take().ok_or("Invalid host handshake.")?;
        let (invite, keys) = establish_link(
            &bootstrap.group,
            &handshake,
            exchange,
            &handshake.host_exchange,
            now_ms(),
        )?;
        let remote = bootstrap.remote_id;
        self.links
            .insert(id.to_owned(), PeerState::new(invite, keys, Some(remote)));
        let client = self.client_id;
        self.signal(id, json!({"kind":"request","clientId":client}))
            .await?;
        if let Some(authentication) = self.authentication.take() {
            let _ = authentication.send(Ok(()));
        }
        Ok(())
    }
}
