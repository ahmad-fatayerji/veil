//! Live sessions attached to tabs.

use std::sync::{Arc, Mutex};

use futures::{future::BoxFuture, FutureExt};
use veil_net::SessionHandle;

/// What the workspace needs from a live session; [`NetSession`] is the real one.
pub trait SessionControl: Send + Sync + 'static {
    /// Ends the session (a host's guests are disconnected).
    fn close(&self) -> BoxFuture<'static, ()>;
}

/// A tab's session.
pub struct Session {
    /// This app hosts it (otherwise it joined as a guest).
    pub hosted: bool,
    /// A host's sharing link is active.
    pub sharing: bool,
    pub control: Arc<dyn SessionControl>,
}

/// A [`SessionHandle`] run on the app's tokio runtime.
pub struct NetSession(Mutex<Option<SessionHandle>>);

impl NetSession {
    pub fn new(handle: SessionHandle) -> Self {
        Self(Mutex::new(Some(handle)))
    }
}

impl SessionControl for NetSession {
    fn close(&self) -> BoxFuture<'static, ()> {
        let handle = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        async move {
            if let Some(handle) = handle {
                let _ = crate::runtime().spawn(handle.close(false)).await;
            }
        }
        .boxed()
    }
}
