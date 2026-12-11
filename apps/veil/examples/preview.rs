//! Manual testing: the app window opened in a given state.
//!
//! `cargo run -p veil --example preview -- document`

use gpui::{px, size, AppContext, Bounds, WindowBounds, WindowDecorations, WindowOptions};
use gpui_component::{Root, TitleBar};
use futures::{future::BoxFuture, FutureExt};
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
    fn configure(&self, _: String, _: Option<String>) -> BoxFuture<'static, Result<String, String>> {
        async { Err("Previews do not save hosting.".into()) }.boxed()
    }
    fn forget(&self, _: String) -> BoxFuture<'static, Result<(), String>> {
        async { Ok(()) }.boxed()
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
                    if state == "document" || state == "tabs" {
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
