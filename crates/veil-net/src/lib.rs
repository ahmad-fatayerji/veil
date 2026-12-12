//! Native Veil networking: server HTTP client, saved settings and credentials,
//! and the signaling WebSocket. Secrets and decrypted signaling never reach logs.

mod awareness;
mod error;
mod link;
mod server;
mod session;
mod settings;
mod signaling;
mod sync;
#[cfg(test)]
mod test_support;

pub use awareness::{
    participant_color, participant_name, Activity, LocalPresence, MarkdownCursor, Participant,
};
pub use error::NetError;
pub use link::{IceServer, Link, LinkState, LinkStats, PathKind, Phase};
pub use server::{
    keyring_service, Credentials, Method, ServerClient, NO_PUBLIC_HOSTING, OFFICIAL_SERVER,
    PUBLIC_LIMIT, SERVER_FULL,
};
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub use session::testing;
pub use session::{
    Confirm, JoinMode, PendingGuest, ServerTransport, SessionEvent, SessionHandle, SessionStatus,
    ShareConfig, SignalingTransport,
};
pub use settings::{
    load_settings, load_settings_from, save_settings, settings_dir, NetworkSettings,
};
pub use signaling::SignalingSocket;
pub use sync::{DocSync, Transport};
