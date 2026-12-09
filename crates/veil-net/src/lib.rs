//! Native Veil networking: server HTTP client, saved settings and credentials,
//! and the signaling WebSocket. Secrets and decrypted signaling never reach logs.

mod error;
mod link;
mod server;
mod settings;
mod signaling;
#[cfg(test)]
mod test_support;

pub use error::NetError;
pub use link::{IceServer, Link, LinkState, PathKind, Phase};
pub use server::{
    Credentials, Method, ServerClient, NO_PUBLIC_HOSTING, OFFICIAL_SERVER, PUBLIC_LIMIT,
    SERVER_FULL,
};
pub use settings::{
    load_settings, load_settings_from, save_settings, settings_dir, NetworkSettings,
};
pub use signaling::SignalingSocket;
