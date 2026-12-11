use super::fake::FakeServer;
use super::*;
use std::sync::atomic::AtomicUsize;
use veil_doc::Marks;

const SERVER: &str = "https://veil.example";

fn options(peer_protocols: &[u32]) -> Options {
    Options {
        udp: crate::link::LOOPBACK,
        peer_protocols: peer_protocols.to_vec(),
        development: true,
    }
}

fn config(name: &str, version: &str) -> ShareConfig {
    ShareConfig {
        server: SERVER.into(),
        display_name: name.into(),
        color: "#336699".into(),
        app_version: version.into(),
    }
}

fn accept(answer: bool) -> (Confirm, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let confirm: Confirm = Arc::new(move |prompt| {
        log.lock().unwrap().push(prompt);
        Box::pin(async move { answer })
    });
    (confirm, asked)
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let done = tokio::time::timeout(Duration::from_secs(20), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(done.is_ok(), "timed out waiting for {what}");
}

struct Host {
    doc: Arc<VeilDoc>,
    handle: SessionHandle,
    events: broadcast::Receiver<SessionEvent>,
    link: String,
}

async fn host(server: &Arc<FakeServer>, peer_protocols: &[u32]) -> Host {
    let doc = Arc::new(VeilDoc::new());
    doc.insert(0, "shared text", Marks::default()).unwrap();
    let (handle, mut events) = SessionHandle::share_with(
        doc.clone(),
        config("Host", "2.0.0"),
        server.transport(),
        options(peer_protocols),
    )
    .await
    .unwrap();
    let link = loop {
        if let SessionEvent::Link(Some(link)) = events.recv().await.unwrap() {
            break link;
        }
    };
    Host {
        doc,
        handle,
        events,
        link,
    }
}

async fn join(
    server: &Arc<FakeServer>,
    link: &str,
    version: &str,
    confirm: Confirm,
) -> Result<(Arc<VeilDoc>, SessionHandle), NetError> {
    let doc = Arc::new(VeilDoc::new());
    let (handle, _) = SessionHandle::join_with(
        link,
        doc.clone(),
        config("Guest", version),
        server.transport(),
        confirm,
        options(PEER_PROTOCOLS),
    )
    .await?;
    Ok((doc, handle))
}

async fn next_pending(events: &mut broadcast::Receiver<SessionEvent>) -> Vec<PendingGuest> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(SessionEvent::Pending(pending)) = events.recv().await {
                if !pending.is_empty() {
                    return pending;
                }
            }
        }
    })
    .await
    .expect("a pending guest")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_mode_admits() {
    let server = FakeServer::new();
    let host = host(&server, PEER_PROTOCOLS).await;
    assert!(host.link.starts_with("veil://"));
    let (confirm, asked) = accept(true);
    let (doc, guest) = join(&server, &host.link, "2.0.0", confirm).await.unwrap();
    eventually("guest receives the document", || {
        doc.text() == host.doc.text()
    })
    .await;
    doc.insert(0, "guest: ", Marks::default()).unwrap();
    eventually("host receives the guest edit", || {
        host.doc.text().starts_with("guest: shared text")
    })
    .await;
    assert!(
        asked.lock().unwrap().is_empty(),
        "same version needs no prompt"
    );
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_mode_waits_then_admits() {
    let server = FakeServer::new();
    let mut host = host(&server, PEER_PROTOCOLS).await;
    host.handle.set_join_mode(JoinMode::Approval).await.unwrap();
    let link = host.link.clone();
    let server2 = server.clone();
    let joining = tokio::spawn(async move { join(&server2, &link, "2.0.0", accept(true).0).await });
    let pending = next_pending(&mut host.events).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].name, "Guest");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!joining.is_finished(), "guest waits for approval");
    host.handle.approve(&pending[0].id).await.unwrap();
    let (doc, guest) = joining.await.unwrap().unwrap();
    eventually("approved guest syncs", || doc.text() == host.doc.text()).await;
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reject_cancels() {
    let server = FakeServer::new();
    let mut host = host(&server, PEER_PROTOCOLS).await;
    host.handle.set_join_mode(JoinMode::Approval).await.unwrap();
    let link = host.link.clone();
    let server2 = server.clone();
    let joining = tokio::spawn(async move { join(&server2, &link, "2.0.0", accept(true).0).await });
    let pending = next_pending(&mut host.events).await;
    host.handle.reject(&pending[0].id).await.unwrap();
    let error = joining.await.unwrap().err().expect("rejected");
    assert_eq!(error.to_string(), "The host declined this join request.");
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reset_cancels_pending_and_revokes_link() {
    let server = FakeServer::new();
    let mut host = host(&server, PEER_PROTOCOLS).await;
    host.handle.set_join_mode(JoinMode::Approval).await.unwrap();
    let old = host.link.clone();
    let server2 = server.clone();
    let joining = tokio::spawn(async move { join(&server2, &old, "2.0.0", accept(true).0).await });
    next_pending(&mut host.events).await;
    let fresh = host.handle.reset_link().await.unwrap();
    assert_ne!(fresh, host.link);
    let error = joining
        .await
        .unwrap()
        .err()
        .expect("pending request cancelled");
    assert_eq!(
        error.to_string(),
        "Join request expired or was cancelled. Try joining again."
    );
    let error = join(&server, &host.link, "2.0.0", accept(true).0)
        .await
        .err()
        .expect("old link no longer admits");
    assert_eq!(
        error.to_string(),
        "Server authorization rejected or session ended."
    );
    host.handle.set_join_mode(JoinMode::Auto).await.unwrap();
    let (doc, guest) = join(&server, &fresh, "2.0.0", accept(true).0)
        .await
        .unwrap();
    eventually("the new link works", || doc.text() == host.doc.text()).await;
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_sharing_keeps_admitted_guests() {
    let server = FakeServer::new();
    let host = host(&server, PEER_PROTOCOLS).await;
    let (doc, guest) = join(&server, &host.link, "2.0.0", accept(true).0)
        .await
        .unwrap();
    eventually("guest syncs", || doc.text() == host.doc.text()).await;
    host.handle.stop_sharing().await.unwrap();
    host.doc.insert(0, "after stop ", Marks::default()).unwrap();
    eventually("admitted guest keeps syncing", || {
        doc.text().starts_with("after stop ")
    })
    .await;
    assert!(join(&server, &host.link, "2.0.0", accept(true).0)
        .await
        .is_err());
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn version_mismatch_asks_confirm() {
    let server = FakeServer::new();
    let host = host(&server, PEER_PROTOCOLS).await;
    let (declined, asked) = accept(false);
    let error = join(&server, &host.link, "2.0.1", declined)
        .await
        .err()
        .expect("declined");
    assert_eq!(error.to_string(), "Joining cancelled.");
    assert_eq!(
        asked.lock().unwrap().as_slice(),
        ["You are using Veil 2.0.1; the host is using Veil 2.0.0. Some features may be unavailable."]
    );
    let (accepted, asked) = accept(true);
    let (doc, guest) = join(&server, &host.link, "2.0.1", accepted).await.unwrap();
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "asked once, not again after admission"
    );
    eventually("guest syncs after confirming", || {
        doc.text() == host.doc.text()
    })
    .await;
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peer_generation_1_refused() {
    let server = FakeServer::new();
    let host = host(&server, &[1]).await;
    let (confirm, asked) = accept(true);
    let error = join(&server, &host.link, "2.0.0", confirm)
        .await
        .err()
        .expect("refused");
    assert_eq!(
        error.to_string(),
        "Your app and the host use incompatible collaboration protocols. Open Settings > Updates or ask the host to update Veil."
    );
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(server.requests("/v3/join"), 0, "refused before admission");
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_the_host_ends_the_guest_session() {
    let server = FakeServer::new();
    let host = host(&server, PEER_PROTOCOLS).await;
    let doc = Arc::new(VeilDoc::new());
    let (guest, mut events) = SessionHandle::join_with(
        &host.link,
        doc.clone(),
        config("Guest", "2.0.0"),
        server.transport(),
        accept(true).0,
        options(PEER_PROTOCOLS),
    )
    .await
    .unwrap();
    eventually("guest syncs", || doc.text() == host.doc.text()).await;
    host.handle.close(false).await;
    let ended = AtomicUsize::new(0);
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Ok(event) = events.recv().await {
            if matches!(event, SessionEvent::Status(SessionStatus::Ended { .. })) {
                ended.fetch_add(1, Ordering::SeqCst);
                break;
            }
        }
    })
    .await
    .expect("guest hears the session end");
    assert_eq!(ended.load(Ordering::SeqCst), 1);
    assert!(
        doc.text().starts_with("shared text"),
        "the guest keeps its copy"
    );
    guest.close(false).await;
}
