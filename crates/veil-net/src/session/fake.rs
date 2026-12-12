//! An in-process stand-in for `veil-server` with the same routing, admission
//! and socket rules (see `src/lib.rs` in `ahmad-fatayerji/veil-server`):
//! pending invites accept only bootstrap generation-0 envelopes, roles must
//! match the ticket, nonces are 16 characters, and a socket that breaks a
//! rule is closed. The real server runs in `tests/session.rs`.
use super::SignalingTransport;
use crate::NetError;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;
use veil_protocol::{random_secret, sha256_hex, ClientCompatibility};

const SIGNALS_PER_SECOND: usize = 120;

struct Invite {
    client_id: u32,
    guest_ticket: String,
    pending: bool,
    group_id: String,
    guest_public: String,
}

struct Room {
    host_ticket: String,
    host_client_id: u32,
    host_compatibility: Option<ClientCompatibility>,
    sharing: Option<(String, String, Option<Value>)>, // group, admission hash, short record
    invites: HashMap<String, Invite>,
}

#[derive(Default)]
struct State {
    rooms: HashMap<String, Room>,
    sockets: HashMap<String, mpsc::Sender<Value>>,
    rates: HashMap<String, Vec<Instant>>,
    /// Requests seen, as "METHOD path".
    log: Vec<String>,
}

#[derive(Default)]
pub(crate) struct FakeServer {
    state: Mutex<State>,
}

fn denied() -> NetError {
    "Server authorization rejected or session ended.".into()
}

fn common(a: &[u32], b: &[u32]) -> Option<u32> {
    a.iter().filter(|g| b.contains(g)).max().copied()
}

impl FakeServer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn transport(self: &Arc<Self>) -> Arc<FakeTransport> {
        Arc::new(FakeTransport {
            server: self.clone(),
            ticket: Mutex::new(None),
        })
    }

    pub fn requests(&self, path: &str) -> usize {
        let state = self.state.lock().unwrap();
        state.log.iter().filter(|line| line.ends_with(path)).count()
    }

    fn deliver(state: &State, ticket: &str, message: Value) {
        if let Some(socket) = state.sockets.get(ticket) {
            let _ = socket.try_send(message);
        }
    }

    fn admitted(id: &str, invite: &Invite) -> Value {
        json!({"kind":"admitted","inviteId":id,"clientId":invite.client_id,
            "groupId":invite.group_id,"guestPublic":invite.guest_public})
    }

    /// Ends a guest's admission: the guest hears `admission-ended`, the host `left`.
    fn remove_guest(state: &mut State, session: &str, id: &str) {
        let Some(room) = state.rooms.get_mut(session) else {
            return;
        };
        let host = room.host_ticket.clone();
        if let Some(invite) = room.invites.remove(id) {
            Self::deliver(
                state,
                &invite.guest_ticket,
                json!({"kind":"admission-ended"}),
            );
        }
        Self::deliver(state, &host, json!({"kind":"left","inviteId":id}));
    }

    fn cancel_pending(state: &mut State, session: &str) {
        let pending: Vec<String> = state.rooms[session]
            .invites
            .iter()
            .filter(|(_, i)| i.pending)
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending {
            Self::remove_guest(state, session, &id);
        }
    }

    /// `Some(None)` for the host ticket, `Some(Some(invite))` for a guest.
    fn authorize(room: &Room, ticket: Option<&str>) -> Option<Option<String>> {
        let ticket = ticket?;
        if ticket == room.host_ticket {
            return Some(None);
        }
        room.invites
            .iter()
            .find(|(_, i)| i.guest_ticket == ticket)
            .map(|(id, _)| Some(id.clone()))
    }

    fn check_pair(
        host: Option<&ClientCompatibility>,
        guest: Option<&ClientCompatibility>,
    ) -> Result<(u32, u32), NetError> {
        let legacy = [1u32];
        let host = host.map_or(&legacy[..], |c| &c.peer_protocols);
        let guest = guest.map_or(&legacy[..], |c| &c.peer_protocols);
        common(host, guest).map(|peer| (2, peer)).ok_or_else(|| {
            "Your app and the host use incompatible collaboration protocols. Open Settings > Updates or ask the host to update Veil.".into()
        })
    }

    fn handle(
        &self,
        path: &str,
        method: &Method,
        body: &Value,
        ticket: Option<&str>,
    ) -> Result<Value, NetError> {
        let mut state = self.state.lock().unwrap();
        state.log.push(format!("{method} {path}"));
        let text = |key: &str| {
            body.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let compatibility: Option<ClientCompatibility> = body
            .get("compatibility")
            .and_then(|c| serde_json::from_value(c.clone()).ok());
        let pieces: Vec<&str> = path.split('/').collect();
        match (method.as_str(), path) {
            ("GET", "/v2/capabilities") => Ok(json!({"protocol":2,"groupSharing":1,
                "shortInvitations":1,"compatibility":1,"serverProtocols":[2],"stunUrls":[]})),
            ("POST", "/v2/sessions") => {
                let (session, host_ticket) = (random_secret(16), random_secret(32));
                let room = Room {
                    host_ticket: host_ticket.clone(),
                    host_client_id: body["clientId"].as_u64().unwrap_or(0) as u32,
                    host_compatibility: compatibility,
                    sharing: None,
                    invites: HashMap::new(),
                };
                state.rooms.insert(session.clone(), room);
                Ok(json!({"ticket":host_ticket,"sessionId":session,"stunUrls":[]}))
            }
            ("POST" | "DELETE", _) if pieces.len() == 5 && pieces[4] == "sharing" => {
                let session = pieces[3].to_owned();
                let room = state.rooms.get(&session).ok_or_else(denied)?;
                if Self::authorize(room, ticket) != Some(None) {
                    return Err(denied());
                }
                Self::cancel_pending(&mut state, &session);
                let room = state.rooms.get_mut(&session).unwrap();
                room.sharing = (method == Method::POST).then(|| {
                    (
                        text("groupId"),
                        text("admissionHash"),
                        body.get("shortInvitation").cloned(),
                    )
                });
                Ok(json!({"ok":true}))
            }
            ("POST", "/v3/invitations/resolve") => {
                let (reference, lookup) = (text("reference"), text("lookup"));
                state
                    .rooms
                    .values()
                    .filter_map(|room| room.sharing.as_ref()?.2.as_ref())
                    .find(|record| {
                        record["reference"] == reference.as_str()
                            && record["lookupHash"] == sha256_hex(&lookup).as_str()
                    })
                    .map(
                        |record| json!({"nonce":record["nonce"],"ciphertext":record["ciphertext"]}),
                    )
                    .ok_or_else(denied)
            }
            ("POST", "/v3/compatibility") => {
                let room = state.rooms.get(&text("sessionId")).ok_or_else(denied)?;
                let sharing = room.sharing.as_ref().ok_or_else(denied)?;
                if sharing.0 != text("groupId") || sharing.1 != sha256_hex(&text("admission")) {
                    return Err(denied());
                }
                let (server, peer) =
                    Self::check_pair(room.host_compatibility.as_ref(), compatibility.as_ref())?;
                Ok(json!({"hostClientId":room.host_client_id,
                    "hostCompatibility":room.host_compatibility,
                    "serverProtocol":server,"peerProtocol":peer}))
            }
            ("POST", "/v3/join") => {
                let session = text("sessionId");
                let room = state.rooms.get(&session).ok_or_else(denied)?;
                let sharing = room.sharing.as_ref().ok_or_else(denied)?;
                if sharing.0 != text("groupId")
                    || sharing.1 != sha256_hex(&text("admission"))
                    || (sharing.2.is_some() && body.get("approvalProtocol") != Some(&json!(1)))
                {
                    return Err(denied());
                }
                Self::check_pair(room.host_compatibility.as_ref(), compatibility.as_ref())?;
                let client = body["clientId"].as_u64().unwrap_or(0) as u32;
                let id = text("inviteId");
                if client == room.host_client_id
                    || room.invites.contains_key(&id)
                    || room.invites.values().any(|i| i.client_id == client)
                {
                    return Err("Server operation failed.".into());
                }
                let invite = Invite {
                    client_id: client,
                    guest_ticket: random_secret(32),
                    pending: sharing.2.is_some(),
                    group_id: text("groupId"),
                    guest_public: text("guestPublic"),
                };
                let reply = json!({"ticket":invite.guest_ticket,"hostClientId":room.host_client_id,
                    "stunUrls":[],"hostCompatibility":room.host_compatibility});
                let host = room.host_ticket.clone();
                Self::deliver(&state, &host, Self::admitted(&id, &invite));
                state
                    .rooms
                    .get_mut(&session)
                    .unwrap()
                    .invites
                    .insert(id, invite);
                Ok(reply)
            }
            ("POST", "/v3/admission/decision") => {
                let session = text("sessionId");
                let id = text("inviteId");
                let room = state.rooms.get_mut(&session).ok_or_else(denied)?;
                if Self::authorize(room, ticket) != Some(None) {
                    return Err(denied());
                }
                let invite = room.invites.get_mut(&id).ok_or_else(denied)?;
                if body["approve"] == true {
                    invite.pending = false;
                    return Ok(json!({"ok":true}));
                }
                if let Some(rejection) = body.get("rejection") {
                    let valid = rejection["inviteId"] == id.as_str()
                        && rejection["role"] == "host"
                        && rejection["bootstrap"] == true
                        && rejection["generation"] == 0
                        && rejection["nonce"].as_str().is_some_and(|n| n.len() == 16);
                    if !valid {
                        return Err("Server operation failed.".into());
                    }
                    let guest = invite.guest_ticket.clone();
                    Self::deliver(
                        &state,
                        &guest,
                        json!({"kind":"signal","envelope":rejection}),
                    );
                }
                Self::remove_guest(&mut state, &session, &id);
                Ok(json!({"ok":true}))
            }
            ("POST", "/v2/relay") => {
                // No TURN in tests: an empty grant is rejected by the client.
                Ok(json!({}))
            }
            ("POST", "/v2/path") => Ok(json!({"ok":true})),
            ("POST", "/v2/leave") => {
                let session = text("sessionId");
                let id = text("inviteId");
                let room = state.rooms.get(&session).ok_or_else(denied)?;
                if Self::authorize(room, ticket) != Some(Some(id.clone())) {
                    return Err(denied());
                }
                let host = room.host_ticket.clone();
                state.rooms.get_mut(&session).unwrap().invites.remove(&id);
                if let Some(ticket) = ticket {
                    state.sockets.remove(ticket);
                }
                Self::deliver(&state, &host, json!({"kind":"left","inviteId":id}));
                Ok(json!({"ok":true}))
            }
            ("DELETE", _) if pieces.len() == 4 && pieces[2] == "sessions" => {
                let room = state.rooms.get(pieces[3]).ok_or_else(denied)?;
                if Self::authorize(room, ticket) != Some(None) {
                    return Err(denied());
                }
                let room = state.rooms.remove(pieces[3]).unwrap();
                let tickets: Vec<String> = std::iter::once(room.host_ticket.clone())
                    .chain(room.invites.values().map(|i| i.guest_ticket.clone()))
                    .collect();
                for ticket in tickets {
                    Self::deliver(&state, &ticket, json!({"kind":"ended"}));
                }
                Ok(json!({"ok":true}))
            }
            _ => Err("Unsupported network operation.".into()),
        }
    }

    /// Applies the server's socket rules; `false` closes the sender's socket.
    fn forward(&self, session: &str, ticket: &str, envelope: Value) -> bool {
        let mut state = self.state.lock().unwrap();
        let window = state.rates.entry(ticket.to_owned()).or_default();
        let now = Instant::now();
        window.retain(|at| now.duration_since(*at).as_secs_f64() < 1.0);
        window.push(now);
        if window.len() > SIGNALS_PER_SECOND {
            return false;
        }
        let Some(room) = state.rooms.get(session) else {
            return false;
        };
        let Some(guest) = Self::authorize(room, Some(ticket)) else {
            return false;
        };
        let id = envelope["inviteId"].as_str().unwrap_or("").to_owned();
        let generation = envelope["generation"].as_u64().unwrap_or(u64::MAX);
        if id.len() != 32
            || envelope["nonce"].as_str().map(str::len) != Some(16)
            || envelope["ciphertext"]
                .as_str()
                .is_none_or(|c| c.len() > 96 * 1024)
            || envelope["sequence"]
                .as_u64()
                .is_none_or(|s| s > 9_007_199_254_740_991)
            || generation > 1_000_000
        {
            return false;
        }
        let bootstrap = envelope["bootstrap"] == true;
        if room.invites.get(&id).is_some_and(|i| i.pending) && (!bootstrap || generation != 0) {
            return false;
        }
        let destination = match guest {
            Some(own) => {
                if own != id || envelope["role"] != "guest" {
                    return false;
                }
                Some(room.host_ticket.clone())
            }
            None => {
                if envelope["role"] != "host" {
                    return false;
                }
                room.invites.get(&id).map(|i| i.guest_ticket.clone())
            }
        };
        if let Some(destination) = destination {
            Self::deliver(
                &state,
                &destination,
                json!({"kind":"signal","envelope":envelope}),
            );
        }
        true
    }

    fn connect(&self, session: &str, ticket: &str) -> Result<mpsc::Receiver<Value>, NetError> {
        let mut state = self.state.lock().unwrap();
        let room = state
            .rooms
            .get(session)
            .ok_or("Session authorization rejected.")?;
        let guest = Self::authorize(room, Some(ticket)).ok_or("Session authorization rejected.")?;
        let replay: Vec<Value> = if guest.is_none() {
            room.invites
                .iter()
                .map(|(id, invite)| Self::admitted(id, invite))
                .collect()
        } else {
            Vec::new()
        };
        let (tx, mut rx) = mpsc::channel(128);
        let _ = tx.try_send(json!({"kind":"ready"}));
        for message in replay {
            let _ = tx.try_send(message);
        }
        state.sockets.insert(ticket.to_owned(), tx);
        // Like SignalingSocket: report the end of the connection.
        let (deliver, incoming) = mpsc::channel(128);
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let terminal =
                    ["ended", "admission-ended"].contains(&message["kind"].as_str().unwrap_or(""));
                if deliver.send(message).await.is_err() {
                    return;
                }
                if terminal {
                    break;
                }
            }
            let _ = deliver.send(json!({"kind":"disconnected"})).await;
        });
        Ok(incoming)
    }

    fn close_socket(&self, ticket: &str) {
        self.state.lock().unwrap().sockets.remove(ticket);
    }
}

/// One client's view of the fake server.
pub(crate) struct FakeTransport {
    server: Arc<FakeServer>,
    ticket: Mutex<Option<(String, String)>>,
}

#[async_trait::async_trait]
impl SignalingTransport for FakeTransport {
    async fn request(
        &self,
        _server: &str,
        path: &str,
        method: Method,
        body: Value,
        ticket: Option<&str>,
    ) -> Result<Value, NetError> {
        self.server.handle(path, &method, &body, ticket)
    }

    async fn connect(
        &self,
        _server: &str,
        session_id: &str,
        ticket: &str,
    ) -> Result<mpsc::Receiver<Value>, NetError> {
        let incoming = self.server.connect(session_id, ticket)?;
        *self.ticket.lock().unwrap() = Some((session_id.to_owned(), ticket.to_owned()));
        Ok(incoming)
    }

    async fn send(&self, envelope: Value) -> Result<(), NetError> {
        let (session, ticket) = self
            .ticket
            .lock()
            .unwrap()
            .clone()
            .ok_or("Signaling is disconnected.")?;
        if !self.server.forward(&session, &ticket, envelope) {
            self.server.close_socket(&ticket);
            return Err("Signaling queue is full or disconnected.".into());
        }
        Ok(())
    }

    async fn disconnect(&self) {
        if let Some((_, ticket)) = self.ticket.lock().unwrap().take() {
            self.server.close_socket(&ticket);
        }
    }
}
