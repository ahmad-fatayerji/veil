//! Scoped HTTP client for the Veil sharing server and the saved host credential.
//! Ported from the desktop app's `networking.rs`: the same endpoints, limits and
//! error texts. Credentials are sent only to `POST /v2/sessions` and never logged.
use crate::settings::{save_settings, NetworkSettings};
use crate::NetError;
pub use reqwest::Method;
use serde_json::Value;
use std::time::Duration;

/// Veil's own server. Used until the user saves another one; it offers bounded public
/// hosting, so sharing works without an operator-issued credential.
pub const OFFICIAL_SERVER: &str = "https://veil.ahmadfatayerji.com";
// Exact texts the UI matches to offer configuring another server.
pub const SERVER_FULL: &str = "This Veil server is at capacity right now.";
pub const PUBLIC_LIMIT: &str = "You've reached this server's free hosting limit.";
pub const NO_PUBLIC_HOSTING: &str =
    "This server doesn't offer public hosting. Enter an operator-issued host credential.";

const KEYRING_SERVICE: &str = "dev.veil.desktop.networking";
const BODY_LIMIT: usize = 128 * 1024;

pub(crate) fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub(crate) fn server_url(value: &str) -> Result<reqwest::Url, NetError> {
    let url =
        reqwest::Url::parse(value.trim()).map_err(|_| "Enter a valid HTTPS server address.")?;
    let local_debug =
        cfg!(debug_assertions) && url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    if (url.scheme() != "https" && !local_debug)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(
            "Use an HTTPS server origin without a path, credentials, query or fragment.".into(),
        );
    }
    Ok(url)
}

/// The normalized origin (no trailing slash): the credential-store user name
/// and the `server` value saved in settings.
pub(crate) fn origin(value: &str) -> Result<String, NetError> {
    Ok(server_url(value)?.origin().ascii_serialization())
}

pub(crate) fn identity(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn valid_ticket(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_credential(secret: &str) -> bool {
    secret.len() == 64
        && secret
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn path_allowed(path: &str, method: &str) -> bool {
    if matches!(
        (method, path),
        ("GET", "/v2/capabilities")
            | ("POST", "/v2/sessions")
            | ("POST", "/v2/join")
            | ("POST", "/v3/join")
            | ("POST", "/v3/invitations/resolve")
            | ("POST", "/v3/admission/decision")
            | ("POST", "/v3/compatibility")
            | ("POST", "/v2/relay")
            | ("POST", "/v2/path")
            | ("POST", "/v2/leave")
    ) {
        return true;
    }
    let pieces: Vec<_> = path.split('/').collect();
    (pieces.len() == 5
        && pieces[1] == "v3"
        && pieces[2] == "sessions"
        && identity(pieces[3])
        && pieces[4] == "sharing"
        && matches!(method, "POST" | "DELETE"))
        || (pieces.len() == 4
            && pieces[1] == "v2"
            && pieces[2] == "sessions"
            && identity(pieces[3])
            && method == "DELETE")
        || (pieces.len() == 5
            && pieces[1] == "v2"
            && pieces[2] == "sessions"
            && identity(pieces[3])
            && pieces[4] == "invitations"
            && method == "POST")
}

/// The Credential Manager service for host credentials. An isolated debug
/// profile gets its own service, derived from the profile folder; Veil's
/// setup derives the same name to remove a preview's sign-ins.
pub fn keyring_service(settings_dir: Option<&std::ffi::OsStr>) -> String {
    match settings_dir {
        Some(dir) => {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            dir.hash(&mut hash);
            format!("{KEYRING_SERVICE}.preview.{:x}", hash.finish())
        }
        None => KEYRING_SERVICE.to_owned(),
    }
}

/// The operator-issued host credential, kept in the OS credential store under
/// the same entry the 1.x desktop app uses, except in isolated debug profiles.
pub struct Credentials;

impl Credentials {
    fn entry(server: &str) -> Result<keyring::Entry, NetError> {
        #[cfg(debug_assertions)]
        let service = keyring_service(std::env::var_os("VEIL_TEST_SETTINGS_DIR").as_deref());
        #[cfg(not(debug_assertions))]
        let service = keyring_service(None);
        keyring::Entry::new(&service, &origin(server)?)
            .map_err(|_| "Credential store is unavailable.".into())
    }

    pub fn store(server: &str, credential: &str) -> Result<(), NetError> {
        if !valid_credential(credential) {
            return Err("Invalid operator-issued host credential.".into());
        }
        Self::entry(server)?
            .set_password(credential)
            .map_err(|_| "Cannot save the host credential securely.".into())
    }

    pub fn has(server: &str) -> bool {
        Self::load(server).is_some()
    }

    pub fn forget(server: &str) -> Result<(), NetError> {
        match Self::entry(server)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("Cannot remove the saved host credential.".into()),
        }
    }

    pub(crate) fn load(server: &str) -> Option<String> {
        if server.is_empty() {
            return None;
        }
        Self::entry(server).ok()?.get_password().ok()
    }
}

/// HTTP client for the sharing server's scoped endpoints.
pub struct ServerClient {
    http: reqwest::Client,
}

impl Default for ServerClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerClient {
    pub fn new() -> Self {
        install_crypto_provider();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .expect("the TLS client initializes once a crypto provider is installed");
        Self { http }
    }

    /// Calls an allowed server endpoint. `ticket` authorizes session calls;
    /// `POST /v2/sessions` uses the saved host credential, or the public tier.
    pub async fn request(
        &self,
        server: &str,
        path: &str,
        method: Method,
        body: Option<Value>,
        ticket: Option<&str>,
    ) -> Result<Value, NetError> {
        self.request_with(server, path, method, body, ticket, None, true)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn request_with(
        &self,
        server: &str,
        path: &str,
        method: Method,
        body: Option<Value>,
        ticket: Option<&str>,
        host_credential: Option<&str>,
        use_saved_credential: bool,
    ) -> Result<Value, NetError> {
        if !path_allowed(path, method.as_str()) {
            return Err("Unsupported network operation.".into());
        }
        let origin = server_url(server)?;
        let url = origin
            .join(path)
            .map_err(|_| "Invalid network operation.")?;
        let mut request = self.http.request(method.clone(), url);
        // Without a saved credential the session is created on the server's public tier.
        let mut anonymous = false;
        if path == "/v2/sessions" && method == Method::POST {
            let saved = || {
                use_saved_credential
                    .then(|| Credentials::load(&origin.origin().ascii_serialization()))
                    .flatten()
            };
            match host_credential.map(str::to_owned).or_else(saved) {
                Some(credential) => request = request.bearer_auth(credential),
                None => anonymous = true,
            }
        } else if let Some(ticket) = ticket {
            if !valid_ticket(ticket) {
                return Err("Invalid session authorization.".into());
            }
            request = request.bearer_auth(ticket);
        }
        if method != Method::GET {
            let bytes =
                serde_json::to_vec(&body.unwrap_or(Value::Null)).map_err(|_| "Invalid request.")?;
            if bytes.len() > BODY_LIMIT {
                return Err("Request is too large.".into());
            }
            request = request
                .header("content-type", "application/json")
                .body(bytes);
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| "Server unavailable or HTTPS certificate invalid.")?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Server response interrupted.")?
        {
            if bytes.len() + chunk.len() > BODY_LIMIT {
                return Err("Server response exceeds the limit.".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let message = match (status.as_u16(), value.get("error").and_then(Value::as_str)) {
                (409, Some("CLIENT_PROTOCOL_UNSUPPORTED")) => Some("This app is no longer supported by the server. Open Settings > Updates, or ask the operator to update the server."),
                (409, Some("HOST_PROTOCOL_UNSUPPORTED")) => Some("The host app is no longer supported by the server. Ask the host to update Veil."),
                (409, Some("PEER_PROTOCOL_UNSUPPORTED")) => Some("Your app and the host use incompatible collaboration protocols. Open Settings > Updates or ask the host to update Veil."),
                (503, Some("PUBLIC_CAPACITY_FULL" | "CAPACITY_FULL")) => Some(SERVER_FULL),
                (429, Some("PUBLIC_LIMIT_REACHED")) => Some(PUBLIC_LIMIT),
                (429, Some("PUBLIC_GUEST_LIMIT")) => Some("This document has reached the server's guest limit. Ask the host to use a server with more room."),
                (401, _) if anonymous => Some(NO_PUBLIC_HOSTING),
                _ => None,
            };
            if let Some(message) = message {
                return Err(message.into());
            }
            return Err(match status.as_u16() {
                401 | 403 => "Server authorization rejected or session ended.",
                429 => "Server or relay capacity unavailable.",
                _ => "Server operation failed.",
            }
            .into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid server response.".into())
    }

    /// The server's advertised capabilities (`GET /v2/capabilities`).
    pub async fn capabilities(&self, server: &str) -> Result<Value, NetError> {
        self.request(server, "/v2/capabilities", Method::GET, None, None)
            .await
    }

    /// Checks that `server` supports Veil sharing and accepts `credential`
    /// (or, without one, the saved credential, else public hosting).
    pub async fn test(&self, server: &str, credential: Option<&str>) -> Result<(), NetError> {
        let origin = origin(server)?;
        let saved;
        let credential = match credential.filter(|secret| !secret.is_empty()) {
            Some(secret) => Some(secret),
            None => {
                saved = Credentials::load(&origin);
                saved.as_deref()
            }
        };
        self.test_with(&origin, credential).await
    }

    /// Validates and saves `server` (and `credential`, if given) as the
    /// sharing server. Authenticates before touching the credential store or
    /// settings, so an invalid replacement never overwrites a working key.
    pub async fn configure(
        &self,
        server: &str,
        credential: Option<&str>,
    ) -> Result<NetworkSettings, NetError> {
        let server = origin(server)?;
        let saved = if let Some(secret) = credential.filter(|secret| !secret.is_empty()) {
            self.test_with(&server, Some(secret)).await?;
            Credentials::store(&server, secret)?;
            true
        } else if Credentials::has(&server) {
            true
        } else {
            // No credential: only servers offering public hosting can be saved.
            self.test_with(&server, None).await?;
            false
        };
        let settings = NetworkSettings {
            server,
            development: cfg!(debug_assertions),
            legacy: false,
            official: OFFICIAL_SERVER.into(),
            credential: saved,
        };
        save_settings(&settings).map_err(|_| "Cannot save settings.")?;
        Ok(settings)
    }

    // Probe authentication with a short-lived registration; never opens a socket,
    // publishes an invitation, changes preferences, or replaces stored credentials.
    // Without a credential only the advertised public tier is checked, so testing
    // never spends the user's public session allowance.
    pub(crate) async fn test_with(
        &self,
        server: &str,
        credential: Option<&str>,
    ) -> Result<(), NetError> {
        if credential.is_some_and(|secret| !valid_credential(secret)) {
            return Err("Invalid operator-issued host credential.".into());
        }
        let capabilities = self.capabilities(server).await?;
        if capabilities.get("groupSharing").and_then(Value::as_u64) != Some(1)
            || capabilities.get("shortInvitations").and_then(Value::as_u64) != Some(1)
        {
            return Err("This server needs an update to support short sharing links.".into());
        }
        let Some(credential) = credential else {
            return if capabilities.get("publicHosting").and_then(Value::as_u64) == Some(1) {
                Ok(())
            } else {
                Err(NO_PUBLIC_HOSTING.into())
            };
        };
        let registration = self
            .request_with(
                server,
                "/v2/sessions",
                Method::POST,
                Some(serde_json::json!({"clientId": 0})),
                None,
                Some(credential),
                false,
            )
            .await
            .map_err(|error| match error.to_string().as_str() {
                "Server authorization rejected or session ended." => {
                    "Host credential rejected. Check it with your server operator.".into()
                }
                "Server or relay capacity unavailable." => {
                    "Server capacity or rate limit reached. Wait briefly and retry.".into()
                }
                _ => error,
            })?;
        let session = registration
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| identity(value))
            .ok_or("Invalid server test registration.")?;
        let ticket = registration
            .get("ticket")
            .and_then(Value::as_str)
            .filter(|value| valid_credential(value))
            .ok_or("Invalid server test authorization.")?;
        let cleanup_error = "Credential accepted, but the temporary test registration could not be removed. Retry later.";
        let cleanup = self
            .request(
                server,
                &format!("/v2/sessions/{session}"),
                Method::DELETE,
                None,
                Some(ticket),
            )
            .await
            .map_err(|_| NetError::from(cleanup_error))?;
        if cleanup.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(cleanup_error.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{http_once, http_once_with};
    use serde_json::json;

    #[test]
    fn endpoints_are_scoped() {
        assert!(path_allowed("/v2/sessions", "POST"));
        assert!(path_allowed("/v3/invitations/resolve", "POST"));
        assert!(path_allowed("/v3/admission/decision", "POST"));
        assert!(!path_allowed("/v3/invitations/resolve", "GET"));
        assert!(!path_allowed("/v2/metrics", "GET"));
        assert!(!path_allowed("/v2/socket/a", "GET"));
        assert!(!path_allowed("/v2/sessions/../metrics", "DELETE"));
    }

    #[test]
    fn official_server_is_a_valid_origin() {
        let url = server_url(OFFICIAL_SERVER).unwrap();
        assert_eq!(url.origin().ascii_serialization(), OFFICIAL_SERVER);
    }

    #[test]
    fn origins_reject_credential_exfiltration() {
        assert!(server_url("https://example.com").is_ok());
        for url in [
            "https://user:secret@example.com",
            "https://example.com/path",
            "https://example.com?token=secret",
            "https://example.com#secret",
            "http://example.com",
        ] {
            assert!(server_url(url).is_err());
        }
    }

    #[test]
    fn credential_key_is_the_origin_without_trailing_slash() {
        assert_eq!(
            origin(" https://Example.com/ ").unwrap(),
            "https://example.com"
        );
        assert_eq!(origin(OFFICIAL_SERVER).unwrap(), OFFICIAL_SERVER);
    }

    #[test]
    fn session_paths_require_lowercase_identities() {
        let id = "0123456789abcdef0123456789abcdef";
        assert!(path_allowed(
            &format!("/v3/sessions/{id}/sharing"),
            "DELETE"
        ));
        assert!(path_allowed(&format!("/v2/sessions/{id}"), "DELETE"));
        assert!(path_allowed(
            &format!("/v2/sessions/{id}/invitations"),
            "POST"
        ));
        assert!(!path_allowed(
            &format!("/v2/sessions/{}", id.to_uppercase()),
            "DELETE"
        ));
        assert!(!path_allowed(
            &format!("/v2/sessions/{id}/invitations"),
            "GET"
        ));
    }

    #[tokio::test]
    async fn unsupported_operations_never_reach_the_network() {
        let client = ServerClient::new();
        let error = client
            .request("http://127.0.0.1:9", "/v2/metrics", Method::GET, None, None)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Unsupported network operation.");
    }

    #[tokio::test]
    async fn sends_ticket_and_json_body() {
        let (server, request) = http_once(200, br#"{"ok":true}"#.to_vec()).await;
        let ticket = "A".repeat(64);
        let value = ServerClient::new()
            .request(
                &server,
                "/v2/leave",
                Method::POST,
                Some(json!({"a":1})),
                Some(&ticket),
            )
            .await
            .unwrap();
        assert_eq!(value, json!({"ok":true}));
        let request = request.await.unwrap();
        assert!(request.starts_with("POST /v2/leave HTTP/1.1"));
        assert!(request.to_ascii_lowercase().contains(&format!(
            "authorization: bearer {}",
            ticket.to_ascii_lowercase()
        )));
        assert!(request.ends_with(r#"{"a":1}"#));
    }

    #[tokio::test]
    async fn get_has_no_body() {
        let (server, request) = http_once(200, b"{}".to_vec()).await;
        ServerClient::new()
            .request(
                &server,
                "/v2/capabilities",
                Method::GET,
                Some(json!({"x":1})),
                None,
            )
            .await
            .unwrap();
        let request = request.await.unwrap();
        assert!(request.ends_with("\r\n\r\n"));
        assert!(!request.to_ascii_lowercase().contains("authorization"));
    }

    #[tokio::test]
    async fn rejects_malformed_tickets() {
        let error = ServerClient::new()
            .request(
                "http://127.0.0.1:9",
                "/v2/leave",
                Method::POST,
                None,
                Some("short"),
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid session authorization.");
    }

    #[tokio::test]
    async fn maps_server_errors_to_user_messages() {
        let cases = [
            (409, json!({"error":"PEER_PROTOCOL_UNSUPPORTED"}), "Your app and the host use incompatible collaboration protocols. Open Settings > Updates or ask the host to update Veil."),
            (503, json!({"error":"CAPACITY_FULL"}), SERVER_FULL),
            (429, json!({"error":"PUBLIC_LIMIT_REACHED"}), PUBLIC_LIMIT),
            (429, json!({}), "Server or relay capacity unavailable."),
            (403, json!({}), "Server authorization rejected or session ended."),
            (500, json!({}), "Server operation failed."),
        ];
        for (status, body, message) in cases {
            let (server, _) = http_once(status, body.to_string().into_bytes()).await;
            let error = ServerClient::new()
                .request(&server, "/v2/leave", Method::POST, None, None)
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), message, "status {status}");
        }
    }

    #[tokio::test]
    async fn anonymous_session_creation_maps_401_to_no_public_hosting() {
        let (server, request) = http_once(401, b"{}".to_vec()).await;
        let error = ServerClient::new()
            .request_with(
                &server,
                "/v2/sessions",
                Method::POST,
                Some(json!({"clientId":0})),
                None,
                None,
                false,
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), NO_PUBLIC_HOSTING);
        assert!(!request
            .await
            .unwrap()
            .to_ascii_lowercase()
            .contains("authorization"));
    }

    #[tokio::test]
    async fn host_credential_authorizes_session_creation() {
        let (server, request) = http_once(200, b"{}".to_vec()).await;
        let credential = "a".repeat(64);
        ServerClient::new()
            .request_with(
                &server,
                "/v2/sessions",
                Method::POST,
                Some(json!({"clientId":0})),
                None,
                Some(&credential),
                false,
            )
            .await
            .unwrap();
        assert!(request
            .await
            .unwrap()
            .contains(&format!("Bearer {credential}")));
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let (server, _) = http_once_with(
            302,
            vec![("location", "https://example.com/".into())],
            Vec::new(),
        )
        .await;
        let error = ServerClient::new()
            .request(&server, "/v2/leave", Method::POST, None, None)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Server operation failed.");
    }

    #[tokio::test]
    async fn caps_response_size() {
        let body = format!("\"{}\"", "x".repeat(128 * 1024));
        let (server, _) = http_once(200, body.into_bytes()).await;
        let error = ServerClient::new()
            .request(&server, "/v2/leave", Method::POST, None, None)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Server response exceeds the limit.");
    }

    #[tokio::test]
    async fn caps_request_size() {
        let error = ServerClient::new()
            .request(
                "http://127.0.0.1:9",
                "/v2/leave",
                Method::POST,
                Some(json!("x".repeat(128 * 1024))),
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Request is too large.");
    }

    #[tokio::test]
    async fn test_requires_short_invitation_support() {
        let (server, _) = http_once(200, json!({"groupSharing":1}).to_string().into_bytes()).await;
        let error = ServerClient::new()
            .test_with(&server, None)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "This server needs an update to support short sharing links."
        );
    }

    #[tokio::test]
    async fn test_without_credential_requires_public_hosting() {
        let (server, _) = http_once(
            200,
            json!({"groupSharing":1,"shortInvitations":1})
                .to_string()
                .into_bytes(),
        )
        .await;
        let error = ServerClient::new()
            .test_with(&server, None)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), NO_PUBLIC_HOSTING);
        let (server, _) = http_once(
            200,
            json!({"groupSharing":1,"shortInvitations":1,"publicHosting":1})
                .to_string()
                .into_bytes(),
        )
        .await;
        ServerClient::new().test_with(&server, None).await.unwrap();
    }

    #[tokio::test]
    async fn test_rejects_malformed_credentials_before_contacting_the_server() {
        let error = ServerClient::new()
            .test_with("http://127.0.0.1:9", Some("not-a-credential"))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Invalid operator-issued host credential."
        );
    }

    #[test]
    fn credentials_reject_malformed_values() {
        assert_eq!(
            Credentials::store("https://example.invalid", "x")
                .unwrap_err()
                .to_string(),
            "Invalid operator-issued host credential."
        );
        assert!(!Credentials::has(""));
    }

    /// Touches the real OS credential store; run manually with `--ignored`.
    #[test]
    #[ignore]
    fn credential_store_round_trip() {
        let server = "https://veil-net-test.invalid";
        let secret = "b".repeat(64);
        Credentials::store(server, &secret).unwrap();
        assert!(Credentials::has(server));
        assert_eq!(
            Credentials::load(&format!("{server}/")).as_deref(),
            Some(secret.as_str())
        );
        Credentials::forget(server).unwrap();
        assert!(!Credentials::has(server));
        Credentials::forget(server).unwrap();
    }
}
