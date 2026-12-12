//! Manual testing: one window, two editors on two documents kept in sync
//! the way two peers are (Loro updates exchanged both ways).
//!
//! `cargo run -p veil-editor --example demo`

use std::sync::Arc;

use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, hsla, prelude::*, px, rgb, size, App, Bounds, Context, Entity, Focusable, Hsla,
    Subscription, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use veil_doc::{load_markdown, UpdateSubscription, VeilDoc};
use veil_editor::{Editor, EditorEvent, EditorStyle, RemoteCursor};

/// Every block kind and mark (veil-doc's Markdown round-trip sample).
const SAMPLE: &str = "## Agenda\n\n**Bold** and *italic*, ~~strike~~, `inline`.\n\n- Item\n  - Nested\n\n1. First\n2. Second\n\n- [x] Done\n  - [ ] Follow up\n\n> Quoted\n\n```ts\nconst value = \"<example>\";\n```\n\n---\n\n### End\n";

struct Demo {
    left: Entity<Editor>,
    right: Entity<Editor>,
    _sync: [UpdateSubscription; 2],
    _presence: [Subscription; 2],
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

/// Shows `from`'s selection as a collaborator cursor in `to`, like presence.
fn mirror_presence(
    from: &Entity<Editor>,
    to: Entity<Editor>,
    peer_id: u64,
    name: &'static str,
    color: Hsla,
    cx: &mut App,
) -> Subscription {
    cx.subscribe(from, move |from, event: &EditorEvent, cx| {
        if !matches!(event, EditorEvent::SelectionChanged | EditorEvent::Edited) {
            return;
        }
        let cursors = from
            .read(cx)
            .local_cursor()
            .map(|(anchor, head)| RemoteCursor {
                markdown: None,
                peer_id,
                name: name.into(),
                color,
                anchor,
                head,
            })
            .into_iter()
            .collect();
        to.update(cx, |editor, cx| editor.set_remote_cursors(cursors, cx));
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
        let presence = [
            mirror_presence(
                &left,
                right.clone(),
                1,
                "Host",
                hsla(0.95, 0.7, 0.55, 1.),
                cx,
            ),
            mirror_presence(
                &right,
                left.clone(),
                2,
                "Guest",
                hsla(0.4, 0.7, 0.4, 1.),
                cx,
            ),
        ];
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
            _presence: presence,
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
