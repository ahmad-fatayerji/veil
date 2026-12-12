//! Edge cases ported from `short-invitation.test.ts` and `peer.test.ts`, plus
//! the admission-status and compatibility signature bindings.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::json;
use veil_protocol::*;

fn invite(identity: &ShareIdentity) -> ShareInvitation {
    ShareInvitation {
        version: 4,
        server: "https://share.example.com".into(),
        session_id: "a".repeat(32),
        group_id: "b".repeat(32),
        secret: "c".repeat(64),
        host_client_id: 1,
        host_public: identity.public_key.clone(),
    }
}

#[test]
fn short_links_are_canonical_and_records_hide_the_code() {
    let identity = create_share_identity();
    let invite = invite(&identity);
    let (link, record) = encrypt_short_invitation(&invite);
    let code = link.rsplit('/').next().unwrap();
    assert!(link.starts_with("veil://join/share.example.com/"));
    assert_eq!(link.len(), 52);
    assert_eq!(code.len(), 22);
    assert_eq!(URL_SAFE_NO_PAD.decode(code).unwrap().len(), 16);
    let parsed = decode_short_link(&link, false).unwrap();
    assert_eq!(
        decrypt_short_invitation(&parsed, &json!(record), false).unwrap(),
        invite
    );
    let (reference, lookup) = short_link_lookup(&parsed).unwrap();
    assert_ne!(reference, lookup);
    let stored = serde_json::to_string(&record).unwrap();
    assert!(!stored.contains(code) && !stored.contains(&invite.secret));
    assert!(matches!(
        parse_share_link(&encode_share_link(&invite), false).unwrap(),
        ParsedLink::Full(full) if full == invite
    ));
}

#[test]
fn malformed_short_links_are_rejected_and_loopback_is_gated() {
    let code = "AAAAAAAAAAAAAAAAAAAAAA";
    for link in [
        format!("veil://join/example.com/{code}?x=1"),
        format!("veil://join/example.com/{code}#key"),
        format!("veil://join/example.com/{code}/extra"),
        format!("veil://join/user%40example.com/{code}"),
        format!("veil://join/example.com/{}", &code[1..]),
        "veil://join/example.com/AAAAAAAAAAAAAAAAAAAAAB".into(),
        format!("veil://join/example.com%2Fpath/{code}"),
        format!("veil://join/https%3A%2F%2Fexample.com/{code}"),
        format!("veil://join:80/example.com/{code}"),
        "veil://join/example.com/%".into(),
    ] {
        assert!(parse_share_link(&link, false).is_err(), "{link}");
    }
    let local = encode_short_link(&ShortLink {
        server: "http://127.0.0.1:8080".into(),
        code: code.into(),
    });
    assert!(decode_short_link(&local, false).is_err());
    assert_eq!(
        decode_short_link(&local, true).unwrap().server,
        "http://127.0.0.1:8080"
    );
    let remote = encode_short_link(&ShortLink {
        server: "http://example.com".into(),
        code: code.into(),
    });
    assert!(decode_short_link(&remote, true).is_err());
    for server in ["https://example.com:8443", "https://[::1]:8443"] {
        let link = encode_short_link(&ShortLink {
            server: server.into(),
            code: code.into(),
        });
        assert_eq!(decode_short_link(&link, false).unwrap().server, server);
    }
}

#[test]
fn short_records_are_authenticated_and_bounded() {
    let identity = create_share_identity();
    let (link, record) = encrypt_short_invitation(&invite(&identity));
    let link = decode_short_link(&link, false).unwrap();
    let record = json!(record);
    let other_code = ShortLink {
        code: "AAAAAAAAAAAAAAAAAAAAAA".into(),
        ..link.clone()
    };
    let other_server = ShortLink {
        server: "https://other.example.com".into(),
        ..link.clone()
    };
    assert!(decrypt_short_invitation(&other_code, &record, false).is_err());
    assert!(decrypt_short_invitation(&other_server, &record, false).is_err());
    let ciphertext = record["ciphertext"].as_str().unwrap();
    let flipped = format!(
        "{}{}",
        if ciphertext.starts_with('A') {
            'B'
        } else {
            'A'
        },
        &ciphertext[1..]
    );
    for changed in [
        json!({"nonce": record["nonce"], "ciphertext": flipped}),
        json!({"nonce": "A".repeat(15), "ciphertext": ciphertext}),
        json!({"nonce": record["nonce"], "ciphertext": "A".repeat(8193)}),
    ] {
        assert!(decrypt_short_invitation(&link, &changed, false).is_err());
    }
}

#[test]
fn admission_status_signatures_bind_every_field() {
    let identity = create_share_identity();
    let invite = invite(&identity);
    let status = AdmissionStatus {
        version: 1,
        session_id: invite.session_id.clone(),
        group_id: invite.group_id.clone(),
        invite_id: "d".repeat(32),
        host_client_id: 1,
        guest_client_id: 2,
        guest_public: identity.public_key.clone(),
        state: AdmissionState::Waiting,
        deadline: 1_000_120_000,
    };
    let signature = sign_admission_status(&identity, &status);
    assert_eq!(
        verify_admission_status(&invite, &status, &signature),
        Ok(())
    );
    let changes = [
        AdmissionStatus {
            guest_client_id: 3,
            ..status.clone()
        },
        AdmissionStatus {
            guest_public: "other".into(),
            ..status.clone()
        },
        AdmissionStatus {
            invite_id: "e".repeat(32),
            ..status.clone()
        },
        AdmissionStatus {
            state: AdmissionState::Rejected,
            ..status.clone()
        },
        AdmissionStatus {
            deadline: status.deadline + 1,
            ..status.clone()
        },
    ];
    for changed in changes {
        assert!(verify_admission_status(&invite, &changed, &signature).is_err());
    }
    let other = create_share_identity();
    assert!(
        verify_admission_status(&invite, &status, &sign_admission_status(&other, &status)).is_err()
    );
}

#[test]
fn compatibility_signatures_bind_metadata_and_handshake() {
    let identity = create_share_identity();
    let invite = invite(&identity);
    let handshake = ShareHandshake {
        version: 1,
        session_id: invite.session_id.clone(),
        group_id: invite.group_id.clone(),
        invite_id: "d".repeat(32),
        host_client_id: 1,
        guest_client_id: 2,
        guest_public: "guest".into(),
        host_exchange: "exchange".into(),
    };
    let metadata = ClientCompatibility {
        app_version: "2.0.0".into(),
        server_protocols: vec![2],
        peer_protocols: vec![2],
    };
    let signature = sign_compatibility(&identity, &handshake, &metadata);
    assert_eq!(
        verify_compatibility(&invite, &handshake, &metadata, &signature),
        Ok(())
    );
    let older = ClientCompatibility {
        app_version: "1.9.0".into(),
        ..metadata.clone()
    };
    let downgraded = ClientCompatibility {
        peer_protocols: vec![1, 2],
        ..metadata.clone()
    };
    let replayed = ShareHandshake {
        guest_client_id: 3,
        ..handshake.clone()
    };
    assert!(verify_compatibility(&invite, &handshake, &older, &signature).is_err());
    assert!(verify_compatibility(&invite, &handshake, &downgraded, &signature).is_err());
    assert!(verify_compatibility(&invite, &replayed, &metadata, &signature).is_err());
}

const NOW: u64 = 1_000_000;

fn offer() -> PeerCode {
    PeerCode {
        version: 1,
        kind: PeerCodeKind::Offer,
        session_id: "a".repeat(32),
        connection_id: "b".repeat(32),
        invite: "c".repeat(64),
        client_id: 42,
        expires_at: NOW + 600_000,
        sdp: format!(
            "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=fingerprint:sha-256 {}\r\na=sctp-port:5000\r\n",
            vec!["AB"; 32].join(":")
        ),
    }
}

#[test]
fn peer_codes_roundtrip_and_require_the_expected_kind() {
    let code = encode_peer_code(&offer());
    assert_eq!(
        decode_peer_code(&format!(" {code}\n"), PeerCodeKind::Offer, NOW).unwrap(),
        offer()
    );
    let error = decode_peer_code(&code, PeerCodeKind::Answer, NOW).unwrap_err();
    assert!(error.to_string().contains("guest response"));
    let answer = PeerCode {
        kind: PeerCodeKind::Answer,
        ..offer()
    };
    assert_eq!(
        decode_peer_code(&encode_peer_code(&answer), PeerCodeKind::Answer, NOW).unwrap(),
        answer
    );
}

#[test]
fn peer_codes_reject_expired_malformed_incompatible_and_unpinned() {
    let changes = [
        PeerCode {
            expires_at: NOW,
            ..offer()
        },
        PeerCode {
            expires_at: NOW + 700_000,
            ..offer()
        },
        PeerCode {
            version: 2,
            ..offer()
        },
        PeerCode {
            invite: "secret".into(),
            ..offer()
        },
        PeerCode {
            sdp: offer().sdp.replace("fingerprint", "missing"),
            ..offer()
        },
        PeerCode {
            sdp: "x".repeat(100_000),
            ..offer()
        },
    ];
    for changed in changes {
        assert!(decode_peer_code(&encode_peer_code(&changed), PeerCodeKind::Offer, NOW).is_err());
    }
    // Client ids outside u32 are unrepresentable in `PeerCode`; check the decoder.
    for client in [json!(-1), json!(4_294_967_296u64)] {
        let mut value = serde_json::to_value(offer()).unwrap();
        value["clientId"] = client;
        let code = format!(
            "veil-p2p:v1:{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&value).unwrap())
        );
        assert!(decode_peer_code(&code, PeerCodeKind::Offer, NOW).is_err());
    }
    assert!(decode_peer_code("veil-p2p:v1:garbage", PeerCodeKind::Offer, NOW).is_err());
}

#[test]
fn ice_urls_accept_stun_and_turn_without_url_credentials() {
    assert_eq!(
        validate_ice_server_url("stun:192.0.2.1:3478", IceKind::Stun).unwrap(),
        "stun:192.0.2.1:3478"
    );
    assert!(
        validate_ice_server_url("turns:[2001:db8::1]:5349?transport=tcp", IceKind::Turn)
            .unwrap()
            .contains("5349")
    );
    for value in [
        "https://example.com",
        "turn:user:password@example.com",
        "turn:example.com:0",
        "turn:example.com:99999",
    ] {
        assert!(
            validate_ice_server_url(value, IceKind::Turn).is_err(),
            "{value}"
        );
    }
    assert!(validate_ice_server_url("stun:example.com", IceKind::Turn).is_err());
}
