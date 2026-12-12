//! Native Veil sharing protocol formats and compatibility checks.

mod cipher;
mod compat;
mod encoding;
mod peer_code;
mod server_invite;
mod sharing;
mod short_link;

pub use cipher::{invitation_keys, InvitationKeys, Role, SignalCipher, SignalEnvelope};
pub use compat::{
    client_compatibility, compatibility_warning, require_server_compatibility, ClientCompatibility,
    PEER_PROTOCOLS, SERVER_PROTOCOLS,
};
use encoding::lowercase_hex;
pub use encoding::{random_secret, sha256_hex};
pub use peer_code::*;
pub use server_invite::{
    decode_server_invitation, encode_server_invitation, normalize_server, ServerInvitation,
};
pub use sharing::*;
pub use short_link::*;

#[derive(thiserror::Error, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{0}")]
    Incompatible(&'static str),
    #[error("{0}")]
    Crypto(&'static str),
}
