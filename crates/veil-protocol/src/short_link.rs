use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hkdf::Hkdf;
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

use crate::{
    decode_share_link, encode_share_link, normalize_server, sha256_hex, sharing::json,
    ProtocolError, ShareInvitation,
};

const INVALID_LINK: ProtocolError = ProtocolError::Invalid("Invalid Veil link.");
const INVALID_RECORD: ProtocolError = ProtocolError::Invalid("Invalid encrypted invitation.");

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ShortLink {
    pub server: String,
    pub code: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedInvitation {
    pub reference: String,
    pub lookup_hash: String,
    pub nonce: String,
    pub ciphertext: String,
}

pub enum ParsedLink {
    Short(ShortLink),
    Full(ShareInvitation),
}

fn js_component(value: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("write to string");
        }
    }
    encoded
}

pub fn encode_short_link(link: &ShortLink) -> String {
    let authority = link.server.strip_prefix("https://").unwrap_or(&link.server);
    format!("veil://join/{}/{}", js_component(authority), link.code)
}

pub fn decode_short_link(value: &str, development: bool) -> Result<ShortLink, ProtocolError> {
    let trimmed = value.trim();
    let (authority, code) = trimmed
        .strip_prefix("veil://join/")
        .filter(|_| value.encode_utf16().count() <= 4096)
        .and_then(|path| path.split_once('/'))
        .ok_or(INVALID_LINK)?;
    if authority.is_empty()
        || authority.contains(['?', '#'])
        || code.len() != 22
        || URL_SAFE_NO_PAD.decode(code).map_or(true, |v| v.len() != 16)
    {
        return Err(INVALID_LINK);
    }
    let decoded = percent_decode_str(authority)
        .decode_utf8()
        .map_err(|_| INVALID_LINK)?;
    let server = if decoded.starts_with("http://") {
        normalize_server(&decoded, development)?
    } else {
        normalize_server(&format!("https://{decoded}"), development)?
    };
    let link = ShortLink {
        server,
        code: code.to_owned(),
    };
    if encode_short_link(&link) != trimmed {
        return Err(INVALID_LINK);
    }
    Ok(link)
}

pub fn parse_share_link(value: &str, development: bool) -> Result<ParsedLink, ProtocolError> {
    if value.trim().split('/').count() == 5 {
        decode_short_link(value, development).map(ParsedLink::Short)
    } else {
        decode_share_link(value, development).map(ParsedLink::Full)
    }
}

struct ShortKeys {
    reference: String,
    lookup: String,
    key: [u8; 32],
    aad: Vec<u8>,
}

/// The `(reference, lookup)` pair a guest sends to `/v3/invitations/resolve`.
pub fn short_link_lookup(link: &ShortLink) -> Result<(String, String), ProtocolError> {
    let keys = short_link_keys(link)?;
    Ok((keys.reference, keys.lookup))
}

fn short_link_keys(link: &ShortLink) -> Result<ShortKeys, ProtocolError> {
    let code = URL_SAFE_NO_PAD
        .decode(&link.code)
        .map_err(|_| INVALID_LINK)?;
    if code.len() != 16 {
        return Err(INVALID_LINK);
    }
    let hkdf = Hkdf::<Sha256>::new(Some(link.server.as_bytes()), &code);
    let derive = |info: &[u8]| {
        let mut bytes = [0; 32];
        hkdf.expand(info, &mut bytes)
            .expect("valid invitation key length");
        bytes
    };
    let reference = hex::encode(derive(b"veil.short-invitation.v1:reference"));
    let aad = json(&["veil.short-invitation.v1", link.server.as_str(), &reference]);
    Ok(ShortKeys {
        reference,
        lookup: hex::encode(derive(b"veil.short-invitation.v1:lookup")),
        key: derive(b"veil.short-invitation.v1:encryption"),
        aad,
    })
}

pub fn encrypt_short_invitation(invitation: &ShareInvitation) -> (String, EncryptedInvitation) {
    let mut code = [0; 16];
    let mut nonce = [0; 12];
    getrandom::fill(&mut code).expect("operating system randomness is available");
    getrandom::fill(&mut nonce).expect("operating system randomness is available");
    let link = ShortLink {
        server: invitation.server.clone(),
        code: URL_SAFE_NO_PAD.encode(code),
    };
    let keys = short_link_keys(&link).expect("valid generated short code");
    let plaintext = encode_share_link(invitation);
    let ciphertext = Aes256Gcm::new((&keys.key).into())
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: plaintext.as_bytes(),
                aad: &keys.aad,
            },
        )
        .expect("share invitation is within the cipher limit");
    (
        encode_short_link(&link),
        EncryptedInvitation {
            reference: keys.reference,
            lookup_hash: sha256_hex(&keys.lookup),
            nonce: URL_SAFE_NO_PAD.encode(nonce),
            ciphertext: URL_SAFE_NO_PAD.encode(ciphertext),
        },
    )
}

pub fn decrypt_short_invitation(
    link: &ShortLink,
    record: &Value,
    development: bool,
) -> Result<ShareInvitation, ProtocolError> {
    let nonce = record["nonce"]
        .as_str()
        .filter(|v| v.len() == 16)
        .ok_or(INVALID_RECORD)?;
    let ciphertext = record["ciphertext"]
        .as_str()
        .filter(|v| v.len() <= 8192)
        .ok_or(INVALID_RECORD)?;
    let keys = short_link_keys(link)?;
    let nonce: [u8; 12] = URL_SAFE_NO_PAD
        .decode(nonce)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(INVALID_RECORD)?;
    let ciphertext = URL_SAFE_NO_PAD
        .decode(ciphertext)
        .map_err(|_| INVALID_RECORD)?;
    let plain = Aes256Gcm::new((&keys.key).into())
        .decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &ciphertext,
                aad: &keys.aad,
            },
        )
        .map_err(|_| INVALID_RECORD)?;
    let invite = decode_share_link(
        std::str::from_utf8(&plain).map_err(|_| INVALID_RECORD)?,
        development,
    )?;
    if invite.server != link.server {
        return Err(ProtocolError::Invalid(
            "Invitation server does not match its link.",
        ));
    }
    Ok(invite)
}
