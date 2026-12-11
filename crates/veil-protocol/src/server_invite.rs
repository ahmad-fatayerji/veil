use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{lowercase_hex, ProtocolError};

const INVITATION_PREFIX: &str = "veil-invite:v2:";
const INVALID_INVITATION: ProtocolError =
    ProtocolError::Invalid("Invalid or expired Veil invitation.");

pub fn normalize_server(value: &str, local_development: bool) -> Result<String, ProtocolError> {
    const INVALID: ProtocolError =
        ProtocolError::Invalid("Enter an HTTPS server address without a path or credentials.");
    let url = Url::parse(value.trim()).map_err(|_| INVALID)?;
    let allowed_scheme = url.scheme() == "https"
        || (local_development && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    if !allowed_scheme
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(INVALID);
    }
    Ok(url.origin().ascii_serialization())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInvitation {
    pub version: u8,
    pub server: String,
    pub session_id: String,
    pub invite_id: String,
    pub secret: String,
    pub host_client_id: u32,
    pub expires_at: u64,
}

pub fn encode_server_invitation(invitation: &ServerInvitation) -> String {
    format!(
        "{INVITATION_PREFIX}{}",
        STANDARD.encode(serde_json::to_vec(invitation).expect("serializable invitation"))
    )
}

pub fn decode_server_invitation(
    code: &str,
    local_development: bool,
    now_ms: u64,
) -> Result<ServerInvitation, ProtocolError> {
    if code.starts_with("veil-p2p:") {
        return Err(ProtocolError::Incompatible(
            "This older manual invitation is incompatible. Ask for a new Veil invitation.",
        ));
    }
    let encoded = code
        .strip_prefix(INVITATION_PREFIX)
        .filter(|_| code.encode_utf16().count() <= 4096)
        .ok_or(ProtocolError::Invalid("Paste a valid Veil invitation."))?;
    let bytes = STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .map_err(|_| ProtocolError::Invalid("Invalid signaling encoding."))?;
    let mut invitation: ServerInvitation =
        serde_json::from_slice(&bytes).map_err(|_| INVALID_INVITATION)?;
    if invitation.version != 2
        || !lowercase_hex(&invitation.session_id, 32)
        || !lowercase_hex(&invitation.invite_id, 32)
        || !lowercase_hex(&invitation.secret, 64)
        || invitation.expires_at <= now_ms
        || invitation.expires_at > now_ms.saturating_add(601_000)
        || invitation.expires_at > 9_007_199_254_740_991
    {
        return Err(INVALID_INVITATION);
    }
    invitation.server = normalize_server(&invitation.server, local_development)?;
    Ok(invitation)
}
