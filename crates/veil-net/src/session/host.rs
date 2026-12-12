//! Host side: session registration, the reusable sharing link, and admission.
use super::{
    identity, now_ms, record, stun_servers, token, Actor, Bootstrap, Internal, JoinMode, PeerState,
    Pending,
};
use crate::NetError;
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::time::Duration;
use veil_protocol::{
    create_exchange, create_share_identity, encrypt_short_invitation, establish_link,
    invitation_keys, link_invitation, random_secret, sha256_hex, share_admission,
    sign_admission_status, sign_compatibility, sign_handshake, AdmissionState, AdmissionStatus,
    Role, ShareHandshake, ShareInvitation, SignalCipher,
};

const APPROVAL_WINDOW_MS: u64 = 120_000;
const MAX_PENDING: usize = 128;

impl Actor {
    pub(super) async fn start_host(&mut self) -> Result<(), NetError> {
        self.prepare_compatibility().await?;
        let body = self.compatibility_body(json!({"clientId": self.client_id}));
        let data = self.post("/v2/sessions", body).await?;
        self.ticket = token(data.get("ticket"))?;
        self.session_id = identity(data.get("sessionId"))?;
        self.discovery = stun_servers(data.get("stunUrls"))?;
        self.open_socket().await
    }

    /// Creates (or with `reset`, replaces) the short sharing link.
    pub(super) async fn enable_sharing(&mut self, reset: bool) -> Result<String, NetError> {
        if self.role != Role::Host || self.stopped || self.ended {
            return Err("Only an active host can share.".into());
        }
        if !self.sharing_link.is_empty() && !reset {
            return Ok(self.sharing_link.clone());
        }
        let capabilities = record(
            self.request("/v2/capabilities", json!({}), Method::GET)
                .await?,
        )?;
        if capabilities.get("groupSharing") != Some(&json!(1))
            || capabilities.get("shortInvitations") != Some(&json!(1))
        {
            return Err("This server needs an update to support short sharing links. Update the server, then retry.".into());
        }
        let signing = create_share_identity();
        let invite = ShareInvitation {
            version: 4,
            server: self.server.clone(),
            session_id: self.session_id.clone(),
            group_id: random_secret(16),
            secret: random_secret(32),
            host_client_id: self.client_id,
            host_public: signing.public_key.clone(),
        };
        let (link, short) = encrypt_short_invitation(&invite);
        let group_id = invite.group_id.clone();
        let admission_hash = sha256_hex(&share_admission(&invite));
        let previous = self.active_group.replace(group_id.clone());
        // Store before registration so an immediately admitted guest finds its key.
        self.groups.insert(group_id.clone(), (invite, signing));
        let path = format!("/v3/sessions/{}/sharing", self.session_id);
        let body =
            json!({"groupId": group_id, "admissionHash": admission_hash, "shortInvitation": short});
        if let Err(error) = self.post(&path, body).await {
            self.groups.remove(&group_id);
            self.active_group = previous;
            return Err(error);
        }
        let stale: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| p.group_id != group_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            self.forget_pending(&id);
        }
        self.publish_pending();
        self.sharing_link = link;
        Ok(self.sharing_link.clone())
    }

    pub(super) async fn stop_sharing(&mut self) -> Result<(), NetError> {
        let path = format!("/v3/sessions/{}/sharing", self.session_id);
        self.request(&path, json!({}), Method::DELETE).await?;
        self.sharing_link.clear();
        self.active_group = None;
        let ids: Vec<String> = self.pending.keys().cloned().collect();
        for id in ids {
            self.forget_pending(&id);
        }
        self.publish_pending();
        Ok(())
    }

    pub(super) async fn set_join_mode(&mut self, mode: JoinMode) -> Result<(), NetError> {
        if self.role != Role::Host {
            return Err("Invalid host join mode.".into());
        }
        self.mode = mode;
        if mode != JoinMode::Auto {
            return Ok(());
        }
        let mut ready = Vec::new();
        for (id, pending) in self.pending.iter_mut() {
            pending.requires_approval = false;
            // Unseen guests auto-join once their encrypted handshake arrives.
            if pending.requested {
                ready.push(id.clone());
            }
        }
        self.publish_pending();
        let mut failure = None;
        for id in ready {
            if let Err(error) = self.approve_guest(&id).await {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub(super) fn forget_pending(&mut self, id: &str) {
        self.pending.remove(id);
        if !self.links.contains_key(id) {
            self.bootstraps.remove(id);
        }
    }

    async fn decline(&self, id: &str) {
        let body = json!({"sessionId": self.session_id, "inviteId": id, "approve": false});
        let _ = self.post("/v3/admission/decision", body).await;
    }

    /// A guest registered on the server with the current link.
    pub(super) async fn admit_group(
        &mut self,
        message: &Map<String, Value>,
    ) -> Result<(), NetError> {
        let id = identity(message.get("inviteId"))?;
        let group_id = identity(message.get("groupId"))?;
        if self.links.contains_key(&id) || self.active_group.as_deref() != Some(&group_id) {
            return Ok(());
        }
        let client = message
            .get("clientId")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|client| *client != self.client_id);
        let guest_public = message.get("guestPublic").and_then(Value::as_str);
        let (Some(client), Some(guest_public), Some((group, _))) =
            (client, guest_public, self.groups.get(&group_id))
        else {
            return Err("Invalid group admission.".into());
        };
        if let Some(waiting) = self.pending.get(&id) {
            if waiting.client_id != client
                || waiting.guest_public != guest_public
                || waiting.group_id != group_id
            {
                return Err("Server substituted a pending guest.".into());
            }
            return Ok(());
        }
        if self.pending.len() >= MAX_PENDING {
            self.decline(&id).await;
            return Ok(());
        }
        let exchange = create_exchange();
        let invite = link_invitation(group, &id);
        let keys = invitation_keys(&invite);
        self.bootstraps.insert(
            id.clone(),
            Bootstrap {
                group: group.clone(),
                cipher: SignalCipher::new(invite, keys),
                exchange_public: exchange.public_key.clone(),
                exchange: Some(exchange),
                remote_id: client,
                handshake: None,
                signature: None,
                compatibility_signature: None,
            },
        );
        let deadline = now_ms() + APPROVAL_WINDOW_MS;
        self.later(
            Duration::from_millis(APPROVAL_WINDOW_MS),
            Internal::PendingExpired {
                id: id.clone(),
                deadline,
            },
        );
        let requires_approval = self.mode == JoinMode::Approval;
        self.pending.insert(
            id.clone(),
            Pending {
                client_id: client,
                guest_public: guest_public.to_owned(),
                group_id,
                name: "Guest".into(),
                deadline,
                requires_approval,
                requested: false,
            },
        );
        if requires_approval {
            self.publish_pending();
            self.send_pending_status(&id, AdmissionState::Waiting).await;
        }
        Ok(())
    }

    fn pending_status(&self, id: &str, state: AdmissionState) -> Option<Value> {
        let pending = self.pending.get(id)?;
        let bootstrap = self.bootstraps.get(id)?;
        let (_, signing) = self.groups.get(&bootstrap.group.group_id)?;
        let status = AdmissionStatus {
            version: 1,
            session_id: self.session_id.clone(),
            group_id: bootstrap.group.group_id.clone(),
            invite_id: id.to_owned(),
            host_client_id: self.client_id,
            guest_client_id: bootstrap.remote_id,
            guest_public: pending.guest_public.clone(),
            state,
            deadline: pending.deadline,
        };
        let signature = sign_admission_status(signing, &status);
        Some(json!({"status": status, "signature": signature}))
    }

    async fn send_pending_status(&mut self, id: &str, state: AdmissionState) {
        if let Some(payload) = self.pending_status(id, state) {
            let _ = self.bootstrap_send(id, payload).await;
        }
    }

    /// Sends a pre-admission envelope (generation 0, `bootstrap: true`).
    pub(super) async fn bootstrap_send(
        &mut self,
        id: &str,
        payload: Value,
    ) -> Result<(), NetError> {
        let role = self.role;
        let Some(bootstrap) = self.bootstraps.get_mut(id) else {
            return Ok(());
        };
        if self.stopped || self.ended {
            return Ok(());
        }
        let envelope = bootstrap.cipher.seal(role, 0, &payload)?;
        let mut value = serde_json::to_value(envelope).map_err(|_| "Invalid signaling.")?;
        value["bootstrap"] = Value::Bool(true);
        self.transport.send(value).await
    }

    pub(super) async fn reject_guest(&mut self, id: &str) -> Result<(), NetError> {
        if self.role != Role::Host || !self.pending.contains_key(id) {
            return Ok(());
        }
        let role = self.role;
        let payload = self.pending_status(id, AdmissionState::Rejected);
        let rejection = match (payload, self.bootstraps.get_mut(id)) {
            (Some(payload), Some(bootstrap)) => {
                let envelope = bootstrap.cipher.seal(role, 0, &payload)?;
                let mut value = serde_json::to_value(envelope).map_err(|_| "Invalid signaling.")?;
                value["bootstrap"] = Value::Bool(true);
                Some(value)
            }
            _ => None,
        };
        let mut body = json!({"sessionId": self.session_id, "inviteId": id, "approve": false});
        if let Some(rejection) = rejection {
            body["rejection"] = rejection;
        }
        let result = self.post("/v3/admission/decision", body).await.map(|_| ());
        self.forget_pending(id);
        self.publish_pending();
        result
    }

    pub(super) async fn approve_guest(&mut self, id: &str) -> Result<(), NetError> {
        if self.role != Role::Host {
            return Ok(());
        }
        let valid = self.pending.get(id).is_some_and(|p| p.deadline > now_ms())
            && self.bootstraps.contains_key(id);
        if !valid {
            return self.reject_guest(id).await;
        }
        let body = json!({"sessionId": self.session_id, "inviteId": id, "approve": true});
        if let Err(error) = self.post("/v3/admission/decision", body).await {
            if self.pending.get(id).is_some_and(|p| p.deadline <= now_ms()) {
                self.decline(id).await;
                self.forget_pending(id);
                self.publish_pending();
            }
            return Err(error);
        }
        let result = self.admit_approved(id);
        match result {
            Ok(Some(payload)) => {
                self.publish_pending();
                self.bootstrap_send(id, payload).await
            }
            Ok(None) => {
                self.decline(id).await;
                Ok(())
            }
            Err(error) => {
                self.decline(id).await;
                self.forget_pending(id);
                self.publish_pending();
                Err(error)
            }
        }
    }

    /// Signs the handshake for an approved guest and creates its link.
    /// Returns the handshake payload, or `None` if the request went stale.
    fn admit_approved(&mut self, id: &str) -> Result<Option<Value>, NetError> {
        let still_valid = self.pending.get(id).is_some_and(|p| {
            p.deadline > now_ms() && self.active_group.as_deref() == Some(p.group_id.as_str())
        });
        if self.stopped || self.ended || !still_valid {
            return Ok(None);
        }
        let pending = self.pending.get(id).expect("validated pending guest");
        let bootstrap = self.bootstraps.get_mut(id).expect("validated bootstrap");
        let (group, signing) = self
            .groups
            .get(&bootstrap.group.group_id)
            .expect("active group");
        let handshake = ShareHandshake {
            version: 1,
            session_id: self.session_id.clone(),
            group_id: bootstrap.group.group_id.clone(),
            invite_id: id.to_owned(),
            host_client_id: self.client_id,
            guest_client_id: pending.client_id,
            guest_public: pending.guest_public.clone(),
            host_exchange: bootstrap.exchange_public.clone(),
        };
        let exchange = bootstrap
            .exchange
            .take()
            .ok_or("Invalid group admission.")?;
        let (invite, keys) = establish_link(
            group,
            &handshake,
            exchange,
            &handshake.guest_public,
            now_ms(),
        )?;
        let signature = sign_handshake(signing, &handshake);
        let compatibility_signature = sign_compatibility(signing, &handshake, &self.client);
        bootstrap.handshake = Some(handshake.clone());
        bootstrap.signature = Some(signature);
        bootstrap.compatibility_signature = Some(compatibility_signature);
        let payload = self.handshake_payload(id);
        self.links.insert(
            id.to_owned(),
            PeerState::new(invite, keys, Some(handshake.guest_client_id)),
        );
        self.pending.remove(id);
        Ok(payload)
    }

    pub(super) fn handshake_payload(&self, id: &str) -> Option<Value> {
        let bootstrap = self.bootstraps.get(id)?;
        Some(json!({
            "handshake": bootstrap.handshake.as_ref()?,
            "signature": bootstrap.signature.as_ref()?,
            "hostCompatibility": self.client,
            "compatibilitySignature": bootstrap.compatibility_signature.as_ref()?,
        }))
    }

    /// Host: a guest's handshake request (generation 0) arrived.
    pub(super) async fn host_bootstrap(
        &mut self,
        id: &str,
        payload: &Map<String, Value>,
    ) -> Result<(), NetError> {
        let remote = self.bootstraps.get(id).map(|b| b.remote_id);
        if payload.get("clientId").and_then(Value::as_u64) != remote.map(u64::from)
            || payload.get("kind").and_then(Value::as_str) != Some("handshake")
        {
            return Err("Invalid handshake request.".into());
        }
        if let Some(pending) = self.pending.get_mut(id) {
            pending.requested = true;
            if let Some(name) = payload.get("name").and_then(Value::as_str) {
                let name: String = name.trim().chars().take(80).collect();
                pending.name = if name.is_empty() {
                    "Guest".into()
                } else {
                    name
                };
            }
            if pending.requires_approval {
                self.publish_pending();
                self.send_pending_status(id, AdmissionState::Waiting).await;
                return Ok(());
            }
            return self.approve_guest(id).await;
        }
        // Already approved: the guest missed the handshake, so resend it.
        if let Some(payload) = self.handshake_payload(id) {
            self.bootstrap_send(id, payload).await?;
        }
        Ok(())
    }
}
