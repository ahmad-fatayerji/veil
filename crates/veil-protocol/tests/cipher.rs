use serde_json::{json, Value};
use veil_protocol::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!("vectors.json")).unwrap()
}

fn invite() -> ServerInvitation {
    serde_json::from_value(fixture()["invitationVectors"][0]["invitation"].clone()).unwrap()
}

#[test]
fn opens_ts_sealed_envelopes() {
    for row in fixture()["sealed"].as_array().unwrap() {
        let invitation = serde_json::from_value(row["invitation"].clone()).unwrap();
        let role = serde_json::from_value(row["role"].clone()).unwrap();
        let keys = invitation_keys(&invitation);
        let mut cipher = SignalCipher::new(invitation, keys);
        for message in row["messages"].as_array().unwrap() {
            let envelope = serde_json::from_value(message["envelope"].clone()).unwrap();
            assert_eq!(cipher.open(&envelope, role).unwrap(), message["payload"]);
        }
    }
}

#[test]
fn seal_open_round_trip() {
    let invite = invite();
    let mut sender = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let mut receiver = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let value = json!({"kind":"offer","sdp":"fingerprint-bound"});
    let packet = sender.seal(Role::Host, 1, &value).unwrap();
    let mut wrong_generation = packet.clone();
    wrong_generation.generation = 2;
    assert!(receiver.open(&wrong_generation, Role::Host).is_err());
    assert_eq!(receiver.open(&packet, Role::Host).unwrap(), value);
}

#[test]
fn rejects_replay() {
    let invite = invite();
    let mut sender = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let mut receiver = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let packet = sender.seal(Role::Host, 1, &Value::Null).unwrap();
    assert!(receiver.open(&packet, Role::Host).is_ok());
    assert!(receiver
        .open(&packet, Role::Host)
        .unwrap_err()
        .to_string()
        .contains("replayed"));
}

#[test]
fn rejects_wrong_role() {
    let invite = invite();
    let mut sender = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let mut receiver = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let packet = sender.seal(Role::Host, 1, &Value::Null).unwrap();
    assert!(receiver.open(&packet, Role::Guest).is_err());
}

#[test]
fn rejects_changed_prefix() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let invite = invite();
    let mut sender = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let mut receiver = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    let first = sender.seal(Role::Host, 1, &Value::Null).unwrap();
    receiver.open(&first, Role::Host).unwrap();
    let mut second = sender.seal(Role::Host, 1, &Value::Null).unwrap();
    let mut nonce = STANDARD.decode(&second.nonce).unwrap();
    nonce[0] ^= 1;
    second.nonce = STANDARD.encode(nonce);
    assert_eq!(
        receiver.open(&second, Role::Host).unwrap_err().to_string(),
        "Signaling nonce prefix changed."
    );
}

#[test]
fn rejects_oversized_payload() {
    let invite = invite();
    let mut sender = SignalCipher::new(invite.clone(), invitation_keys(&invite));
    assert!(sender
        .seal(Role::Host, 0, &json!("x".repeat(65_535)))
        .is_err());
}
