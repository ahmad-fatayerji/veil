use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

use crate::{ProtocolError, ServerInvitation};

const MAX_GENERATION: u32 = 1_000_000;
const MAX_SEQUENCE: u64 = 9_007_199_254_740_991;
const MAX_PLAINTEXT: usize = 64 * 1024;
const MAX_ENCODED: usize = 96 * 1024;
const INVALID_ENVELOPE: ProtocolError =
    ProtocolError::Invalid("Invalid, cross-session or replayed signaling.");

pub struct InvitationKeys {
    pub admission: String,
    host: [u8; 32],
    guest: [u8; 32],
}

/// Derives keys from a validated invitation or a locally generated secret.
pub fn invitation_keys(invite: &ServerInvitation) -> InvitationKeys {
    let decoded = hex::decode(&invite.secret).expect("validated invitation secret");
    let salt = format!("{}:{}", invite.session_id, invite.invite_id);
    let hkdf = Hkdf::<Sha256>::new(Some(salt.as_bytes()), &decoded);
    let derive = |info: &[u8]| {
        let mut bytes = [0; 32];
        hkdf.expand(info, &mut bytes)
            .expect("valid signaling key length");
        bytes
    };
    InvitationKeys {
        admission: hex::encode(derive(b"veil.signaling.v2:admission")),
        host: derive(b"veil.signaling.v2:host"),
        guest: derive(b"veil.signaling.v2:guest"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Guest,
}

impl Role {
    fn index(self) -> usize {
        match self {
            Role::Host => 0,
            Role::Guest => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalEnvelope {
    pub invite_id: String,
    pub role: Role,
    pub generation: u32,
    pub sequence: u64,
    pub nonce: String,
    pub ciphertext: String,
}

pub struct SignalCipher {
    invite: ServerInvitation,
    keys: InvitationKeys,
    sequence: u64,
    prefix: [u8; 4],
    remote: [Option<([u8; 4], u64)>; 2],
}

impl SignalCipher {
    pub fn new(invite: ServerInvitation, keys: InvitationKeys) -> Self {
        let mut prefix = [0; 4];
        getrandom::fill(&mut prefix).expect("operating system randomness is available");
        Self {
            invite,
            keys,
            sequence: 0,
            prefix,
            remote: [None; 2],
        }
    }

    fn aad(&self, role: Role, generation: u32, sequence: u64) -> Vec<u8> {
        serde_json::to_vec(&(
            2,
            &self.invite.session_id,
            &self.invite.invite_id,
            role,
            generation,
            sequence,
        ))
        .expect("serializable signaling metadata")
    }

    fn cipher(&self, role: Role) -> Aes256Gcm {
        let key = match role {
            Role::Host => &self.keys.host,
            Role::Guest => &self.keys.guest,
        };
        Aes256Gcm::new(key.into())
    }

    pub fn seal(
        &mut self,
        role: Role,
        generation: u32,
        payload: &Value,
    ) -> Result<SignalEnvelope, ProtocolError> {
        if self.sequence > MAX_SEQUENCE {
            return Err(ProtocolError::Crypto("Signaling sequence exhausted."));
        }
        let sequence = self.sequence;
        self.sequence += 1;
        let mut nonce = [0; 12];
        nonce[..4].copy_from_slice(&self.prefix);
        nonce[4..].copy_from_slice(&sequence.to_be_bytes());
        let bytes = serde_json::to_vec(payload).map_err(|_| INVALID_ENVELOPE)?;
        if bytes.len() > MAX_PLAINTEXT {
            return Err(ProtocolError::Invalid("Signaling payload is too large."));
        }
        let aad = self.aad(role, generation, sequence);
        let ciphertext = self
            .cipher(role)
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &bytes,
                    aad: &aad,
                },
            )
            .map_err(|_| ProtocolError::Crypto("Could not encrypt signaling."))?;
        Ok(SignalEnvelope {
            invite_id: self.invite.invite_id.clone(),
            role,
            generation,
            sequence,
            nonce: STANDARD.encode(nonce),
            ciphertext: STANDARD.encode(ciphertext),
        })
    }

    pub fn open(&mut self, e: &SignalEnvelope, expected: Role) -> Result<Value, ProtocolError> {
        let previous = self.remote[e.role.index()];
        if e.invite_id != self.invite.invite_id
            || e.role != expected
            || e.generation > MAX_GENERATION
            || e.sequence > MAX_SEQUENCE
            || previous.is_some_and(|(_, highest)| e.sequence <= highest)
            || e.nonce.len() != 16
            || e.ciphertext.len() > MAX_ENCODED
        {
            return Err(INVALID_ENVELOPE);
        }
        let nonce: [u8; 12] = STANDARD
            .decode(&e.nonce)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(ProtocolError::Invalid("Invalid signaling nonce sequence."))?;
        let (prefix, sequence) = nonce.split_at(4);
        if sequence != e.sequence.to_be_bytes() {
            return Err(ProtocolError::Invalid("Invalid signaling nonce sequence."));
        }
        let prefix: [u8; 4] = prefix.try_into().expect("four-byte prefix");
        if previous.is_some_and(|(known, _)| prefix != known) {
            return Err(ProtocolError::Invalid("Signaling nonce prefix changed."));
        }
        let encrypted = STANDARD
            .decode(&e.ciphertext)
            .map_err(|_| INVALID_ENVELOPE)?;
        let aad = self.aad(e.role, e.generation, e.sequence);
        let plaintext = self
            .cipher(e.role)
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &encrypted,
                    aad: &aad,
                },
            )
            .map_err(|_| ProtocolError::Crypto("Could not authenticate signaling."))?;
        let payload = serde_json::from_slice(&plaintext).map_err(|_| INVALID_ENVELOPE)?;
        self.remote[e.role.index()] = Some((prefix, e.sequence));
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn fixture_signaling_v2() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../packages/protocol/fixtures/signaling-v2.json"
        ))
        .unwrap();
        let invite = ServerInvitation {
            version: 2,
            server: "https://signal.example.com".into(),
            session_id: fixture["sessionId"].as_str().unwrap().into(),
            invite_id: fixture["inviteId"].as_str().unwrap().into(),
            secret: fixture["secret"].as_str().unwrap().into(),
            host_client_id: 1,
            expires_at: 1_800_000_000_000,
        };
        let keys = invitation_keys(&invite);
        assert_eq!(keys.admission, fixture["admission"]);
        assert_eq!(crate::sha256_hex(&keys.admission), fixture["admissionHash"]);
        assert_eq!(hex::encode(keys.host), fixture["hostKey"]);
        assert_eq!(hex::encode(keys.guest), fixture["guestKey"]);
    }
}
