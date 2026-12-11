use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{lowercase_hex, ProtocolError};

const PREFIX: &str = "veil-p2p:v1:";
const LIMIT: usize = 96 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerCodeKind {
    Offer,
    Answer,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerCode {
    pub version: u8,
    pub kind: PeerCodeKind,
    pub session_id: String,
    pub connection_id: String,
    pub invite: String,
    pub client_id: u32,
    pub expires_at: u64,
    pub sdp: String,
}

pub fn encode_peer_code(code: &PeerCode) -> String {
    format!(
        "{PREFIX}{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(code).expect("serializable peer code"))
    )
}

pub fn decode_peer_code(
    code: &str,
    kind: PeerCodeKind,
    now_ms: u64,
) -> Result<PeerCode, ProtocolError> {
    let code = code.trim();
    let encoded = code
        .strip_prefix(PREFIX)
        .filter(|_| code.len() <= LIMIT)
        .ok_or(ProtocolError::Invalid("Paste a valid Veil P2P code."))?;
    const DAMAGED: ProtocolError = ProtocolError::Invalid("The P2P code is damaged or incomplete.");
    let bytes = URL_SAFE_NO_PAD.decode(encoded).map_err(|_| DAMAGED)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| DAMAGED)?;
    if !value.is_object() {
        return Err(ProtocolError::Invalid("Invalid P2P code."));
    }
    if value["version"].as_u64() != Some(1) {
        return Err(ProtocolError::Incompatible("Incompatible P2P protocol."));
    }
    let kind_name = match kind {
        PeerCodeKind::Offer => "offer",
        PeerCodeKind::Answer => "answer",
    };
    if value["kind"].as_str() != Some(kind_name) {
        return Err(ProtocolError::Invalid(match kind {
            PeerCodeKind::Offer => "Paste a host invitation, not the other code.",
            PeerCodeKind::Answer => "Paste a guest response, not the other code.",
        }));
    }
    for (key, len) in [("sessionId", 32), ("connectionId", 32), ("invite", 64)] {
        if !value[key].as_str().is_some_and(|s| lowercase_hex(s, len)) {
            return Err(ProtocolError::Invalid(
                "Invalid P2P identity or credential.",
            ));
        }
    }
    if !value["clientId"]
        .as_u64()
        .is_some_and(|id| u32::try_from(id).is_ok())
    {
        return Err(ProtocolError::Invalid("Invalid peer identity."));
    }
    if !value["expiresAt"].as_u64().is_some_and(|expires| {
        expires > now_ms
            && expires <= now_ms.saturating_add(660_000)
            && expires <= 9_007_199_254_740_991
    }) {
        return Err(ProtocolError::Invalid(
            "This code has expired. Ask the host for a fresh invitation.",
        ));
    }
    let valid_sdp = |sdp: &str| {
        sdp.encode_utf16().count() <= 64 * 1024
            && sdp.starts_with("v=0\r\n")
            && sdp.contains("m=application ")
            && sdp.contains("a=sctp-port:")
            && sdp.lines().any(|line| {
                let Some(prefix) = line.get(.."a=fingerprint:sha-256 ".len()) else {
                    return false;
                };
                if !prefix.eq_ignore_ascii_case("a=fingerprint:sha-256 ") {
                    return false;
                }
                let parts: Vec<_> = line[prefix.len()..].split(':').collect();
                parts.len() == 32
                    && parts
                        .iter()
                        .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
            })
    };
    if !value["sdp"].as_str().is_some_and(valid_sdp) {
        return Err(ProtocolError::Invalid(
            "Invalid encrypted data-channel connection information.",
        ));
    }
    serde_json::from_value(value).map_err(|_| DAMAGED)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IceKind {
    Stun,
    Turn,
}

pub fn validate_ice_server_url(value: &str, kind: IceKind) -> Result<String, ProtocolError> {
    let invalid = ProtocolError::Invalid(match kind {
        IceKind::Stun => "Enter a valid STUN server address.",
        IceKind::Turn => "Enter a valid TURN server address.",
    });
    let value = value.trim();
    let (scheme, address) = value.split_once(':').ok_or(invalid)?;
    let expected = match kind {
        IceKind::Stun => ["stun", "stuns"],
        IceKind::Turn => ["turn", "turns"],
    };
    if !expected.contains(&scheme) {
        return Err(invalid);
    }
    let authority = if let Some((authority, query)) = address.split_once('?') {
        if !matches!(query, "transport=udp" | "transport=tcp") {
            return Err(invalid);
        }
        authority
    } else {
        address
    };
    let port = if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or(invalid)?;
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
            return Err(invalid);
        }
        if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':').ok_or(invalid)?)
        }
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(invalid);
        }
        port
    };
    if let Some(port) = port {
        if !(1..=5).contains(&port.len()) || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid);
        }
        if port
            .parse::<u16>()
            .ok()
            .filter(|&value| value != 0)
            .is_none()
        {
            return Err(ProtocolError::Invalid("Invalid network server port."));
        }
    }
    Ok(value.to_owned())
}
