//! End-to-end sharing against a real `veil-server` on loopback.
//!
//! Set `VEIL_SERVER_SOURCE` to a veil-server checkout whose debug binary is
//! built (`cargo build --manifest-path $VEIL_SERVER_SOURCE/Cargo.toml`).
//! Without it every test is skipped. The server runs its public tier, so no
//! host credential is stored or needed.
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;
use veil_doc::{Marks, VeilDoc};
use veil_net::testing::{self, TestOptions};
use veil_net::{
    Confirm, JoinMode, NetError, PendingGuest, ServerClient, SessionEvent, SessionHandle,
    ShareConfig,
};

struct Server {
    child: Child,
    url: String,
    _dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn binary() -> Option<PathBuf> {
    let source = std::env::var_os("VEIL_SERVER_SOURCE")?;
    let name = if cfg!(windows) {
        "veil-server.exe"
    } else {
        "veil-server"
    };
    let binary = PathBuf::from(source).join("target/debug").join(name);
    assert!(
        binary.exists(),
        "VEIL_SERVER_SOURCE is set but {} is not built",
        binary.display()
    );
    Some(binary)
}

/// Starts a loopback server, or returns `None` when the tests are skipped.
async fn server() -> Option<Server> {
    let Some(binary) = binary() else {
        eprintln!("skipped: VEIL_SERVER_SOURCE not set");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    for name in ["turn-secret", "metrics-secret"] {
        std::fs::write(dir.path().join(name), veil_protocol::random_secret(32)).unwrap();
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new(binary)
        .env("HOST_DB", dir.path().join("hosts.sqlite"))
        .env("TURN_SECRET_FILE", dir.path().join("turn-secret"))
        .env("METRICS_SECRET_FILE", dir.path().join("metrics-secret"))
        .env("LISTEN", format!("127.0.0.1:{port}"))
        .env("STUN_URLS", "stun:127.0.0.1:3479")
        .env("TURN_URLS", "turn:127.0.0.1:3479?transport=udp")
        .env("PUBLIC_HOSTING", "on")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start veil-server");
    let server = Server {
        child,
        url: format!("http://127.0.0.1:{port}"),
        _dir: dir,
    };
    let client = ServerClient::new();
    for _ in 0..100 {
        if client.capabilities(&server.url).await.is_ok() {
            return Some(server);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("veil-server did not start");
}

fn config(server: &Server, name: &str) -> ShareConfig {
    ShareConfig {
        server: server.url.clone(),
        display_name: name.into(),
        color: "#336699".into(),
        app_version: "2.0.0".into(),
    }
}

fn confirm() -> Confirm {
    Arc::new(|_| Box::pin(async { true }))
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let done = tokio::time::timeout(Duration::from_secs(30), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(50)).await;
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

async fn host(server: &Server) -> Host {
    let doc = Arc::new(VeilDoc::new());
    doc.insert(0, "shared", Marks::default()).unwrap();
    let (handle, mut events) = testing::share(
        doc.clone(),
        config(server, "Host"),
        Arc::new(ServerClient::new()),
        TestOptions::default(),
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
    server: &Server,
    link: &str,
    test: TestOptions,
) -> Result<(Arc<VeilDoc>, SessionHandle), NetError> {
    let doc = Arc::new(VeilDoc::new());
    let (handle, _) = testing::join(
        link,
        doc.clone(),
        config(server, "Guest"),
        Arc::new(ServerClient::new()),
        confirm(),
        test,
    )
    .await?;
    Ok((doc, handle))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_and_two_guests_converge() {
    let Some(server) = server().await else {
        return;
    };
    let host = host(&server).await;
    let (a, guest_a) = join(&server, &host.link, TestOptions::default())
        .await
        .unwrap();
    let (b, guest_b) = join(&server, &host.link, TestOptions::default())
        .await
        .unwrap();
    eventually("guests receive the document", || {
        a.text() == host.doc.text() && b.text() == host.doc.text()
    })
    .await;
    // Concurrent edits from all three participants.
    a.insert(0, "a ", Marks::default()).unwrap();
    b.insert("shared".len(), " b", Marks::default()).unwrap();
    host.doc.insert(2, "h ", Marks::default()).unwrap();
    eventually("all three converge", || {
        let text = host.doc.text();
        text.contains("a ")
            && text.contains(" b")
            && text.contains("h ")
            && a.text() == text
            && b.text() == text
    })
    .await;
    guest_a.close(false).await;
    guest_b.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_alone_sees_itself() {
    let Some(server) = server().await else {
        return;
    };
    let doc = Arc::new(VeilDoc::new());
    let (handle, mut events) = testing::share(
        doc,
        config(&server, "Host"),
        Arc::new(ServerClient::new()),
        TestOptions::default(),
    )
    .await
    .unwrap();
    let seen = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let SessionEvent::Participants(list) = events.recv().await.unwrap() {
                if list.iter().any(|p| p.name == "Host") {
                    break;
                }
            }
        }
    })
    .await;
    assert!(
        seen.is_ok(),
        "the host's own presence never reached the app"
    );
    handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guest_reconnect_after_drop() {
    let Some(server) = server().await else {
        return;
    };
    let host = host(&server).await;
    let doc = Arc::new(VeilDoc::new());
    let (guest, mut events) = testing::join(
        &host.link,
        doc.clone(),
        config(&server, "Guest"),
        Arc::new(ServerClient::new()),
        confirm(),
        TestOptions::default(),
    )
    .await
    .unwrap();
    let (other, other_guest) = join(&server, &host.link, TestOptions::default())
        .await
        .unwrap();
    eventually("guests sync", || {
        doc.text() == host.doc.text() && other.text() == host.doc.text()
    })
    .await;
    while events.try_recv().is_ok() {}
    testing::drop_links(&guest).await;
    host.doc.insert(0, "after drop ", Marks::default()).unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await {
                Ok(SessionEvent::Warning(notice)) if notice == "Connecting to host\u{2026}" => {
                    break
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(error) => panic!("guest events ended: {error}"),
            }
        }
    })
    .await
    .expect("the dropped link is renegotiated");
    eventually("the other guest keeps syncing", || {
        other.text() == host.doc.text()
    })
    .await;
    eventually("the dropped guest reconnects and catches up", || {
        doc.text() == host.doc.text()
    })
    .await;
    assert!(doc.text().starts_with("after drop shared"));
    other.insert(0, "other ", Marks::default()).unwrap();
    eventually("edits flow through the recovered link", || {
        doc.text().starts_with("other after drop shared")
    })
    .await;
    guest.close(false).await;
    other_guest.close(false).await;
    host.handle.close(false).await;
}

async fn next_pending(events: &mut broadcast::Receiver<SessionEvent>) -> Vec<PendingGuest> {
    tokio::time::timeout(Duration::from_secs(20), async {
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
async fn reset_link_while_pending() {
    let Some(server) = server().await else {
        return;
    };
    let mut host = host(&server).await;
    let (kept, kept_guest) = join(&server, &host.link, TestOptions::default())
        .await
        .unwrap();
    eventually("the admitted guest syncs", || {
        kept.text() == host.doc.text()
    })
    .await;
    host.handle.set_join_mode(JoinMode::Approval).await.unwrap();
    let old = host.link.clone();
    let url = server.url.clone();
    let joining = tokio::spawn(async move {
        let doc = Arc::new(VeilDoc::new());
        let cfg = ShareConfig {
            server: url,
            display_name: "Waiting".into(),
            color: "#336699".into(),
            app_version: "2.0.0".into(),
        };
        testing::join(
            &old,
            doc,
            cfg,
            Arc::new(ServerClient::new()),
            confirm(),
            TestOptions::default(),
        )
        .await
        .map(|_| ())
    });
    let pending = next_pending(&mut host.events).await;
    assert_eq!(pending.len(), 1);
    let fresh = host.handle.reset_link().await.unwrap();
    assert_ne!(fresh, host.link);
    let error = joining
        .await
        .unwrap()
        .expect_err("pending request cancelled");
    assert_eq!(
        error.to_string(),
        "Join request expired or was cancelled. Try joining again."
    );
    assert!(
        join(&server, &host.link, TestOptions::default())
            .await
            .is_err(),
        "the old link no longer resolves"
    );
    host.handle.set_join_mode(JoinMode::Auto).await.unwrap();
    let (doc, guest) = join(&server, &fresh, TestOptions::default()).await.unwrap();
    eventually("the new link admits", || doc.text() == host.doc.text()).await;
    host.doc
        .insert(0, "after reset ", Marks::default())
        .unwrap();
    eventually("the guest admitted before the reset stays", || {
        kept.text() == host.doc.text() && doc.text() == host.doc.text()
    })
    .await;
    kept_guest.close(false).await;
    guest.close(false).await;
    host.handle.close(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_x_generation_refused() {
    let Some(server) = server().await else {
        return;
    };
    let host = host(&server).await;
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let confirm: Confirm = Arc::new(move |_| {
        *count.lock().unwrap() += 1;
        Box::pin(async { true })
    });
    let error = testing::join(
        &host.link,
        Arc::new(VeilDoc::new()),
        config(&server, "Old"),
        Arc::new(ServerClient::new()),
        confirm,
        TestOptions {
            peer_protocols: vec![1],
        },
    )
    .await
    .err()
    .expect("a generation-1 guest is refused");
    assert_eq!(
        error.to_string(),
        "Your app and the host use incompatible collaboration protocols. Open Settings > Updates or ask the host to update Veil."
    );
    assert_eq!(*asked.lock().unwrap(), 0);
    host.handle.close(false).await;
}
