//! Manual testing: one window, two editors on two documents kept in sync
//! the way two peers are (Loro updates exchanged both ways).
//!
//! `cargo run -p veil-editor --example demo`

use std::sync::Arc;

use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, hsla, prelude::*, px, rgb, size, App, Bounds, Context, Entity, Focusable, Window,
    WindowBounds, WindowOptions,
};
use gpui_platform::application;
use veil_doc::{load_markdown, UpdateSubscription, VeilDoc};
use veil_editor::{Editor, EditorStyle};

/// Every block kind and mark (veil-doc's Markdown round-trip sample).
const SAMPLE: &str = "## Agenda\n\n**Bold** and *italic*, ~~strike~~, `inline`.\n\n- Item\n  - Nested\n\n1. First\n2. Second\n\n- [x] Done\n  - [ ] Follow up\n\n> Quoted\n\n```ts\nconst value = \"<example>\";\n```\n\n---\n\n### End\n";

struct Demo {
    left: Entity<Editor>,
    right: Entity<Editor>,
    _sync: [UpdateSubscription; 2],
}

/// Forwards `from`'s local updates into `to`.
fn relay(from: &VeilDoc, to: Arc<VeilDoc>, cx: &mut App) -> UpdateSubscription {
    let (send, mut updates) = mpsc::unbounded::<Vec<u8>>();
    cx.spawn(async move |_| {
        while let Some(bytes) = updates.next().await {
            let _ = to.import(&bytes);
        }
    })
    .detach();
    from.observe_local_updates(move |bytes| {
        let _ = send.unbounded_send(bytes.to_vec());
    })
}

impl Demo {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accent = hsla(215. / 360., 0.87, 0.45, 1.);
        let host = Arc::new(VeilDoc::new());
        load_markdown(&host, SAMPLE, "demo.md");
        let guest = Arc::new(VeilDoc::new());
        guest
            .import(&host.export_snapshot())
            .expect("snapshot imports");
        let sync = [
            relay(&host, guest.clone(), cx),
            relay(&guest, host.clone(), cx),
        ];
        let left = cx.new(|cx| Editor::new(host, EditorStyle::document(false, accent), window, cx));
        let right =
            cx.new(|cx| Editor::new(guest, EditorStyle::document(true, accent), window, cx));
        window.focus(&left.focus_handle(cx), cx);
        // Show a selection on the right and a caret on the left.
        right.update(cx, |editor, cx| {
            editor.select(
                veil_editor::Selection {
                    anchor: 9,
                    head: 40,
                },
                cx,
            )
        });
        Self {
            left,
            right,
            _sync: sync,
        }
    }
}

impl Render for Demo {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .child(div().flex_1().bg(rgb(0xffffff)).child(self.left.clone()))
            .child(div().flex_1().bg(rgb(0x242424)).child(self.right.clone()))
    }
}

fn main() {
    application().run(|cx: &mut App| {
        veil_editor::init(cx);
        let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Demo::new(window, cx)),
        )
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
