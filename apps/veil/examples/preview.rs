//! Manual testing: the app window opened in a given state.
//!
//! `cargo run -p veil --example preview -- document`

use futures::{future::BoxFuture, FutureExt};
use gpui::{px, size, AppContext, Bounds, WindowBounds, WindowDecorations, WindowOptions};
use gpui_component::{Root, TitleBar};
use veil_app::{
    hosting::{Hosting, HostingBackend, SavedHosting},
    settings::Section,
    workspace::Workspace,
};

/// Previews never reach a server or the credential store.
struct PreviewHosting;

impl HostingBackend for PreviewHosting {
    fn load(&self) -> SavedHosting {
        SavedHosting {
            server: String::new(),
            official: veil_net::OFFICIAL_SERVER.into(),
            credential: false,
        }
    }
    fn test(&self, _: String, _: Option<String>) -> BoxFuture<'static, Result<(), String>> {
        async { Err("Previews do not connect.".into()) }.boxed()
    }
    fn configure(
        &self,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        async { Err("Previews do not save hosting.".into()) }.boxed()
    }
    fn forget(&self, _: String) -> BoxFuture<'static, Result<(), String>> {
        async { Ok(()) }.boxed()
    }
}

/// A pretend session for the `share` and `people` previews: a link, two
/// collaborators and one guest waiting.
struct PreviewSharing;

struct PreviewSession;

impl veil_app::sharing::SessionControl for PreviewSession {
    fn close(&self) -> BoxFuture<'static, ()> {
        async {}.boxed()
    }
}

impl veil_app::sharing::SharingBackend for PreviewSharing {
    fn share(
        &self,
        doc: std::sync::Arc<veil_doc::VeilDoc>,
        cfg: veil_net::ShareConfig,
    ) -> BoxFuture<'static, Result<veil_app::sharing::Started, String>> {
        use veil_net::{Activity, Participant, PendingGuest, SessionEvent};
        let (sender, events) = futures::channel::mpsc::unbounded();
        let person = |peer_id, name: &str, color: &str, activity| Participant {
            peer_id,
            name: name.into(),
            color: color.into(),
            activity,
            cursor: None,
            markdown: None,
            is_host: false,
        };
        for event in [
            SessionEvent::Link(Some("veil://join/4kq9-tz2m-hx7c".into())),
            SessionEvent::Participants(vec![
                person(
                    doc.peer_id(),
                    &cfg.display_name,
                    &cfg.color,
                    Activity::Document,
                ),
                person(1, "Sam", "#287d69", Activity::Typing),
                person(2, "Priya", "#b54e78", Activity::Away),
            ]),
            SessionEvent::Pending(vec![PendingGuest {
                id: "guest".into(),
                name: "Jordan".into(),
                deadline_ms: 0,
            }]),
        ] {
            let _ = sender.unbounded_send(event);
        }
        std::mem::forget(sender);
        let control: std::sync::Arc<dyn veil_app::sharing::SessionControl> =
            std::sync::Arc::new(PreviewSession);
        async move { Ok(veil_app::sharing::Started { control, events }) }.boxed()
    }

    fn join(
        &self,
        _: String,
        _: std::sync::Arc<veil_doc::VeilDoc>,
        _: veil_net::ShareConfig,
        _: veil_net::Confirm,
    ) -> BoxFuture<'static, Result<veil_app::sharing::Started, String>> {
        async { Err("Previews do not connect.".into()) }.boxed()
    }
}

/// Hosting saved on the public servers.
struct PreviewSaved;

impl HostingBackend for PreviewSaved {
    fn load(&self) -> SavedHosting {
        SavedHosting {
            server: veil_net::OFFICIAL_SERVER.into(),
            official: veil_net::OFFICIAL_SERVER.into(),
            credential: false,
        }
    }
    fn test(&self, s: String, c: Option<String>) -> BoxFuture<'static, Result<(), String>> {
        PreviewHosting.test(s, c)
    }
    fn configure(
        &self,
        s: String,
        c: Option<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        PreviewHosting.configure(s, c)
    }
    fn forget(&self, s: String) -> BoxFuture<'static, Result<(), String>> {
        PreviewHosting.forget(s)
    }
}

const SAMPLE: &str = "## Agenda\n\n**Bold** and *italic*, ~~strike~~, `inline`.\n\n- Item\n  - Nested\n\n1. First\n2. Second\n\n- [x] Done\n- [ ] Follow up\n\n> Quoted\n\n---\n";

fn main() {
    let state = std::env::args().nth(1).unwrap_or_default();
    gpui_platform::application()
        .with_assets(veil_app::assets::AppAssets)
        .run(move |cx| {
            let dirs = veil_app::app::AppDirs::from_env();
            let prefs = veil_app::prefs::load_prefs_from(&dirs.config);
            veil_app::app::init(prefs, dirs, cx);
            cx.set_global(Hosting(std::sync::Arc::new(PreviewHosting)));
            if state == "share" || state == "people" {
                cx.set_global(Hosting(std::sync::Arc::new(PreviewSaved)));
                cx.set_global(veil_app::sharing::Sharing(std::sync::Arc::new(
                    PreviewSharing,
                )));
            }
            let bounds = Bounds::centered(None, size(px(1180.), px(860.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_decorations: Some(WindowDecorations::Client),
                ..TitleBar::window_options()
            };
            let state = state.clone();
            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| {
                    let mut w = Workspace::new(window, cx);
                    if matches!(state.as_str(), "document" | "tabs" | "share" | "people") {
                        w.new_document(window, cx);
                        let tab = w.selected().unwrap();
                        let id = tab.id;
                        // Markdown without an H1 clears the title, so set it after.
                        veil_doc::apply_markdown(&tab.doc, SAMPLE);
                        tab.doc.set_title("Weekly sync");
                        w.refresh_title(id, window, cx);
                    }
                    match state.as_str() {
                        "settings" => {
                            w.open_settings(Section::General, window, cx);
                        }
                        "sharing" => {
                            w.open_settings(Section::Sharing, window, cx);
                        }
                        "keybinds" => {
                            w.open_settings(Section::Keybinds, window, cx);
                        }
                        "share" | "people" => {
                            let id = w.selected().unwrap().id;
                            w.start_share(id, window, cx);
                            if state == "people" {
                                w.toggle_people(true, cx);
                                cx.spawn_in(window, async move |w, cx| {
                                    cx.background_executor()
                                        .timer(std::time::Duration::from_millis(200))
                                        .await;
                                    let _ = w.update_in(cx, |w, window, cx| {
                                        w.close_share_dialog(window, cx)
                                    });
                                })
                                .detach();
                            }
                        }
                        _ => {}
                    }
                    if state == "tabs" {
                        w.new_document(window, cx);
                        w.join_tab(window, cx);
                        let first = w.tabs()[0].id;
                        w.select(first, cx);
                    }
                    w
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
        });
}
