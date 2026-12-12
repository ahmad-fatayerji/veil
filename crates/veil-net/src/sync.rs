//! Document and presence sync over peer links. Each frame is a 1-byte tag and
//! a payload: `0x01` the sender's version vector, `0x02` Loro updates, `0x03`
//! encoded presence. The host relays updates and presence between guests (star).
use crate::awareness::{decode_participant, encode_presence, LocalPresence, Participant};
use crate::{Link, LinkStats, NetError};
use futures_util::{stream, StreamExt};
use loro::awareness::EphemeralStore;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tokio::task::JoinHandle;
use veil_doc::{UpdateSubscription, VeilDoc};

const TAG_VERSION: u8 = 0x01;
const TAG_UPDATES: u8 = 0x02;
const TAG_PRESENCE: u8 = 0x03;
const PRESENCE_TIMEOUT_MS: i64 = 30_000;
const HEARTBEAT: Duration = Duration::from_secs(10);

/// A message transport between two peers: ordered, reliable, framed.
#[async_trait::async_trait]
pub trait Transport: Send + Sync + 'static {
    async fn send(&self, frame: Vec<u8>) -> Result<(), NetError>;
    /// Received frames, in order. Called once per attach.
    fn frames(&self) -> mpsc::Receiver<Vec<u8>>;
    async fn link_stats(&self) -> Option<LinkStats> {
        None
    }
}

#[async_trait::async_trait]
impl Transport for Link {
    async fn send(&self, frame: Vec<u8>) -> Result<(), NetError> {
        Link::send(self, frame).await
    }

    fn frames(&self) -> mpsc::Receiver<Vec<u8>> {
        Link::frames(self)
    }

    async fn link_stats(&self) -> Option<LinkStats> {
        self.selected_stats().await
    }
}

fn tagged(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 1);
    frame.push(tag);
    frame.extend_from_slice(payload);
    frame
}

struct Attached {
    transport: Arc<dyn Transport>,
    /// This side is the host for this link: relay its frames to other links.
    relay: bool,
    /// Presence keys announced over this link.
    keys: HashSet<String>,
    task: JoinHandle<()>,
}

struct Inner {
    doc: Arc<VeilDoc>,
    presence: EphemeralStore,
    local_key: String,
    local: Mutex<Option<LocalPresence>>,
    host: AtomicBool,
    links: Mutex<HashMap<u64, Attached>>,
    participants: watch::Sender<Vec<Participant>>,
    refresh: mpsc::UnboundedSender<()>,
    publish: Notify,
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

impl Inner {
    /// Schedules a write of the local presence (see the publisher task).
    fn publish_local(&self) {
        self.publish.notify_one();
    }

    fn write_local(&self) {
        let local = self.local.lock().unwrap().clone();
        if let Some(local) = local {
            self.presence.set(
                &self.local_key,
                encode_presence(&local, self.host.load(Ordering::SeqCst)),
            );
        }
    }

    fn refresh_participants(&self) {
        let visible: HashSet<String> = {
            let links = self.links.lock().unwrap();
            links
                .values()
                .flat_map(|link| link.keys.iter().cloned())
                .chain(std::iter::once(self.local_key.clone()))
                .collect()
        };
        let mut participants: Vec<Participant> = self
            .presence
            .get_all_states()
            .iter()
            .filter(|(key, _)| visible.contains(key.as_str()))
            .filter_map(|(key, value)| decode_participant(key, value))
            .collect();
        participants.sort_by_key(|participant| participant.peer_id);
        self.participants.send_if_modified(|current| {
            let changed = *current != participants;
            if changed {
                *current = participants;
            }
            changed
        });
    }

    /// Sends `frame` to every attached link except `origin`.
    async fn broadcast(&self, frame: &[u8], origin: Option<u64>) {
        let targets: Vec<_> = {
            let links = self.links.lock().unwrap();
            links
                .iter()
                .filter(|(id, _)| Some(**id) != origin)
                .map(|(_, link)| link.transport.clone())
                .collect()
        };
        for target in targets {
            let _ = target.send(frame.to_vec()).await;
        }
    }

    async fn send_to(&self, link_id: u64, frame: Vec<u8>) {
        let target = self
            .links
            .lock()
            .unwrap()
            .get(&link_id)
            .map(|link| link.transport.clone());
        if let Some(target) = target {
            let _ = target.send(frame).await;
        }
    }

    /// Handles one frame received from `link_id`. Invalid frames are dropped.
    async fn receive(&self, link_id: u64, frame: Vec<u8>) {
        let Some((&tag, payload)) = frame.split_first() else {
            return;
        };
        let relay = self
            .links
            .lock()
            .unwrap()
            .get(&link_id)
            .map(|link| link.relay);
        let Some(relay) = relay else {
            return;
        };
        match tag {
            TAG_VERSION => {
                if let Ok(updates) = self.doc.export_since(payload) {
                    self.send_to(link_id, tagged(TAG_UPDATES, &updates)).await;
                }
            }
            TAG_UPDATES => {
                if self.doc.import(payload).is_ok() && relay {
                    self.broadcast(&frame, Some(link_id)).await;
                }
            }
            TAG_PRESENCE => {
                let scratch = EphemeralStore::new(PRESENCE_TIMEOUT_MS);
                if scratch.apply(payload).is_err() {
                    return;
                }
                let keys: HashSet<String> = scratch.keys().into_iter().collect();
                {
                    let mut links = self.links.lock().unwrap();
                    let Some(link) = links.get_mut(&link_id) else {
                        return;
                    };
                    if relay {
                        // A guest may only publish its own presence key.
                        let allowed = match link.keys.iter().next() {
                            Some(own) => keys.iter().all(|key| key == own),
                            None => keys.len() <= 1,
                        };
                        if !allowed || keys.contains(&self.local_key) {
                            return;
                        }
                    }
                    link.keys
                        .extend(keys.into_iter().filter(|key| *key != self.local_key));
                }
                if self.presence.apply(payload).is_err() {
                    return;
                }
                self.refresh_participants();
                if relay {
                    self.broadcast(&frame, Some(link_id)).await;
                }
            }
            _ => {}
        }
    }
}

/// Keeps one `VeilDoc` and the participants' presence in sync over any number of links.
pub struct DocSync {
    inner: Arc<Inner>,
    tasks: Vec<JoinHandle<()>>,
    _doc_updates: UpdateSubscription,
    _presence_updates: loro::Subscription,
    _presence_events: loro::Subscription,
}

impl DocSync {
    /// Must be called within a tokio runtime.
    pub fn new(doc: Arc<VeilDoc>) -> Self {
        let (outgoing_tx, mut outgoing) = mpsc::unbounded_channel::<Vec<u8>>();
        let (refresh, mut refreshes) = mpsc::unbounded_channel::<()>();
        let inner = Arc::new(Inner {
            local_key: doc.peer_id().to_string(),
            presence: EphemeralStore::new(PRESENCE_TIMEOUT_MS),
            doc,
            local: Mutex::new(None),
            host: AtomicBool::new(false),
            links: Mutex::new(HashMap::new()),
            participants: watch::channel(Vec::new()).0,
            refresh,
            publish: Notify::new(),
        });
        // Observers only forward bytes; they must not call back into the doc.
        let updates = outgoing_tx.clone();
        let doc_updates = inner.doc.observe_local_updates(move |bytes| {
            let _ = updates.send(tagged(TAG_UPDATES, bytes));
        });
        let presence_updates = inner
            .presence
            .subscribe_local_updates(Box::new(move |bytes| {
                outgoing_tx.send(tagged(TAG_PRESENCE, bytes)).is_ok()
            }));
        let refresh = inner.refresh.clone();
        let presence_events = inner
            .presence
            .subscribe(Box::new(move |_| refresh.send(()).is_ok()));

        let broadcaster = {
            let inner = inner.clone();
            tokio::spawn(async move {
                while let Some(frame) = outgoing.recv().await {
                    inner.broadcast(&frame, None).await;
                }
            })
        };
        let refresher = {
            let inner = inner.clone();
            tokio::spawn(async move {
                while refreshes.recv().await.is_some() {
                    while refreshes.try_recv().is_ok() {}
                    inner.refresh_participants();
                }
            })
        };
        // Presence is last-writer-wins on millisecond timestamps and receivers drop
        // an equal timestamp, so local writes are serialized one millisecond apart.
        let publisher = {
            let inner = inner.clone();
            tokio::spawn(async move {
                let mut last = 0;
                loop {
                    inner.publish.notified().await;
                    while now_ms() <= last {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    inner.write_local();
                    last = now_ms();
                }
            })
        };
        let heartbeat = {
            let inner = inner.clone();
            tokio::spawn(async move {
                let mut ticks = tokio::time::interval(HEARTBEAT);
                ticks.tick().await;
                loop {
                    ticks.tick().await;
                    inner.publish_local();
                    inner.presence.remove_outdated();
                }
            })
        };
        Self {
            inner,
            tasks: vec![broadcaster, refresher, publisher, heartbeat],
            _doc_updates: doc_updates,
            _presence_updates: presence_updates,
            _presence_events: presence_events,
        }
    }

    /// Starts syncing over `link`. `relay` is true on the host: frames from
    /// this link are forwarded to every other link.
    pub fn attach<T: Transport>(&self, link_id: u64, link: Arc<T>, relay: bool) {
        self.detach(link_id);
        let transport: Arc<dyn Transport> = link;
        let mut frames = transport.frames();
        let inner = self.inner.clone();
        let opening = {
            let presence = if relay {
                self.inner.presence.encode_all()
            } else {
                self.inner.presence.encode(&self.inner.local_key)
            };
            [
                tagged(TAG_VERSION, &self.inner.doc.version()),
                tagged(TAG_PRESENCE, &presence),
            ]
        };
        let sender = transport.clone();
        // Frames may already be waiting: read only once the link is registered,
        // or `receive` would not find it and drop them.
        let (registered, ready) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            if ready.await.is_err() {
                return;
            }
            for frame in opening {
                if sender.send(frame).await.is_err() {
                    return;
                }
            }
            drop(sender);
            while let Some(frame) = frames.recv().await {
                inner.receive(link_id, frame).await;
            }
        });
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(
            tests::ATTACH_DELAY_MS.load(Ordering::SeqCst),
        ));
        self.inner.links.lock().unwrap().insert(
            link_id,
            Attached {
                transport,
                relay,
                keys: HashSet::new(),
                task,
            },
        );
        let _ = registered.send(());
        if relay && !self.inner.host.swap(true, Ordering::SeqCst) {
            self.inner.publish_local();
        } else if !relay {
            // Outrun a removal the host recorded while this guest was away.
            self.inner.publish_local();
        }
    }

    /// Stops syncing over a link. On the host, that guest's presence is removed
    /// for everyone; on a guest, presence learned over the link is hidden.
    pub fn detach(&self, link_id: u64) {
        let removed = self.inner.links.lock().unwrap().remove(&link_id);
        let Some(link) = removed else {
            return;
        };
        link.task.abort();
        if link.relay {
            for key in &link.keys {
                self.inner.presence.delete(key);
            }
        }
        self.inner.refresh_participants();
    }

    pub fn set_presence(&self, presence: LocalPresence) {
        *self.inner.local.lock().unwrap() = Some(presence);
        self.inner.publish_local();
    }

    pub fn participants(&self) -> watch::Receiver<Vec<Participant>> {
        self.inner.participants.subscribe()
    }

    pub(crate) async fn connection_stats(&self) -> HashMap<u64, LinkStats> {
        // A host has one presence key per guest link. A guest receives many
        // keys on its single link, but can measure only the host.
        let targets = {
            let links = self.inner.links.lock().unwrap();
            let people = self.inner.participants.borrow();
            let mut hosts = people.iter().filter(|p| p.is_host);
            let host = hosts.next().filter(|_| hosts.next().is_none());
            links
                .iter()
                .filter_map(|(&id, link)| {
                    let peer = if link.relay {
                        link.keys.iter().next()?.parse().ok()?
                    } else {
                        let peer = host?.peer_id;
                        if !link.keys.contains(&peer.to_string()) {
                            return None;
                        }
                        peer
                    };
                    Some((id, peer, link.transport.clone()))
                })
                .collect::<Vec<_>>()
        };
        let mut requests = Vec::new();
        for (id, peer, transport) in targets {
            requests.push(async move {
                let stats = tokio::time::timeout(Duration::from_secs(1), transport.link_stats())
                    .await
                    .ok()
                    .flatten();
                (id, peer, stats)
            });
        }
        let samples = stream::iter(requests)
            .buffer_unordered(8)
            .collect::<Vec<_>>()
            .await;
        // Discard samples from connections replaced during the read.
        let links = self.inner.links.lock().unwrap();
        samples
            .into_iter()
            .filter(|(id, _, _)| links.contains_key(id))
            .filter_map(|(_, peer, stats)| Some((peer, stats?)))
            .collect()
    }
}

impl Drop for DocSync {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        for (_, link) in self.inner.links.lock().unwrap().drain() {
            link.task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Activity;
    use std::time::Duration;
    use veil_doc::Marks;

    /// An in-memory, ordered, lossless transport pair.
    struct Memory {
        to_peer: mpsc::Sender<Vec<u8>>,
        incoming: std::sync::Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    }

    fn pair() -> (Arc<Memory>, Arc<Memory>) {
        let (a_tx, a_rx) = mpsc::channel(1024);
        let (b_tx, b_rx) = mpsc::channel(1024);
        (
            Arc::new(Memory {
                to_peer: b_tx,
                incoming: std::sync::Mutex::new(Some(a_rx)),
            }),
            Arc::new(Memory {
                to_peer: a_tx,
                incoming: std::sync::Mutex::new(Some(b_rx)),
            }),
        )
    }

    #[async_trait::async_trait]
    impl Transport for Memory {
        async fn link_stats(&self) -> Option<LinkStats> {
            Some(LinkStats {
                path: crate::PathKind::Direct,
                ping_ms: Some(42),
            })
        }

        async fn send(&self, frame: Vec<u8>) -> Result<(), NetError> {
            self.to_peer
                .send(frame)
                .await
                .map_err(|_| NetError::from("closed"))
        }
        fn frames(&self) -> mpsc::Receiver<Vec<u8>> {
            self.incoming.lock().unwrap().take().unwrap()
        }
    }

    async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            while !check() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(result.is_ok(), "timed out waiting for {what}");
    }

    struct Peer {
        doc: Arc<VeilDoc>,
        sync: DocSync,
    }

    fn peer() -> Peer {
        let doc = Arc::new(VeilDoc::new());
        Peer {
            sync: DocSync::new(doc.clone()),
            doc,
        }
    }

    fn connect(host: &Peer, guest: &Peer, id: u64) {
        let (host_side, guest_side) = pair();
        host.sync.attach(id, host_side, true);
        guest.sync.attach(0, guest_side, false);
    }

    fn presence(name: &str) -> LocalPresence {
        LocalPresence {
            name: name.into(),
            color: "#112233".into(),
            activity: Activity::Document,
            cursor: None,
            markdown: None,
        }
    }

    fn names(peer: &Peer) -> Vec<String> {
        let mut names: Vec<_> = peer
            .sync
            .participants()
            .borrow()
            .iter()
            .map(|p| p.name.clone())
            .collect();
        names.sort();
        names
    }

    /// Widens the window between starting a link's reader and registering it.
    pub(super) static ATTACH_DELAY_MS: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);

    /// A frame already waiting when a link attaches must not be dropped: the
    /// link has to be registered before its reader starts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_version_queued_before_attach_is_answered() {
        ATTACH_DELAY_MS.store(20, Ordering::SeqCst);
        for round in 0..20 {
            let doc = Arc::new(VeilDoc::new());
            doc.insert(0, "hello", Marks::default()).unwrap();
            let sync = DocSync::new(doc);
            let (local, remote) = pair();
            let mut replies = remote.frames();
            remote
                .send(tagged(TAG_VERSION, &VeilDoc::new().version()))
                .await
                .unwrap();
            sync.attach(1, local, true);
            let answered = tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(frame) = replies.recv().await {
                    if frame[0] == TAG_UPDATES {
                        return true;
                    }
                }
                false
            })
            .await;
            assert_eq!(
                answered,
                Ok(true),
                "round {round}: queued version was dropped"
            );
        }
        ATTACH_DELAY_MS.store(0, Ordering::SeqCst);
    }

    #[tokio::test]
    async fn star_forwards_between_guests() {
        let (host, a, b) = (peer(), peer(), peer());
        host.doc.insert(0, "hello", Marks::default()).unwrap();
        connect(&host, &a, 1);
        connect(&host, &b, 2);
        eventually("guests receive the host document", || {
            a.doc.text() == host.doc.text() && b.doc.text() == host.doc.text()
        })
        .await;
        a.doc.insert(5, " world", Marks::default()).unwrap();
        eventually("guest B receives guest A's edit", || {
            b.doc.text().starts_with("hello world") && host.doc.text() == b.doc.text()
        })
        .await;
    }

    #[tokio::test]
    async fn reconnect_recovers_missing_edits() {
        let (host, a, b) = (peer(), peer(), peer());
        host.doc.insert(0, "base", Marks::default()).unwrap();
        connect(&host, &a, 1);
        connect(&host, &b, 2);
        eventually("initial sync", || {
            a.doc.text() == host.doc.text() && b.doc.text() == host.doc.text()
        })
        .await;

        host.sync.detach(2);
        b.sync.detach(0);
        a.doc.insert(4, " missed", Marks::default()).unwrap();
        b.doc.insert(0, "offline ", Marks::default()).unwrap();
        eventually("host has A's edit", || host.doc.text().contains("missed")).await;
        assert!(!b.doc.text().contains("missed"));

        connect(&host, &b, 3);
        eventually("all converge", || {
            let text = host.doc.text();
            a.doc.text() == text && b.doc.text() == text && text.contains("offline")
        })
        .await;
        let text = b.doc.text();
        assert_eq!(text.matches("missed").count(), 1);
        assert_eq!(text.matches("base").count(), 1);
        assert_eq!(text.matches("offline").count(), 1);
    }

    #[tokio::test]
    async fn detach_removes_presence() {
        let (host, a, b) = (peer(), peer(), peer());
        host.sync.set_presence(presence("Host"));
        a.sync.set_presence(presence("A"));
        b.sync.set_presence(presence("B"));
        connect(&host, &a, 1);
        connect(&host, &b, 2);
        eventually("everyone sees three participants", || {
            names(&host) == ["A", "B", "Host"] && names(&a) == ["A", "B", "Host"]
        })
        .await;
        let hosts: Vec<_> = a
            .sync
            .participants()
            .borrow()
            .iter()
            .filter(|p| p.is_host)
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(hosts, ["Host"]);

        let stats = host.sync.connection_stats().await;
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[&a.doc.peer_id()].ping_ms, Some(42));
        assert!(stats.contains_key(&b.doc.peer_id()));
        let guest = a.sync.connection_stats().await;
        assert_eq!(guest.len(), 1);
        assert!(guest.contains_key(&host.doc.peer_id()));

        host.sync.detach(2);
        assert!(!host
            .sync
            .connection_stats()
            .await
            .contains_key(&b.doc.peer_id()));
        eventually("B's presence is gone", || {
            names(&host) == ["A", "Host"] && names(&a) == ["A", "Host"]
        })
        .await;

        // B rejoins and is visible again despite the host's removal.
        b.sync.detach(0);
        connect(&host, &b, 3);
        eventually("B is back", || names(&a) == ["A", "B", "Host"]).await;
    }

    #[tokio::test]
    async fn rapid_presence_updates_keep_the_latest() {
        let (host, a) = (peer(), peer());
        connect(&host, &a, 1);
        for round in 0..5 {
            a.sync.set_presence(presence(&format!("A{round}")));
        }
        eventually("host sees A's latest presence", || names(&host) == ["A4"]).await;
    }

    #[tokio::test]
    async fn guest_cannot_publish_presence_for_others() {
        let (host, a) = (peer(), peer());
        connect(&host, &a, 1);
        a.sync.set_presence(presence("A"));
        eventually("host sees A", || names(&host) == ["A"]).await;
        // A forged frame from the same link that claims another peer's key.
        let forged = EphemeralStore::new(PRESENCE_TIMEOUT_MS);
        forged.set("999", encode_presence(&presence("Mallory"), true));
        let mut frame = vec![TAG_PRESENCE];
        frame.extend(forged.encode_all());
        host.sync.inner.receive(1, frame).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(names(&host), ["A"]);
    }

    #[tokio::test]
    async fn unknown_tags_and_empty_frames_are_ignored() {
        let (host, a) = (peer(), peer());
        connect(&host, &a, 1);
        host.sync.inner.receive(1, Vec::new()).await;
        host.sync.inner.receive(1, vec![0x7f, 1, 2]).await;
        host.doc.insert(0, "still works", Marks::default()).unwrap();
        eventually("sync continues", || a.doc.text() == host.doc.text()).await;
    }
}
