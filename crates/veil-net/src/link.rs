//! One WebRTC peer connection carrying an ordered, reliable data channel.
//! Messages are split into chunks with the same 13-byte header and limits as
//! `packages/collaboration/src/peer.ts`, so a slow or hostile peer can never
//! make this side buffer without bound.
use crate::NetError;
use bytes::BytesMut;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelInit};
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCBundlePolicy,
    RTCConfigurationBuilder, RTCIceCandidateInit, RTCIceServer, RTCIceTransportPolicy,
    RTCPeerConnectionIceEvent, RTCPeerConnectionState, RTCSessionDescription, RTCStatsReportEntry,
    StatsSelector,
};

const LABEL: &str = "veil.v1";
const HEADER: usize = 13;
/// Whole chunk on the wire, header included.
const CHUNK: usize = 16 * 1024;
const PAYLOAD: usize = CHUNK - HEADER;
pub(crate) const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const MAX_QUEUE: usize = 8 * 1024 * 1024;
const MAX_BUFFER: usize = 256 * 1024;
const MAX_CHUNKS_PER_SECOND: u32 = 600;
const MAX_PENDING_CANDIDATES: usize = 128;
const INCOMPLETE_TIMEOUT: Duration = Duration::from_secs(10);
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const DISCONNECTED_GRACE: Duration = Duration::from_secs(5);
const PRODUCTION: &[&str] = &["0.0.0.0:0"];
#[cfg(any(test, feature = "testing"))]
pub(crate) const LOOPBACK: &[&str] = &["127.0.0.1:0"];

const LIMIT_EXCEEDED: &str = "A connection exceeded the document-message or outgoing-queue limit.";
const TRANSPORT_FAILED: &str = "Peer transport failed. Rejoin with a fresh invitation.";

/// Which ICE candidates a link may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Direct,
    /// TURN relay only (`iceTransportPolicy: "relay"`).
    Relay,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IceServer {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

/// Network path of the selected candidate pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    Direct,
    Stun,
    Relay,
    Unknown,
}

/// Local WebRTC measurements for the selected ICE pair. No candidate
/// addresses or signaling identifiers leave the transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkStats {
    pub path: PathKind,
    pub ping_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Connecting,
    Open,
    Failed,
    Closed,
}

fn rtc_ice_servers(servers: Vec<IceServer>) -> Vec<RTCIceServer> {
    servers
        .into_iter()
        .map(|server| RTCIceServer {
            urls: server.urls,
            username: server.username.unwrap_or_default(),
            credential: server.credential.unwrap_or_default(),
        })
        .collect()
}

/// The `a=fingerprint:sha-256` value of an SDP, used to pin DTLS identity.
fn sdp_fingerprint(sdp: &str) -> Option<String> {
    sdp.lines().find_map(|line| {
        let value = line
            .trim_end_matches('\r')
            .strip_prefix("a=fingerprint:sha-256 ")?;
        (value.len() == 95).then(|| value.to_owned())
    })
}

fn chunk(id: u32, data: &[u8]) -> Vec<BytesMut> {
    let total = data.len().div_ceil(PAYLOAD) as u32;
    data.chunks(PAYLOAD)
        .enumerate()
        .map(|(index, part)| {
            let mut chunk = BytesMut::with_capacity(HEADER + part.len());
            chunk.extend_from_slice(&[1]);
            chunk.extend_from_slice(&id.to_be_bytes());
            chunk.extend_from_slice(&(index as u32).to_be_bytes());
            chunk.extend_from_slice(&total.to_be_bytes());
            chunk.extend_from_slice(part);
            chunk
        })
        .collect()
}

#[derive(Default)]
struct Reassembler {
    incoming: Option<(u32, u32, u32, Vec<u8>)>, // id, total, next index, bytes
}

impl Reassembler {
    fn in_progress(&self) -> bool {
        self.incoming.is_some()
    }

    /// Accepts one chunk; returns the message once its last chunk arrives.
    fn push(&mut self, chunk: &[u8]) -> Result<Option<Vec<u8>>, ()> {
        if chunk.len() <= HEADER || chunk.len() > CHUNK || chunk[0] != 1 {
            return Err(());
        }
        let field = |at: usize| u32::from_be_bytes(chunk[at..at + 4].try_into().unwrap());
        let (id, index, total) = (field(1), field(5), field(9));
        if total == 0 || total as usize > MAX_MESSAGE.div_ceil(PAYLOAD) || index >= total {
            return Err(());
        }
        let (current, expected_total, next, bytes) = match &mut self.incoming {
            Some(incoming) => incoming,
            None if index == 0 => self.incoming.insert((id, total, 0, Vec::new())),
            None => return Err(()),
        };
        if *current != id || *expected_total != total || *next != index {
            return Err(());
        }
        bytes.extend_from_slice(&chunk[HEADER..]);
        if bytes.len() > MAX_MESSAGE {
            return Err(());
        }
        *next += 1;
        if *next < total {
            return Ok(None);
        }
        Ok(self.incoming.take().map(|(.., bytes)| bytes))
    }
}

/// Path of the selected candidate pair from W3C-JSON stats entries.
fn selected_stats(entries: &[Value]) -> Option<LinkStats> {
    let text = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
    let of_type = |kind: &'static str| {
        entries
            .iter()
            .filter(move |entry| entry.get("type").and_then(Value::as_str) == Some(kind))
    };
    // webrtc-rs prefixes candidate stats ids ("RTCLocalIceCandidate_<id>")
    // while the pair refers to the bare id; browsers use the same id for both.
    let find = |kind: &'static str, id: &str| {
        of_type(kind).find(|entry| {
            text(entry, "id").is_some_and(|own| {
                own == id
                    || own
                        .strip_suffix(id)
                        .is_some_and(|prefix| prefix.ends_with('_'))
            })
        })
    };
    let pair = of_type("transport")
        .find_map(|transport| text(transport, "selectedCandidatePairId"))
        .filter(|id| !id.is_empty())
        .and_then(|id| find("candidate-pair", &id))?;
    let kind = |side: &'static str, key: &str| {
        text(pair, key)
            .and_then(|id| find(side, &id).and_then(|candidate| text(candidate, "candidateType")))
    };
    // webrtc-rs registers stats only for signaled remote candidates. One it
    // learned from an incoming connectivity check is peer-reflexive.
    let remote = kind("remote-candidate", "remoteCandidateId")
        .or_else(|| text(pair, "remoteCandidateId").map(|_| "prflx".to_owned()));
    let reflexive = |kind: &str| kind == "srflx" || kind == "prflx";
    let path = match (kind("local-candidate", "localCandidateId"), remote) {
        (Some(local), Some(remote)) if local == "relay" || remote == "relay" => PathKind::Relay,
        (Some(local), Some(remote)) if reflexive(&local) || reflexive(&remote) => PathKind::Stun,
        (Some(_), Some(_)) => PathKind::Direct,
        _ => PathKind::Unknown,
    };
    // The ICE implementation initializes RTT to zero before the first reply.
    let ping_ms = pair
        .get("currentRoundTripTime")
        .and_then(Value::as_f64)
        .filter(|seconds| seconds.is_finite() && *seconds > 0.)
        .map(|seconds| (seconds * 1000.).round().max(1.) as u32);
    Some(LinkStats { path, ping_ms })
}

/// Moves the link to `next` unless it already ended (Failed may still become Closed).
fn advance(state: &watch::Sender<LinkState>, next: LinkState) {
    state.send_if_modified(|current| {
        let ended = matches!(*current, LinkState::Failed | LinkState::Closed);
        let allowed = !ended || (next == LinkState::Closed && *current == LinkState::Failed);
        if allowed && *current != next {
            *current = next;
            true
        } else {
            false
        }
    });
}

struct Events {
    state: Arc<watch::Sender<LinkState>>,
    candidates: mpsc::Sender<Value>,
    channel: Mutex<Option<oneshot::Sender<Arc<dyn DataChannel>>>>,
    transitions: Arc<AtomicU64>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Events {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        if let Some(value) = event
            .candidate
            .to_json()
            .ok()
            .and_then(|candidate| serde_json::to_value(candidate).ok())
        {
            let _ = self.candidates.try_send(value);
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        let transition = self.transitions.fetch_add(1, Ordering::SeqCst) + 1;
        match state {
            RTCPeerConnectionState::Failed => advance(&self.state, LinkState::Failed),
            RTCPeerConnectionState::Closed => advance(&self.state, LinkState::Closed),
            RTCPeerConnectionState::Disconnected => {
                // Fail only if the connection is still disconnected after the grace period.
                let (state, transitions) = (self.state.clone(), self.transitions.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(DISCONNECTED_GRACE).await;
                    if transitions.load(Ordering::SeqCst) == transition {
                        advance(&state, LinkState::Failed);
                    }
                });
            }
            _ => {}
        }
    }

    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        let valid = channel.label().await.is_ok_and(|label| label == LABEL)
            && channel.ordered().await.unwrap_or(false)
            && channel.max_retransmits().await.ok() == Some(None)
            && channel.max_packet_life_time().await.ok() == Some(None);
        let sender = if valid {
            self.channel.lock().unwrap().take()
        } else {
            None
        };
        match sender {
            Some(sender) => {
                let _ = sender.send(channel);
            }
            None => {
                let _ = channel.close().await;
            }
        }
    }
}

type ChannelParts = (mpsc::UnboundedReceiver<BytesMut>, mpsc::Sender<Vec<u8>>);

/// Starts the reader and writer for the data channel once it exists.
#[derive(Clone)]
struct Attacher {
    parts: Arc<Mutex<Option<ChannelParts>>>,
    state: Arc<watch::Sender<LinkState>>,
    queued: Arc<AtomicUsize>,
}

impl Attacher {
    fn attach(&self, channel: Arc<dyn DataChannel>) {
        let Some((outgoing, frames)) = self.parts.lock().unwrap().take() else {
            return;
        };
        tokio::spawn(read(channel.clone(), frames, self.state.clone()));
        tokio::spawn(write(
            channel,
            outgoing,
            self.state.clone(),
            self.queued.clone(),
        ));
    }
}

async fn read(
    channel: Arc<dyn DataChannel>,
    frames: mpsc::Sender<Vec<u8>>,
    state: Arc<watch::Sender<LinkState>>,
) {
    let mut incoming = Reassembler::default();
    let (mut window, mut count) = (Instant::now(), 0u32);
    loop {
        let event = if incoming.in_progress() {
            match tokio::time::timeout(INCOMPLETE_TIMEOUT, channel.poll()).await {
                Ok(event) => event,
                Err(_) => {
                    let _ = channel.close().await;
                    break advance(&state, LinkState::Failed);
                }
            }
        } else {
            channel.poll().await
        };
        match event {
            Some(DataChannelEvent::OnOpen) => advance(&state, LinkState::Open),
            Some(DataChannelEvent::OnMessage(message)) => {
                if window.elapsed() >= Duration::from_secs(1) {
                    (window, count) = (Instant::now(), 0);
                }
                count += 1;
                let frame = if message.is_string || count > MAX_CHUNKS_PER_SECOND {
                    Err(())
                } else {
                    incoming.push(&message.data)
                };
                match frame {
                    Ok(Some(frame)) => {
                        if frames.send(frame).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(()) => {
                        let _ = channel.close().await;
                        break advance(&state, LinkState::Failed);
                    }
                }
            }
            Some(DataChannelEvent::OnClose) | None => break advance(&state, LinkState::Closed),
            Some(DataChannelEvent::OnError) => break advance(&state, LinkState::Failed),
            Some(_) => {}
        }
    }
}

async fn write(
    channel: Arc<dyn DataChannel>,
    mut outgoing: mpsc::UnboundedReceiver<BytesMut>,
    state: Arc<watch::Sender<LinkState>>,
    queued: Arc<AtomicUsize>,
) {
    let mut watch = state.subscribe();
    let opened = watch
        .wait_for(|current| *current != LinkState::Connecting)
        .await
        .is_ok_and(|current| *current == LinkState::Open);
    if !opened {
        return;
    }
    while let Some(chunk) = outgoing.recv().await {
        let size = chunk.len();
        let sent = tokio::time::timeout(STALL_TIMEOUT, channel.send(chunk)).await;
        queued.fetch_sub(size, Ordering::SeqCst);
        if !matches!(sent, Ok(Ok(()))) {
            // A slow peer, or a transport that can no longer send.
            advance(&state, LinkState::Failed);
            break;
        }
    }
}

/// An ordered, reliable data-channel link to one peer.
pub struct Link {
    pc: Arc<dyn PeerConnection>,
    state: watch::Receiver<LinkState>,
    attacher: Attacher,
    outgoing: mpsc::UnboundedSender<BytesMut>,
    sequence: AtomicU64,
    frames: Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    candidates: Mutex<Option<mpsc::Receiver<Value>>>,
    /// Remote candidates received before the remote description; `None` once applied.
    pending: tokio::sync::Mutex<Option<Vec<RTCIceCandidateInit>>>,
    fingerprint: Mutex<Option<String>>,
}

fn setup_error<E>(_: E) -> NetError {
    "Could not create the peer connection.".into()
}

fn description_error<E>(_: E) -> NetError {
    "Invalid authenticated WebRTC description.".into()
}

impl Link {
    /// Creates the offering side (the host) and its SDP offer.
    pub async fn offer(ice: Vec<IceServer>, phase: Phase) -> Result<(Self, String), NetError> {
        Self::offer_on(ice, phase, PRODUCTION).await
    }

    /// Creates the answering side (a guest) from the host's offer.
    pub async fn answer(
        ice: Vec<IceServer>,
        phase: Phase,
        offer_sdp: &str,
    ) -> Result<(Self, String), NetError> {
        Self::answer_on(ice, phase, offer_sdp, PRODUCTION).await
    }

    pub(crate) async fn offer_on(
        ice: Vec<IceServer>,
        phase: Phase,
        addresses: &[&str],
    ) -> Result<(Self, String), NetError> {
        let (link, _) = Self::build(ice, phase, addresses).await?;
        let init = RTCDataChannelInit {
            ordered: true,
            ..Default::default()
        };
        let channel = link
            .pc
            .create_data_channel(LABEL, Some(init))
            .await
            .map_err(setup_error)?;
        link.attacher.attach(channel);
        let offer = link.pc.create_offer(None).await.map_err(setup_error)?;
        let sdp = offer.sdp.clone();
        link.pc
            .set_local_description(offer)
            .await
            .map_err(setup_error)?;
        Ok((link, sdp))
    }

    pub(crate) async fn answer_on(
        ice: Vec<IceServer>,
        phase: Phase,
        offer_sdp: &str,
        addresses: &[&str],
    ) -> Result<(Self, String), NetError> {
        let (link, channel) = Self::build(ice, phase, addresses).await?;
        let attacher = link.attacher.clone();
        tokio::spawn(async move {
            if let Ok(channel) = channel.await {
                attacher.attach(channel);
            }
        });
        link.set_remote(
            RTCSessionDescription::offer(offer_sdp.to_owned()),
            offer_sdp,
        )
        .await?;
        let answer = link.pc.create_answer(None).await.map_err(setup_error)?;
        let sdp = answer.sdp.clone();
        link.pc
            .set_local_description(answer)
            .await
            .map_err(setup_error)?;
        Ok((link, sdp))
    }

    async fn build(
        ice: Vec<IceServer>,
        phase: Phase,
        addresses: &[&str],
    ) -> Result<(Self, oneshot::Receiver<Arc<dyn DataChannel>>), NetError> {
        let configuration = RTCConfigurationBuilder::new()
            .with_ice_servers(rtc_ice_servers(ice))
            .with_bundle_policy(RTCBundlePolicy::MaxBundle)
            .with_ice_transport_policy(match phase {
                Phase::Direct => RTCIceTransportPolicy::All,
                Phase::Relay => RTCIceTransportPolicy::Relay,
            })
            .build();
        let (state_tx, state) = watch::channel(LinkState::Connecting);
        let state_tx = Arc::new(state_tx);
        let (candidate_tx, candidates) = mpsc::channel(MAX_PENDING_CANDIDATES);
        let (channel_tx, channel_rx) = oneshot::channel();
        let events = Arc::new(Events {
            state: state_tx.clone(),
            candidates: candidate_tx,
            channel: Mutex::new(Some(channel_tx)),
            transitions: Arc::new(AtomicU64::new(0)),
        });
        let pc = PeerConnectionBuilder::new()
            .with_configuration(configuration)
            .with_handler(events)
            .with_udp_addrs(addresses.iter().map(|a| a.to_string()).collect())
            .with_data_channel_send_buffer_limit(MAX_BUFFER)
            .build()
            .await
            .map_err(setup_error)?;
        let (outgoing, outgoing_rx) = mpsc::unbounded_channel();
        let (frames_tx, frames) = mpsc::channel(256);
        let link = Self {
            pc: Arc::new(pc),
            state,
            attacher: Attacher {
                parts: Arc::new(Mutex::new(Some((outgoing_rx, frames_tx)))),
                state: state_tx,
                queued: Arc::new(AtomicUsize::new(0)),
            },
            outgoing,
            sequence: AtomicU64::new(0),
            frames: Mutex::new(Some(frames)),
            candidates: Mutex::new(Some(candidates)),
            pending: tokio::sync::Mutex::new(Some(Vec::new())),
            fingerprint: Mutex::new(None),
        };
        Ok((link, channel_rx))
    }

    async fn set_remote(
        &self,
        description: webrtc::error::Result<RTCSessionDescription>,
        sdp: &str,
    ) -> Result<(), NetError> {
        let fingerprint =
            sdp_fingerprint(sdp).ok_or("Invalid authenticated WebRTC description.")?;
        self.pc
            .set_remote_description(description.map_err(description_error)?)
            .await
            .map_err(description_error)?;
        *self.fingerprint.lock().unwrap() = Some(fingerprint);
        let pending = self.pending.lock().await.take().unwrap_or_default();
        for candidate in pending {
            let _ = self.pc.add_ice_candidate(candidate).await;
        }
        Ok(())
    }

    /// Applies the guest's answer on the offering side.
    pub async fn accept_answer(&self, sdp: &str) -> Result<(), NetError> {
        self.set_remote(RTCSessionDescription::answer(sdp.to_owned()), sdp)
            .await
    }

    /// Adds a trickled remote candidate (`RTCIceCandidateInit` JSON).
    pub async fn add_candidate(&self, candidate: Value) -> Result<(), NetError> {
        let candidate: RTCIceCandidateInit =
            serde_json::from_value(candidate).map_err(|_| "Invalid ICE candidate.")?;
        let mut pending = self.pending.lock().await;
        match pending.as_mut() {
            Some(queue) if queue.len() >= MAX_PENDING_CANDIDATES => {
                Err("Too many ICE candidates.".into())
            }
            Some(queue) => {
                queue.push(candidate);
                Ok(())
            }
            None => {
                drop(pending);
                self.pc
                    .add_ice_candidate(candidate)
                    .await
                    .map_err(|_| "Invalid ICE candidate.".into())
            }
        }
    }

    /// Locally gathered candidates to trickle to the peer. Yields once.
    pub fn local_candidates(&self) -> mpsc::Receiver<Value> {
        self.candidates
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| mpsc::channel(1).1)
    }

    /// The peer's DTLS certificate fingerprint from its SDP, for identity pinning.
    pub fn remote_fingerprint(&self) -> Option<String> {
        self.fingerprint.lock().unwrap().clone()
    }

    /// The network path of the selected candidate pair.
    pub async fn path(&self) -> PathKind {
        self.selected_stats()
            .await
            .map_or(PathKind::Unknown, |stats| stats.path)
    }

    pub(crate) async fn selected_stats(&self) -> Option<LinkStats> {
        let report = self.pc.get_stats(Instant::now(), StatsSelector::None).await;
        let entries: Vec<Value> = report
            .iter()
            .filter_map(|entry| match entry {
                RTCStatsReportEntry::Transport(stats) => serde_json::to_value(stats).ok(),
                RTCStatsReportEntry::IceCandidatePair(stats) => serde_json::to_value(stats).ok(),
                RTCStatsReportEntry::LocalCandidate(stats)
                | RTCStatsReportEntry::RemoteCandidate(stats) => serde_json::to_value(stats).ok(),
                _ => None,
            })
            .collect();
        selected_stats(&entries)
    }

    /// Queues one message. Past the message or queue limit it fails and ends the link.
    pub async fn send(&self, frame: Vec<u8>) -> Result<(), NetError> {
        let size = frame.len() + frame.len().div_ceil(PAYLOAD) * HEADER;
        let queued = &self.attacher.queued;
        if frame.is_empty()
            || frame.len() > MAX_MESSAGE
            || queued.fetch_add(size, Ordering::SeqCst) + size > MAX_QUEUE
        {
            if !frame.is_empty() && frame.len() <= MAX_MESSAGE {
                queued.fetch_sub(size, Ordering::SeqCst);
            }
            advance(&self.attacher.state, LinkState::Failed);
            return Err(LIMIT_EXCEEDED.into());
        }
        if matches!(*self.state.borrow(), LinkState::Failed | LinkState::Closed) {
            queued.fetch_sub(size, Ordering::SeqCst);
            return Err(TRANSPORT_FAILED.into());
        }
        let id = self.sequence.fetch_add(1, Ordering::SeqCst) as u32;
        for chunk in chunk(id, &frame) {
            if self.outgoing.send(chunk).is_err() {
                return Err(TRANSPORT_FAILED.into());
            }
        }
        Ok(())
    }

    /// Received messages, in order. Yields once.
    pub fn frames(&self) -> mpsc::Receiver<Vec<u8>> {
        self.frames
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| mpsc::channel(1).1)
    }

    pub fn state(&self) -> watch::Receiver<LinkState> {
        self.state.clone()
    }

    pub async fn close(&self) {
        advance(&self.attacher.state, LinkState::Closed);
        let _ = self.pc.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn wait_open(link: &Link) {
        let mut state = link.state();
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let current = *state.borrow_and_update();
                match current {
                    LinkState::Open => return,
                    LinkState::Failed | LinkState::Closed => panic!("link ended: {current:?}"),
                    LinkState::Connecting => state.changed().await.unwrap(),
                }
            }
        })
        .await
        .expect("link opens");
    }

    fn forward(from: &Link, to: Arc<Link>) {
        let mut candidates = from.local_candidates();
        tokio::spawn(async move {
            while let Some(candidate) = candidates.recv().await {
                let _ = to.add_candidate(candidate).await;
            }
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_local_links_exchange_frames() {
        let (host, offer) = Link::offer_on(Vec::new(), Phase::Direct, LOOPBACK)
            .await
            .unwrap();
        let (guest, answer) = Link::answer_on(Vec::new(), Phase::Direct, &offer, LOOPBACK)
            .await
            .unwrap();
        let (host, guest) = (Arc::new(host), Arc::new(guest));
        forward(&host, guest.clone());
        forward(&guest, host.clone());
        host.accept_answer(&answer).await.unwrap();
        wait_open(&host).await;
        wait_open(&guest).await;

        let fingerprint = guest.remote_fingerprint().expect("offer fingerprint");
        assert_eq!(fingerprint.len(), 95);
        assert!(host.remote_fingerprint().is_some());

        let large: Vec<u8> = (0..70_000u32).map(|i| i as u8).collect();
        let outbound = [b"one".to_vec(), large, b"three".to_vec()];
        let mut host_frames = host.frames();
        let mut guest_frames = guest.frames();
        for frame in &outbound {
            host.send(frame.clone()).await.unwrap();
            guest.send(frame.clone()).await.unwrap();
        }
        for frame in &outbound {
            let received = tokio::time::timeout(Duration::from_secs(10), guest_frames.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&received, frame);
            let received = tokio::time::timeout(Duration::from_secs(10), host_frames.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&received, frame);
        }
        // A guest check that beats its trickled candidate makes the pair peer-reflexive.
        let path = host.path().await;
        assert!(
            matches!(path, PathKind::Direct | PathKind::Stun),
            "{path:?}"
        );

        guest.close().await;
        assert_eq!(*guest.state().borrow(), LinkState::Closed);
        host.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oversized_frame_rejected() {
        let (link, _) = Link::offer_on(Vec::new(), Phase::Direct, LOOPBACK)
            .await
            .unwrap();
        let error = link.send(vec![0; MAX_MESSAGE + 1]).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "A connection exceeded the document-message or outgoing-queue limit."
        );
        assert_eq!(*link.state().borrow(), LinkState::Failed);
        assert!(link.send(b"later".to_vec()).await.is_err());
        link.close().await;
    }

    #[test]
    fn chunks_reassemble_in_order() {
        let data: Vec<u8> = (0..40_000u32).map(|i| (i * 7) as u8).collect();
        let chunks = chunk(9, &data);
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.len() <= CHUNK));
        let mut incoming = Reassembler::default();
        assert_eq!(incoming.push(&chunks[0]), Ok(None));
        assert!(incoming.in_progress());
        assert_eq!(incoming.push(&chunks[1]), Ok(None));
        assert_eq!(incoming.push(&chunks[2]), Ok(Some(data)));
        assert!(!incoming.in_progress());
    }

    #[test]
    fn reassembly_rejects_malformed_chunks() {
        let data = vec![1u8; 40_000];
        let chunks = chunk(1, &data);
        // Out of order.
        assert!(Reassembler::default().push(&chunks[1]).is_err());
        // Interleaved message id.
        let other = chunk(2, &data);
        let mut incoming = Reassembler::default();
        incoming.push(&chunks[0]).unwrap();
        assert!(incoming.push(&other[1]).is_err());
        // Bad tag, empty payload, oversized chunk, impossible total.
        let mut bad = chunks[0].to_vec();
        bad[0] = 2;
        assert!(Reassembler::default().push(&bad).is_err());
        assert!(Reassembler::default().push(&chunks[0][..HEADER]).is_err());
        assert!(Reassembler::default().push(&vec![1u8; CHUNK + 1]).is_err());
        let mut huge = chunks[0].to_vec();
        huge[9..13].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(Reassembler::default().push(&huge).is_err());
    }

    fn stats(local: &str, remote: &str) -> Vec<Value> {
        vec![
            json!({"type":"transport","id":"T","selectedCandidatePairId":"P"}),
            json!({"type":"candidate-pair","id":"Q","localCandidateId":"Lh","remoteCandidateId":"Rh"}),
            json!({"type":"candidate-pair","id":"P","localCandidateId":"L","remoteCandidateId":"R"}),
            json!({"type":"local-candidate","id":"L","candidateType":local}),
            json!({"type":"remote-candidate","id":"R","candidateType":remote}),
            json!({"type":"local-candidate","id":"Lh","candidateType":"host"}),
            json!({"type":"remote-candidate","id":"Rh","candidateType":"host"}),
        ]
    }

    fn path_kind_from_stats(entries: &[Value]) -> PathKind {
        selected_stats(entries).map_or(PathKind::Unknown, |stats| stats.path)
    }

    #[test]
    fn ping_comes_only_from_the_selected_pair_in_seconds() {
        let mut entries = stats("host", "relay");
        entries[1]["currentRoundTripTime"] = json!(0.9);
        assert_eq!(selected_stats(&entries).unwrap().ping_ms, None);
        entries[2]["currentRoundTripTime"] = json!(0.0426);
        assert_eq!(
            selected_stats(&entries),
            Some(LinkStats {
                path: PathKind::Relay,
                ping_ms: Some(43)
            })
        );
        entries[2]["currentRoundTripTime"] = json!(0.);
        assert_eq!(selected_stats(&entries).unwrap().ping_ms, None);
    }

    #[test]
    fn path_kind_from_stats_uses_the_selected_pair() {
        assert_eq!(
            path_kind_from_stats(&stats("relay", "host")),
            PathKind::Relay
        );
        assert_eq!(
            path_kind_from_stats(&stats("host", "relay")),
            PathKind::Relay
        );
        assert_eq!(
            path_kind_from_stats(&stats("srflx", "host")),
            PathKind::Stun
        );
        assert_eq!(
            path_kind_from_stats(&stats("host", "prflx")),
            PathKind::Stun
        );
        assert_eq!(
            path_kind_from_stats(&stats("host", "host")),
            PathKind::Direct
        );
        let mut unselected = stats("relay", "relay");
        unselected[0] = json!({"type":"transport","id":"T","selectedCandidatePairId":""});
        assert_eq!(path_kind_from_stats(&unselected), PathKind::Unknown);
        assert_eq!(path_kind_from_stats(&[]), PathKind::Unknown);
    }

    #[test]
    fn path_kind_matches_webrtc_rs_candidate_ids() {
        let entries = [
            json!({"type":"transport","id":"RTCTransport","selectedCandidatePairId":"RTCIceCandidatePair_candidate:a_candidate:b"}),
            json!({"type":"candidate-pair","id":"RTCIceCandidatePair_candidate:a_candidate:b","localCandidateId":"candidate:a","remoteCandidateId":"candidate:b"}),
            json!({"type":"local-candidate","id":"RTCLocalIceCandidate_candidate:a","candidateType":"relay"}),
            json!({"type":"remote-candidate","id":"RTCRemoteIceCandidate_candidate:b","candidateType":"host"}),
        ];
        assert_eq!(path_kind_from_stats(&entries), PathKind::Relay);
    }

    /// webrtc-rs keeps no stats for a remote candidate learned from an incoming
    /// connectivity check before the signaled one arrived (peer-reflexive).
    #[test]
    fn unregistered_remote_candidate_is_peer_reflexive() {
        let without_remote = |local: &str| {
            let mut entries = stats(local, "host");
            entries.retain(|e| e["id"] != "R");
            entries
        };
        assert_eq!(
            path_kind_from_stats(&without_remote("host")),
            PathKind::Stun
        );
        assert_eq!(
            path_kind_from_stats(&without_remote("relay")),
            PathKind::Relay
        );
    }

    #[test]
    fn fingerprint_is_read_from_sdp() {
        let print = (0..32).map(|_| "AB").collect::<Vec<_>>().join(":");
        let sdp = format!("v=0\r\na=fingerprint:sha-256 {print}\r\nm=application 9\r\n");
        assert_eq!(sdp_fingerprint(&sdp).as_deref(), Some(print.as_str()));
        assert_eq!(sdp_fingerprint("v=0\r\n"), None);
    }

    #[test]
    fn ice_servers_map_credentials() {
        let servers = rtc_ice_servers(vec![IceServer {
            urls: vec!["turn:relay.example:3478".into()],
            username: Some("user".into()),
            credential: Some("secret".into()),
        }]);
        assert_eq!(servers[0].urls, ["turn:relay.example:3478"]);
        assert_eq!(servers[0].username, "user");
        assert_eq!(servers[0].credential, "secret");
    }
}
