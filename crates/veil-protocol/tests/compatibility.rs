use serde_json::{json, Value};
use veil_protocol::*;

const NOW: u64 = 1_799_999_400_000;

fn client() -> ClientCompatibility {
    ClientCompatibility {
        app_version: "0.5.0".into(),
        server_protocols: vec![2],
        peer_protocols: vec![2],
    }
}

#[test]
fn distinguishes_versions_from_wire_incompatibility() {
    let client = client();
    assert_eq!(compatibility_warning(&client, Some(&client)).unwrap(), "");
    let older = ClientCompatibility {
        app_version: "0.4.0".into(),
        ..client.clone()
    };
    assert!(compatibility_warning(&client, Some(&older))
        .unwrap()
        .contains("Some features"));
    assert!(compatibility_warning(&client, None)
        .unwrap()
        .contains("could not be verified"));
    assert!(require_server_compatibility(&client, &[3])
        .unwrap_err()
        .to_string()
        .contains("incompatible"));
    assert_eq!(require_server_compatibility(&client, &[2]), Ok(()));
}

#[test]
fn peer_generation_1_is_refused() {
    let client = client();
    let host = ClientCompatibility {
        peer_protocols: vec![1],
        ..client.clone()
    };
    assert_eq!(compatibility_warning(&client, Some(&host)).unwrap_err().to_string(),
        "This session uses an unsupported collaboration protocol. Update Veil or ask the host to update their app.");
}

#[test]
fn rejects_malformed_compatibility() {
    let client = serde_json::to_value(client()).unwrap();
    assert!(client_compatibility(&client).is_ok());
    for (field, invalid) in [
        ("appVersion", json!("<script>")),
        ("peerProtocols", json!([])),
        ("serverProtocols", json!([2, 2])),
        ("peerProtocols", json!([0])),
        ("peerProtocols", json!([1.5])),
        ("peerProtocols", json!([1, 2, 3, 4, 5, 6, 7, 8, 9])),
    ] {
        let mut malformed = client.clone();
        malformed[field] = invalid;
        assert!(client_compatibility(&malformed).is_err());
    }
    assert!(client_compatibility(&Value::Null).is_err());
    assert!(client_compatibility(&json!({})).is_err());
}

#[test]
fn server_invitation_matches_ts() {
    let fixture: Value = serde_json::from_str(include_str!("vectors.json")).unwrap();
    for row in fixture["invitationVectors"].as_array().unwrap() {
        let input: ServerInvitation = serde_json::from_value(row["invitation"].clone()).unwrap();
        let encoded = row["encoded"].as_str().unwrap();
        assert_eq!(encode_server_invitation(&input), encoded);
        assert_eq!(
            decode_server_invitation(encoded, false, NOW).unwrap(),
            input
        );
        for bad in [
            ServerInvitation {
                expires_at: NOW - 1,
                ..input.clone()
            },
            ServerInvitation {
                server: "http://example.com".into(),
                ..input.clone()
            },
            ServerInvitation {
                server: "https://user:pass@example.com".into(),
                ..input
            },
        ] {
            assert!(decode_server_invitation(&encode_server_invitation(&bad), false, NOW).is_err());
        }
    }
    assert!(decode_server_invitation("veil-p2p:v1:old", false, NOW)
        .unwrap_err()
        .to_string()
        .contains("older"));
}

#[test]
fn server_origin_guard_matches_the_client() {
    assert_eq!(
        normalize_server(" https://EXAMPLE.com:443/ ", false).unwrap(),
        "https://example.com"
    );
    assert_eq!(
        normalize_server("http://127.0.0.1:8080/", true).unwrap(),
        "http://127.0.0.1:8080"
    );
    for invalid in [
        "http://127.0.0.1",
        "https://x.example/path",
        "https://x.example/?",
        "https://x.example/#",
        "https://user@x.example/",
        "wss://x.example/",
    ] {
        assert!(normalize_server(invalid, false).is_err());
    }
    assert!(normalize_server("http://localhost:8080", true).is_err());
}
