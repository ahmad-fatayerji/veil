//! Sharing, joining and participants.
//!
//! The end-to-end tests run a real `veil-server` on loopback: set
//! `VEIL_SERVER_SOURCE` to a veil-server checkout whose debug binary is built
//! (as for veil-net's `tests/session.rs`). Without it they are skipped.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::{channel::mpsc, future::BoxFuture, FutureExt};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use veil_app::{
    app::AppDirs,
    hosting::{Hosting, HostingBackend, SavedHosting},
    prefs::AppPrefs,
    sharing::{spawn_session, SessionControl, Sharing, SharingBackend, Started},
    workspace::{Choice, TabId, TabKind, Workspace},
};
use veil_doc::VeilDoc;
use veil_net::{
    testing::{self, TestOptions},
    Confirm, JoinMode, SessionEvent, ShareConfig,
};

// Loopback server -------------------------------------------------------------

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

/// Starts a loopback server, or `None` when the tests are skipped.
fn server() -> Option<Server> {
    let Some(source) = std::env::var_os("VEIL_SERVER_SOURCE") else {
        eprintln!("skipped: VEIL_SERVER_SOURCE not set");
        return None;
    };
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
    let client = veil_net::ServerClient::new();
    for _ in 0..100 {
        if veil_app::runtime()
            .block_on(client.capabilities(&server.url))
            .is_ok()
        {
            return Some(server);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("veil-server did not start");
}

/// `SessionHandle::share`/`join` over loopback UDP with a development server.
struct Loopback {
    version: String,
}

impl SharingBackend for Loopback {
    fn app_version(&self) -> String {
        self.version.clone()
    }

    fn share(
        &self,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
    ) -> BoxFuture<'static, Result<Started, String>> {
        let client = Arc::new(veil_net::ServerClient::new());
        spawn_session(async move { testing::share(doc, cfg, client, TestOptions::default()).await })
    }

    fn join(
        &self,
        link: String,
        doc: Arc<VeilDoc>,
        cfg: ShareConfig,
        confirm: Confirm,
    ) -> BoxFuture<'static, Result<Started, String>> {
        let client = Arc::new(veil_net::ServerClient::new());
        spawn_session(async move {
            testing::join(&link, doc, cfg, client, confirm, TestOptions::default()).await
        })
    }
}

// Fakes -----------------------------------------------------------------------

/// Hosting with a fixed server, or none until saved.
#[derive(Default)]
struct FakeHosting {
    server: Mutex<String>,
}

impl HostingBackend for FakeHosting {
    fn load(&self) -> SavedHosting {
        SavedHosting {
            server: self.server.lock().unwrap().clone(),
            official: "https://veil.example".into(),
            credential: false,
        }
    }
    fn test(&self, _: String, _: Option<String>) -> BoxFuture<'static, Result<(), String>> {
        async { Ok(()) }.boxed()
    }
    fn configure(
        &self,
        server: String,
        _: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        *self.server.lock().unwrap() = server.clone();
        async move { Ok(server) }.boxed()
    }
    fn forget(&self, _: String) -> BoxFuture<'static, Result<(), String>> {
        async { Ok(()) }.boxed()
    }
}

struct Idle;
impl SessionControl for Idle {
    fn close(&self) -> BoxFuture<'static, ()> {
        async {}.boxed()
    }
}

/// Records shares; each one gets a link at once.
#[derive(Default)]
struct RecordingSharing {
    shared: Mutex<Vec<String>>,
    senders: Mutex<Vec<mpsc::UnboundedSender<SessionEvent>>>,
}

impl SharingBackend for RecordingSharing {
    fn share(
        &self,
        _: Arc<VeilDoc>,
        cfg: ShareConfig,
    ) -> BoxFuture<'static, Result<Started, String>> {
        self.shared.lock().unwrap().push(cfg.server);
        let (sender, events) = mpsc::unbounded();
        let _ = sender.unbounded_send(SessionEvent::Link(Some("veil://join/fake".into())));
        self.senders.lock().unwrap().push(sender);
        let control: Arc<dyn SessionControl> = Arc::new(Idle);
        async move { Ok(Started { control, events }) }.boxed()
    }
    fn join(
        &self,
        _: String,
        _: Arc<VeilDoc>,
        _: ShareConfig,
        _: Confirm,
    ) -> BoxFuture<'static, Result<Started, String>> {
        async { Err("not used".to_owned()) }.boxed()
    }
}

// Harness ---------------------------------------------------------------------

fn open<'a>(
    dir: &tempfile::TempDir,
    name: &str,
    hosting: Arc<dyn HostingBackend>,
    sharing: Arc<dyn SharingBackend>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let dirs = AppDirs {
        config: dir.path().join("config"),
        data: dir.path().join("data"),
    };
    let prefs = AppPrefs {
        display_name: Some(name.to_owned()),
        ..AppPrefs::default()
    };
    cx.update(|cx| {
        veil_app::app::init(prefs, dirs, cx);
        cx.set_global(Hosting(hosting));
        cx.set_global(Sharing(sharing));
    });
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    cx.run_until_parked();
    (workspace.unwrap(), cx)
}

/// Runs both apps until `done` holds (real networking runs on other threads).
fn wait_until(
    what: &str,
    cxs: &mut [&mut VisualTestContext],
    mut done: impl FnMut(&mut [&mut VisualTestContext]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for cx in cxs.iter_mut() {
            cx.run_until_parked();
        }
        if done(cxs) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn selected(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> TabId {
    workspace.read_with(cx, |w, _| w.selected().unwrap().id)
}

fn link(workspace: &Entity<Workspace>, id: TabId, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |w, _| {
        w.tabs()
            .iter()
            .find(|t| t.id == id)?
            .session
            .as_ref()?
            .link
            .clone()
    })
}

/// Hosts a new document with `text`, returning its tab and link.
fn host(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) -> (TabId, String) {
    let id = workspace.update_in(cx, |w, window, cx| w.new_document(window, cx));
    workspace.update_in(cx, |w, window, cx| {
        let tab = w.selected().unwrap();
        tab.doc.set_title("Notes");
        tab.doc.insert(0, text, Default::default()).unwrap();
        w.refresh_title(id, window, cx);
        w.request_share(id, window, cx);
    });
    wait_until("the invite link", &mut [&mut *cx], |cxs| {
        link(workspace, id, cxs[0]).is_some()
    });
    let invite = link(workspace, id, cx).unwrap();
    assert_eq!(workspace.read_with(cx, |w, _| w.share_dialog()), Some(id));
    (id, invite)
}

/// Opens a Join tab with `invite` filled in and presses Join session.
fn join(workspace: &Entity<Workspace>, invite: &str, cx: &mut VisualTestContext) -> TabId {
    let id = workspace.update_in(cx, |w, window, cx| w.join_tab(window, cx));
    workspace.update_in(cx, |w, window, cx| {
        let tab = w.selected().unwrap();
        let input = tab.start.invitation.clone();
        input.update(cx, |i, cx| i.set_value(invite.to_owned(), window, cx));
        w.join(id, window, cx);
    });
    id
}

fn document_with_session(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> bool {
    workspace.read_with(cx, |w, _| {
        w.selected()
            .is_some_and(|t| t.kind == TabKind::Document && t.session.is_some())
    })
}

// Tests -----------------------------------------------------------------------

#[gpui::test]
fn share_then_join_in_two_workspaces(a: &mut TestAppContext, b: &mut TestAppContext) {
    let Some(server) = server() else { return };
    let hosting = Arc::new(FakeHosting::default());
    *hosting.server.lock().unwrap() = server.url.clone();
    let backend = || -> Arc<dyn SharingBackend> {
        Arc::new(Loopback {
            version: "2.0.0".into(),
        })
    };
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (host_ws, a) = open(&dir_a, "Host", hosting.clone(), backend(), a);
    let (guest_ws, b) = open(&dir_b, "Guest", hosting, backend(), b);

    let (host_tab, invite) = host(&host_ws, "hello from the host", a);
    join(&guest_ws, &invite, b);
    wait_until("the guest's document", &mut [&mut *a, &mut *b], |cxs| {
        document_with_session(&guest_ws, cxs[1])
            && guest_ws.read_with(cxs[1], |w, _| {
                w.selected()
                    .is_some_and(|t| t.doc.text().contains("hello from the host"))
            })
    });
    // Both see each other; the host's status bar says it is shared.
    wait_until("both participants", &mut [&mut *a, &mut *b], |cxs| {
        let host_sees = host_ws.read_with(cxs[0], |w, _| {
            w.tabs()
                .iter()
                .find(|t| t.id == host_tab)
                .is_some_and(|t| t.participants.len() == 2)
        });
        let guest_sees =
            guest_ws.read_with(cxs[1], |w, _| w.selected().unwrap().participants.len() == 2);
        host_sees && guest_sees
    });
    assert_eq!(
        host_ws.read_with(a, |w, _| w.connection(host_tab)),
        veil_app::workspace::Connection::Connected
    );
    let guest_tab = selected(&guest_ws, b);
    assert_eq!(
        guest_ws.read_with(b, |w, _| w.connection(guest_tab)),
        veil_app::workspace::Connection::Connected
    );
    // Edits travel both ways.
    guest_ws.update(b, |w, _| {
        let tab = w.selected().unwrap();
        tab.doc
            .insert(0, "guest says hi. ", Default::default())
            .unwrap();
    });
    wait_until(
        "the guest's edit at the host",
        &mut [&mut *a, &mut *b],
        |cxs| {
            host_ws.read_with(cxs[0], |w, _| {
                w.tabs()
                    .iter()
                    .find(|t| t.id == host_tab)
                    .is_some_and(|t| t.doc.text().contains("guest says hi."))
            })
        },
    );
    // Presence: the guest's selection shows in the host's editor.
    let guest_peer = guest_ws.read_with(b, |w, _| w.selected().unwrap().doc.peer_id());
    guest_ws.update(b, |w, cx| {
        let editor = w.selected().unwrap().editor.clone();
        editor.update(cx, |e, cx| {
            e.select(veil_editor::Selection { anchor: 0, head: 5 }, cx)
        });
    });
    wait_until(
        "the guest's cursor at the host",
        &mut [&mut *a, &mut *b],
        |cxs| {
            host_ws.read_with(cxs[0], |w, cx| {
                w.tabs().iter().find(|t| t.id == host_tab).is_some_and(|t| {
                    t.editor
                        .read(cx)
                        .resolved_remote_cursors()
                        .iter()
                        .any(|(peer, range)| *peer == guest_peer && *range == (0..5))
                })
            })
        },
    );
    drop(server);
}

/// Typing with the Share dialog open goes to its name field, not the document.
#[gpui::test]
fn share_dialog_takes_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let hosting = Arc::new(FakeHosting::default());
    *hosting.server.lock().unwrap() = "https://veil.example".into();
    let sharing = Arc::new(RecordingSharing::default());
    let (workspace, cx) = open(&dir, "", hosting, sharing.clone(), cx);
    let id = workspace.update_in(cx, |w, window, cx| {
        let id = w.new_document(window, cx);
        w.selected()
            .unwrap()
            .doc
            .insert(0, "body", Default::default())
            .unwrap();
        w.request_share(id, window, cx);
        id
    });
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.share_dialog()), Some(id));
    cx.simulate_input("Alex");
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| {
        let doc = &w.selected().unwrap().doc;
        assert_eq!(doc.text().trim_end(), "body");
        assert_eq!(
            doc.title(),
            "",
            "the title field behind the dialog stays empty"
        );
        assert_eq!(veil_app::workspace::display_name(cx), "Alex");
    });
    // Enter creates the invite link.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        *sharing.shared.lock().unwrap(),
        ["https://veil.example".to_owned()]
    );
}

/// Review Focus 3.
#[gpui::test]
fn missing_hosting_shows_inline_setup_and_resumes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let hosting = Arc::new(FakeHosting::default());
    let sharing = Arc::new(RecordingSharing::default());
    let (workspace, cx) = open(&dir, "Alex", hosting.clone(), sharing.clone(), cx);

    // Cancel leaves the document local and editable.
    let first = workspace.update_in(cx, |w, window, cx| {
        let id = w.new_document(window, cx);
        w.request_share(id, window, cx);
        id
    });
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert!(w.settings().is_none());
        assert_eq!(w.share_dialog(), Some(first));
        assert_eq!(w.pending_share(), Some(first));
    });
    assert!(cx.debug_bounds("share-setup-name").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    workspace.update(cx, |w, _| {
        assert!(w.settings().is_none());
        assert_eq!(w.pending_share(), None);
        let tab = w.selected().unwrap();
        assert!(tab.session.is_none());
        tab.doc.insert(0, "still mine", Default::default()).unwrap();
        assert!(tab.doc.text().starts_with("still mine"));
    });
    assert!(sharing.shared.lock().unwrap().is_empty());

    // Save: sharing continues on the saved server.
    let id = workspace.update_in(cx, |w, window, cx| {
        let id = w.selected().unwrap().id;
        w.request_share(id, window, cx);
        id
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        *sharing.shared.lock().unwrap(),
        ["https://veil.example".to_owned()]
    );
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.pending_share(), None);
        assert_eq!(w.share_dialog(), Some(id));
        let session = w.selected().unwrap().session.as_ref().unwrap();
        assert_eq!(session.link.as_deref(), Some("veil://join/fake"));
    });

    // Copy directly from the read-only field, not the separate Copy button.
    let field = cx.debug_bounds("invite-link").unwrap();
    cx.simulate_click(field.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-a ctrl-c");
    cx.run_until_parked();
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
    assert_eq!(copied.text().unwrap(), "veil://join/fake");
}

/// Review Focus 4.
#[gpui::test]
fn version_mismatch_confirm_decline_leaves_no_tab(a: &mut TestAppContext, b: &mut TestAppContext) {
    let Some(server) = server() else { return };
    let hosting = Arc::new(FakeHosting::default());
    *hosting.server.lock().unwrap() = server.url.clone();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let host_backend: Arc<dyn SharingBackend> = Arc::new(Loopback {
        version: "2.0.0".into(),
    });
    let guest_backend: Arc<dyn SharingBackend> = Arc::new(Loopback {
        version: "2.0.1".into(),
    });
    let (host_ws, a) = open(&dir_a, "Host", hosting.clone(), host_backend, a);
    let (guest_ws, b) = open(&dir_b, "Guest", hosting, guest_backend, b);

    let (_, invite) = host(&host_ws, "secret plans", a);
    let join_tab = join(&guest_ws, &invite, b);
    wait_until(
        "the compatibility question",
        &mut [&mut *a, &mut *b],
        |cxs| guest_ws.read_with(cxs[1], |w, _| w.prompt().is_some()),
    );
    guest_ws.read_with(b, |w, _| {
        let (title, message) = w.prompt().unwrap();
        assert_eq!(title, "Session compatibility");
        assert_eq!(
            message,
            "You are using Veil 2.0.1; the host is using Veil 2.0.0. Some features may be unavailable."
        );
    });
    guest_ws.update(b, |w, cx| w.resolve_prompt(Choice::Cancel, cx));
    wait_until("the join to end", &mut [&mut *a, &mut *b], |cxs| {
        guest_ws.read_with(cxs[1], |w, _| w.joining().is_none())
    });
    guest_ws.read_with(b, |w, _| {
        assert!(
            w.tabs().iter().all(|t| t.kind != TabKind::Document),
            "no half-joined tab"
        );
        let tab = w.selected().unwrap();
        assert_eq!(tab.id, join_tab);
        assert_eq!(tab.kind, TabKind::Join);
        assert!(tab.session.is_none());
        assert!(!tab.start.busy);
        assert_eq!(w.error(), Some("Joining cancelled."));
    });
    drop(server);
}

#[gpui::test]
fn approval_mode_shows_pending_and_admits(a: &mut TestAppContext, b: &mut TestAppContext) {
    let Some(server) = server() else { return };
    let hosting = Arc::new(FakeHosting::default());
    *hosting.server.lock().unwrap() = server.url.clone();
    let backend = || -> Arc<dyn SharingBackend> {
        Arc::new(Loopback {
            version: "2.0.0".into(),
        })
    };
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (host_ws, a) = open(&dir_a, "Host", hosting.clone(), backend(), a);
    let (guest_ws, b) = open(&dir_b, "Guest", hosting, backend(), b);

    let (host_tab, invite) = host(&host_ws, "approved readers only", a);
    host_ws.update_in(a, |w, window, cx| {
        w.set_join_mode(host_tab, JoinMode::Approval, window, cx)
    });
    wait_until("approval mode", &mut [&mut *a], |cxs| {
        host_ws.read_with(cxs[0], |w, _| !w.share_busy())
    });
    assert_eq!(
        host_ws.read_with(a, |w, _| w.share_error().map(str::to_owned)),
        None
    );

    join(&guest_ws, &invite, b);
    wait_until("the join request", &mut [&mut *a, &mut *b], |cxs| {
        host_ws.read_with(cxs[0], |w, _| {
            w.tabs()
                .iter()
                .find(|t| t.id == host_tab)
                .and_then(|t| t.session.as_ref())
                .is_some_and(|s| s.pending.iter().any(|g| g.name == "Guest"))
        })
    });
    assert!(!document_with_session(&guest_ws, b), "the guest waits");
    let guest = host_ws.read_with(a, |w, _| {
        let session = w.selected().unwrap().session.as_ref().unwrap();
        session.pending[0].id.clone()
    });
    host_ws.update_in(a, |w, window, cx| w.approve(host_tab, guest, window, cx));
    wait_until("the admitted guest", &mut [&mut *a, &mut *b], |cxs| {
        document_with_session(&guest_ws, cxs[1])
            && guest_ws.read_with(cxs[1], |w, _| {
                w.selected()
                    .is_some_and(|t| t.doc.text().contains("approved readers only"))
            })
    });
    host_ws.read_with(a, |w, _| {
        let session = w.selected().unwrap().session.as_ref().unwrap();
        assert!(session.pending.is_empty());
    });
    drop(server);
}
