use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ProtocolError;

pub const SERVER_PROTOCOLS: &[u32] = &[2];
pub const PEER_PROTOCOLS: &[u32] = &[2];
const INVALID_COMPATIBILITY: ProtocolError =
    ProtocolError::Invalid("Invalid compatibility information.");

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCompatibility {
    pub app_version: String,
    pub server_protocols: Vec<u32>,
    pub peer_protocols: Vec<u32>,
}

fn generations(value: &Value) -> Result<Vec<u32>, ProtocolError> {
    let values = value
        .as_array()
        .filter(|values| (1..=8).contains(&values.len()))
        .ok_or(INVALID_COMPATIBILITY)?;
    let mut result = Vec::with_capacity(values.len());
    for value in values {
        let n = value
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (1.0..=1_000_000.0).contains(n))
            .ok_or(INVALID_COMPATIBILITY)? as u32;
        if result.contains(&n) {
            return Err(INVALID_COMPATIBILITY);
        }
        result.push(n);
    }
    Ok(result)
}

pub fn client_compatibility(value: &Value) -> Result<ClientCompatibility, ProtocolError> {
    let version = value["appVersion"]
        .as_str()
        .filter(|version| {
            version.len() <= 64
                && version.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
        })
        .ok_or(INVALID_COMPATIBILITY)?;
    Ok(ClientCompatibility {
        app_version: version.to_owned(),
        server_protocols: generations(&value["serverProtocols"])?,
        peer_protocols: generations(&value["peerProtocols"])?,
    })
}

pub fn require_server_compatibility(
    client: &ClientCompatibility,
    supported: &[u32],
) -> Result<(), ProtocolError> {
    if client
        .server_protocols
        .iter()
        .any(|generation| supported.contains(generation))
    {
        return Ok(());
    }
    Err(ProtocolError::Incompatible("This app and server use incompatible protocols. Update Veil or ask the operator to update the server."))
}

pub fn compatibility_warning(
    client: &ClientCompatibility,
    host: Option<&ClientCompatibility>,
) -> Result<String, ProtocolError> {
    let peers = host.map_or(PEER_PROTOCOLS, |host| &host.peer_protocols);
    if !client
        .peer_protocols
        .iter()
        .any(|generation| peers.contains(generation))
    {
        return Err(ProtocolError::Incompatible("This session uses an unsupported collaboration protocol. Update Veil or ask the host to update their app."));
    }
    Ok(match host {
        None => "Compatibility could not be verified. The server or host does not provide version information. Some features may be unavailable.".to_owned(),
        Some(host) if client.app_version == host.app_version => String::new(),
        Some(host) => format!("You are using Veil {}; the host is using Veil {}. Some features may be unavailable.", client.app_version, host.app_version),
    })
}
