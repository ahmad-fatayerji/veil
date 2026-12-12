use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
    Engine as _,
};
use hkdf::Hkdf;
use p256::{
    ecdh::EphemeralSecret,
    ecdsa::{
        signature::{Signer, Verifier},
        Signature, SigningKey, VerifyingKey,
    },
    elliptic_curve::{rand_core::OsRng, sec1::ToEncodedPoint},
    PublicKey,
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::{
    client_compatibility, invitation_keys, lowercase_hex, normalize_server, ClientCompatibility,
    InvitationKeys, ProtocolError, ServerInvitation,
};

const INVALID_LINK: ProtocolError = ProtocolError::Invalid("Invalid Veil link.");
const INVALID_KEY: ProtocolError = ProtocolError::Invalid("Invalid sharing key.");

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInvitation {
    pub version: u8,
    pub server: String,
    pub session_id: String,
    pub group_id: String,
    pub secret: String,
    pub host_client_id: u32,
    pub host_public: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareHandshake {
    pub version: u8,
    pub session_id: String,
    pub group_id: String,
    pub invite_id: String,
    pub host_client_id: u32,
    pub guest_client_id: u32,
    pub guest_public: String,
    pub host_exchange: String,
}

pub struct ShareIdentity {
    pub public_key: String,
    private: SigningKey,
}

pub struct Exchange {
    pub public_key: String,
    private: EphemeralSecret,
}

pub fn create_share_identity() -> ShareIdentity {
    let private = SigningKey::random(&mut OsRng);
    let public_key = STANDARD.encode(private.verifying_key().to_encoded_point(false).as_bytes());
    ShareIdentity {
        public_key,
        private,
    }
}

pub fn create_exchange() -> Exchange {
    let private = EphemeralSecret::random(&mut OsRng);
    let public_key = STANDARD.encode(private.public_key().to_encoded_point(false).as_bytes());
    Exchange {
        public_key,
        private,
    }
}

fn bytes(value: &str) -> Result<Vec<u8>, ProtocolError> {
    STANDARD
        .decode(value)
        .or_else(|_| STANDARD_NO_PAD.decode(value))
        .map_err(|_| INVALID_KEY)
}

pub(crate) fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("serializable protocol transcript")
}

pub fn encode_share_link(invitation: &ShareInvitation) -> String {
    format!("veil://join/{}", URL_SAFE_NO_PAD.encode(json(invitation)))
}

pub fn decode_share_link(value: &str, development: bool) -> Result<ShareInvitation, ProtocolError> {
    let raw = value
        .trim()
        .strip_prefix("veil://join/")
        .filter(|_| value.encode_utf16().count() <= 4096)
        .ok_or(INVALID_LINK)?;
    let encoded = URL_SAFE_NO_PAD.decode(raw).map_err(|_| INVALID_LINK)?;
    let mut group: ShareInvitation = serde_json::from_slice(&encoded).map_err(|_| INVALID_LINK)?;
    let key = bytes(&group.host_public)?;
    if group.version != 4
        || !lowercase_hex(&group.session_id, 32)
        || !lowercase_hex(&group.group_id, 32)
        || !lowercase_hex(&group.secret, 64)
        || key.len() != 65
        || key.first() != Some(&4)
    {
        return Err(INVALID_LINK);
    }
    group.server = normalize_server(&group.server, development)?;
    Ok(group)
}

pub fn link_invitation(group: &ShareInvitation, invite_id: &str) -> ServerInvitation {
    link_at(
        group,
        invite_id,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    )
}

fn link_at(group: &ShareInvitation, invite_id: &str, now_ms: u64) -> ServerInvitation {
    ServerInvitation {
        version: 2,
        server: group.server.clone(),
        session_id: group.session_id.clone(),
        invite_id: invite_id.to_owned(),
        secret: group.secret.clone(),
        host_client_id: group.host_client_id,
        expires_at: now_ms.saturating_add(600_000),
    }
}

pub fn share_admission(group: &ShareInvitation) -> String {
    invitation_keys(&link_invitation(group, &group.group_id)).admission
}

fn sign(identity: &ShareIdentity, transcript: &[u8]) -> String {
    let signature: Signature = identity.private.sign(transcript);
    STANDARD.encode(signature.to_bytes())
}

fn verify(
    group: &ShareInvitation,
    transcript: &[u8],
    signature: &str,
    error: &'static str,
) -> Result<(), ProtocolError> {
    let key =
        VerifyingKey::from_sec1_bytes(&bytes(&group.host_public)?).map_err(|_| INVALID_KEY)?;
    let signature =
        Signature::from_slice(&bytes(signature)?).map_err(|_| ProtocolError::Crypto(error))?;
    key.verify(transcript, &signature)
        .map_err(|_| ProtocolError::Crypto(error))
}

pub fn sign_handshake(identity: &ShareIdentity, handshake: &ShareHandshake) -> String {
    sign(identity, &json(handshake))
}

pub fn verify_handshake(
    group: &ShareInvitation,
    handshake: &ShareHandshake,
    signature: &str,
) -> Result<(), ProtocolError> {
    verify(
        group,
        &json(handshake),
        signature,
        "Host authentication failed. Ask the host for a new link.",
    )
}

pub fn establish_link(
    group: &ShareInvitation,
    handshake: &ShareHandshake,
    local: Exchange,
    remote_public: &str,
    now_ms: u64,
) -> Result<(ServerInvitation, InvitationKeys), ProtocolError> {
    let remote = PublicKey::from_sec1_bytes(&bytes(remote_public)?).map_err(|_| INVALID_KEY)?;
    Ok(derive_link(
        group,
        handshake,
        local
            .private
            .diffie_hellman(&remote)
            .raw_secret_bytes()
            .as_ref(),
        now_ms,
    ))
}

pub(crate) fn derive_link(
    group: &ShareInvitation,
    handshake: &ShareHandshake,
    shared: &[u8],
    now_ms: u64,
) -> (ServerInvitation, InvitationKeys) {
    let salt = json(handshake);
    let hkdf = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut secret = [0; 32];
    hkdf.expand(
        &json(&["veil.sharing.v1", group.secret.as_str()]),
        &mut secret,
    )
    .expect("valid sharing secret length");
    let mut invitation = link_at(group, &handshake.invite_id, now_ms);
    invitation.secret = hex::encode(secret);
    let keys = invitation_keys(&invitation);
    (invitation, keys)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AdmissionState {
    Waiting,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdmissionStatus {
    pub version: u8,
    pub session_id: String,
    pub group_id: String,
    pub invite_id: String,
    pub host_client_id: u32,
    pub guest_client_id: u32,
    pub guest_public: String,
    pub state: AdmissionState,
    pub deadline: u64,
}

pub fn sign_admission_status(identity: &ShareIdentity, status: &AdmissionStatus) -> String {
    sign(identity, &json(&("veil.admission-status.v1", status)))
}

pub fn verify_admission_status(
    group: &ShareInvitation,
    status: &AdmissionStatus,
    signature: &str,
) -> Result<(), ProtocolError> {
    verify(
        group,
        &json(&("veil.admission-status.v1", status)),
        signature,
        "Host approval authentication failed.",
    )
}

pub fn sign_compatibility(
    identity: &ShareIdentity,
    handshake: &ShareHandshake,
    metadata: &ClientCompatibility,
) -> String {
    sign(
        identity,
        &json(&("veil.compatibility.v1", handshake, metadata)),
    )
}

pub fn verify_compatibility(
    group: &ShareInvitation,
    handshake: &ShareHandshake,
    metadata: &ClientCompatibility,
    signature: &str,
) -> Result<(), ProtocolError> {
    let metadata =
        client_compatibility(&serde_json::to_value(metadata).expect("serializable compatibility"))?;
    verify(
        group,
        &json(&("veil.compatibility.v1", handshake, metadata)),
        signature,
        "Host compatibility authentication failed. Ask the host for a new link.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::{ecdh::diffie_hellman, SecretKey};
    use serde_json::Value;

    #[test]
    fn establish_link_matches_ts() {
        let row: Value = serde_json::from_str(include_str!("../tests/vectors.json")).unwrap();
        let group = serde_json::from_value(row["group"].clone()).unwrap();
        let handshake = serde_json::from_value(row["handshake"].clone()).unwrap();
        let secret = |role: &str| {
            let raw = URL_SAFE_NO_PAD
                .decode(row["exchange"][role]["d"].as_str().unwrap())
                .unwrap();
            SecretKey::from_slice(&raw).unwrap()
        };
        let host = secret("host");
        let guest = secret("guest");
        let guest_public = guest.public_key();
        let shared = diffie_hellman(host.to_nonzero_scalar(), guest_public.as_affine());
        let (invite, keys) = derive_link(&group, &handshake, shared.raw_secret_bytes().as_ref(), 0);
        assert_eq!(invite.secret, row["exchange"]["secret"]);
        assert_eq!(keys.admission, row["exchange"]["admission"]);
        let reverse = diffie_hellman(guest.to_nonzero_scalar(), host.public_key().as_affine());
        assert_eq!(shared.raw_secret_bytes(), reverse.raw_secret_bytes());
    }
}
