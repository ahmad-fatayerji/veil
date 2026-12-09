use serde_json::{json, Value};
use veil_protocol::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!("vectors.json")).unwrap()
}

#[test]
fn verifies_ts_handshake_signature() {
    let v = fixture();
    let group = serde_json::from_value(v["group"].clone()).unwrap();
    let handshake: ShareHandshake = serde_json::from_value(v["handshake"].clone()).unwrap();
    let signature = v["signature"].as_str().unwrap();
    assert_eq!(verify_handshake(&group, &handshake, signature), Ok(()));
    let mismatched = ShareHandshake {
        guest_client_id: handshake.guest_client_id + 1,
        ..handshake
    };
    assert!(verify_handshake(&group, &mismatched, signature).is_err());
}

#[test]
fn share_link_matches_ts() {
    let v = fixture();
    let group = serde_json::from_value(v["group"].clone()).unwrap();
    assert_eq!(encode_share_link(&group), v["shareLink"]);
    assert_eq!(
        decode_share_link(v["shareLink"].as_str().unwrap(), false).unwrap(),
        group
    );
    assert_eq!(share_admission(&group), v["shareAdmission"]);
}

#[test]
fn short_invitation_matches_ts() {
    let v = fixture();
    let group = serde_json::from_value(v["group"].clone()).unwrap();
    let link = decode_short_link(v["encrypted"]["link"].as_str().unwrap(), false).unwrap();
    assert_eq!(
        decrypt_short_invitation(&link, &v["encrypted"]["record"], false).unwrap(),
        group
    );
    let (link, record) = encrypt_short_invitation(&group);
    let decoded = decode_short_link(&link, false).unwrap();
    assert_eq!(
        decrypt_short_invitation(&decoded, &json!(record), false).unwrap(),
        group
    );
    let changed = ShortLink {
        server: "https://other.example".into(),
        ..decoded
    };
    assert!(decrypt_short_invitation(&changed, &json!(record), false).is_err());
}

#[test]
fn peer_code_matches_ts() {
    let v = fixture();
    let peer: PeerCode = serde_json::from_value(v["peer"]["input"].clone()).unwrap();
    let now = peer.expires_at - 600_000;
    let encoded = encode_peer_code(&peer);
    assert_eq!(encoded, v["peer"]["encoded"]);
    assert_eq!(
        decode_peer_code(&encoded, PeerCodeKind::Offer, now).unwrap(),
        peer
    );
    assert!(decode_peer_code(&encoded, PeerCodeKind::Answer, now).is_err());
    assert!(decode_peer_code(&encoded, PeerCodeKind::Offer, peer.expires_at).is_err());
}

#[test]
fn peer_ice_validation() {
    assert_eq!(
        validate_ice_server_url(" turn:relay.example:3478?transport=tcp ", IceKind::Turn).unwrap(),
        "turn:relay.example:3478?transport=tcp"
    );
    assert_eq!(
        validate_ice_server_url("stun:[::1]:3478", IceKind::Stun).unwrap(),
        "stun:[::1]:3478"
    );
    for invalid in [
        "https://example.com",
        "stun:relay.example:65536",
        "stun:relay.example:0",
        "stun:credentials@example.com",
        "turn:relay.example",
    ] {
        assert!(validate_ice_server_url(invalid, IceKind::Stun).is_err());
    }
}

#[test]
fn short_link_lookup_matches_ts() {
    let v = fixture();
    for case in v["shortLinks"].as_array().unwrap() {
        let link: ShortLink = serde_json::from_value(case["link"].clone()).unwrap();
        let (reference, lookup) = short_link_lookup(&link).unwrap();
        assert_eq!(reference, case["reference"]);
        assert_eq!(lookup, case["lookup"]);
        assert_eq!(sha256_hex(&lookup), case["lookupHash"]);
    }
}
