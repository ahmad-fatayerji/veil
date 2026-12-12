//! Collaborators' carets and selections.

use std::{collections::HashMap, ops::Range, time::Duration};

use gpui::{Context, Hsla};

use crate::editor::{Editor, RemoteCursor};

/// A name label hides after this long without movement.
const LABEL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct Labels {
    /// Per peer: the movement count and whether the label shows.
    peers: HashMap<u64, (u64, bool)>,
}

/// A resolved remote cursor, ready to paint.
pub(crate) struct ResolvedCursor {
    pub peer_id: u64,
    pub color: Hsla,
    pub name: String,
    pub range: Range<usize>,
    pub head: usize,
    pub label: bool,
}

impl Editor {
    /// Replaces the collaborators' cursors (from presence). Labels of
    /// cursors that moved show again for two seconds.
    pub fn set_remote_cursors(&mut self, cursors: Vec<RemoteCursor>, cx: &mut Context<Self>) {
        let moved: Vec<u64> = cursors
            .iter()
            .filter(|c| {
                !self.remote_cursors.iter().any(|old| {
                    old.peer_id == c.peer_id
                        && old.anchor == c.anchor
                        && old.head == c.head
                        && old.markdown == c.markdown
                })
            })
            .map(|c| c.peer_id)
            .collect();
        self.labels
            .peers
            .retain(|peer, _| cursors.iter().any(|c| c.peer_id == *peer));
        for peer in moved {
            let entry = self.labels.peers.entry(peer).or_insert((0, true));
            entry.0 += 1;
            entry.1 = true;
            let generation = entry.0;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LABEL_TIMEOUT).await;
                let _ = this.update(cx, |editor, cx| {
                    if let Some(state) = editor.labels.peers.get_mut(&peer) {
                        if state.0 == generation {
                            state.1 = false;
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        self.remote_cursors = cursors;
        cx.notify();
    }

    /// Whether a collaborator's name label is showing.
    #[doc(hidden)]
    pub fn remote_label_visible(&self, peer_id: u64) -> bool {
        self.labels.peers.get(&peer_id).is_some_and(|s| s.1)
    }

    /// Each collaborator's selection in the document's current state;
    /// cursors that do not resolve are skipped.
    #[doc(hidden)]
    pub fn resolved_remote_cursors(&self) -> Vec<(u64, Range<usize>)> {
        self.remote_cursors
            .iter()
            .zip(self.resolve_remote())
            .filter_map(|(c, r)| r.map(|r| (c.peer_id, r.range)))
            .collect()
    }

    fn resolve_remote(&self) -> Vec<Option<ResolvedCursor>> {
        self.remote_cursors
            .iter()
            .map(|c| {
                let (anchor, head) = match (&self.source, &c.markdown) {
                    (Some(_), Some(markdown)) => self.resolve_markdown(markdown)?,
                    (None, None) if !c.anchor.is_empty() && !c.head.is_empty() => (
                        self.doc.resolve_cursor(&c.anchor)?,
                        self.doc.resolve_cursor(&c.head)?,
                    ),
                    // Offsets do not cross modes. Activity is shared in both.
                    _ => return None,
                };
                Some(ResolvedCursor {
                    peer_id: c.peer_id,
                    color: c.color,
                    name: c.name.clone(),
                    range: anchor.min(head)..anchor.max(head),
                    head,
                    label: self.remote_label_visible(c.peer_id),
                })
            })
            .collect()
    }

    /// Resolved cursors to paint.
    pub(crate) fn remote_to_paint(&self) -> Vec<ResolvedCursor> {
        self.resolve_remote().into_iter().flatten().collect()
    }
}
