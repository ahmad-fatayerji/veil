//! The signaling WebSocket (`/v2/socket/{sessionId}`). The server forwards
//! encrypted envelopes; this socket only frames JSON and never decrypts.
use crate::server::{identity, install_crypto_provider, server_url, valid_ticket, SERVER_FULL};
use crate::NetError;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use veil_protocol::SignalEnvelope;

const MESSAGE_LIMIT: usize = 128 * 1024;
const QUEUE: usize = 128;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// One authenticated signaling connection. Incoming server messages arrive on
/// the receiver returned by [`SignalingSocket::connect`]; when the connection
/// ends for any reason it yields `{"kind":"disconnected"}` and then closes.
#[derive(Debug)]
pub struct SignalingSocket {
    outgoing: mpsc::Sender<String>,
    task: JoinHandle<()>,
}

impl SignalingSocket {
    pub async fn connect(
        server: &str,
        session_id: &str,
        ticket: &str,
    ) -> Result<(Self, mpsc::Receiver<Value>), NetError> {
        if !identity(session_id) || !valid_ticket(ticket) {
            return Err("Invalid session connection.".into());
        }
        install_crypto_provider();
        let mut url = server_url(server)?;
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|_| "Invalid socket scheme.")?;
        url.set_path(&format!("/v2/socket/{session_id}"));
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| "Cannot create secure signaling connection.")?;
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {ticket}")
                .parse()
                .map_err(|_| "Invalid authorization.")?,
        );
        let configuration = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MESSAGE_LIMIT))
            .max_frame_size(Some(MESSAGE_LIMIT));
        let (socket, _) = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async_with_config(request, Some(configuration), false),
        )
        .await
        .map_err(|_| "Signaling connection timed out.")?
        .map_err(|error| match error {
            tokio_tungstenite::tungstenite::Error::Http(ref response)
                if matches!(response.status().as_u16(), 401 | 403) =>
            {
                "Session authorization rejected."
            }
            tokio_tungstenite::tungstenite::Error::Http(ref response)
                if response.status().as_u16() == 503 =>
            {
                SERVER_FULL
            }
            _ => "Signaling unavailable or HTTPS certificate invalid.",
        })?;
        let (outgoing, mut queue) = mpsc::channel::<String>(QUEUE);
        let (deliver, incoming) = mpsc::channel::<Value>(QUEUE);
        let task = tokio::spawn(async move {
            let (mut sink, mut source) = socket.split();
            loop {
                tokio::select! {
                    message = queue.recv() => {
                        let Some(message) = message else {
                            let _ = tokio::time::timeout(IO_TIMEOUT, sink.close()).await;
                            break;
                        };
                        if !matches!(tokio::time::timeout(IO_TIMEOUT, sink.send(Message::Text(message.into()))).await, Ok(Ok(()))) {
                            break;
                        }
                    }
                    message = source.next() => match message {
                        Some(Ok(Message::Text(text))) => {
                            let Ok(value) = serde_json::from_str::<Value>(&text) else { break };
                            if deliver.send(value).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Ping(data))) => {
                            if !matches!(tokio::time::timeout(IO_TIMEOUT, sink.send(Message::Pong(data))).await, Ok(Ok(()))) {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        _ => break,
                    }
                }
            }
            let _ = deliver
                .send(serde_json::json!({"kind": "disconnected"}))
                .await;
        });
        Ok((Self { outgoing, task }, incoming))
    }

    /// Sends an envelope as-is.
    pub async fn send(&self, envelope: &SignalEnvelope) -> Result<(), NetError> {
        self.send_value(serde_json::to_value(envelope).map_err(|_| "Invalid request.")?)
    }

    /// Sends a guest's pre-admission envelope (`bootstrap: true`, generation 0).
    pub async fn send_bootstrap(&self, envelope: &SignalEnvelope) -> Result<(), NetError> {
        let mut value = serde_json::to_value(envelope).map_err(|_| "Invalid request.")?;
        value["bootstrap"] = Value::Bool(true);
        self.send_value(value)
    }

    pub(crate) fn send_value(&self, value: Value) -> Result<(), NetError> {
        let text = value.to_string();
        if text.len() > MESSAGE_LIMIT {
            return Err("Signaling message exceeds the limit.".into());
        }
        if self.outgoing.is_closed() {
            return Err("Signaling queue is full or disconnected.".into());
        }
        self.outgoing
            .try_send(text)
            .map_err(|_| "Signaling queue is full or disconnected.".into())
    }

    /// Closes the connection, waiting briefly for the close handshake.
    pub async fn close(self) {
        let Self { outgoing, task } = self;
        drop(outgoing);
        let _ = tokio::time::timeout(Duration::from_secs(6), task).await;
    }
}

#[cfg(test)]
#[allow(clippy::result_large_err)] // tungstenite fixes the handshake callback type.
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
    use veil_protocol::{Role, SignalEnvelope};

    const SESSION: &str = "0123456789abcdef0123456789abcdef";

    fn ticket() -> String {
        "c".repeat(64)
    }

    fn envelope() -> SignalEnvelope {
        SignalEnvelope {
            invite_id: "fedcba9876543210fedcba9876543210".into(),
            role: Role::Guest,
            generation: 0,
            sequence: 1,
            nonce: "AAAAAAAAAAAAAAAA".into(),
            ciphertext: "abc".into(),
        }
    }

    /// Accepts one socket, checks the path and ticket, echoes text as a
    /// `signal` event, pings once, and closes after `close_after` messages.
    async fn echo_server(close_after: usize) -> (String, tokio::sync::oneshot::Receiver<bool>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (pong_tx, pong_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_hdr_async(
                stream,
                |request: &Request, response: Response| {
                    assert_eq!(request.uri().path(), format!("/v2/socket/{SESSION}"));
                    assert_eq!(
                        request.headers()["authorization"],
                        format!("Bearer {}", "c".repeat(64)).as_str()
                    );
                    Ok(response)
                },
            )
            .await
            .unwrap();
            let (mut sink, mut source) = socket.split();
            sink.send(Message::Ping(b"hi".to_vec().into()))
                .await
                .unwrap();
            let mut pong = false;
            let mut seen = 0;
            while let Some(Ok(message)) = source.next().await {
                match message {
                    Message::Pong(data) => pong = data.as_ref() == b"hi",
                    Message::Text(text) => {
                        let value: Value = serde_json::from_str(&text).unwrap();
                        sink.send(Message::Text(
                            json!({"kind":"signal","envelope":value}).to_string().into(),
                        ))
                        .await
                        .unwrap();
                        seen += 1;
                        if seen == close_after {
                            let _ = sink.close().await;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let _ = pong_tx.send(pong);
        });
        (origin, pong_rx)
    }

    #[tokio::test]
    async fn round_trips_envelopes_answers_pings_and_reports_disconnect() {
        let (server, pong) = echo_server(2).await;
        let (socket, mut incoming) = SignalingSocket::connect(&server, SESSION, &ticket())
            .await
            .unwrap();
        socket.send(&envelope()).await.unwrap();
        let first = incoming.recv().await.unwrap();
        assert_eq!(first["kind"], "signal");
        assert_eq!(first["envelope"], serde_json::to_value(envelope()).unwrap());
        assert!(first["envelope"].get("bootstrap").is_none());
        socket.send_bootstrap(&envelope()).await.unwrap();
        let second = incoming.recv().await.unwrap();
        assert_eq!(second["envelope"]["bootstrap"], true);
        assert_eq!(
            incoming.recv().await.unwrap(),
            json!({"kind":"disconnected"})
        );
        assert!(incoming.recv().await.is_none());
        assert!(pong.await.unwrap());
        assert_eq!(
            socket.send(&envelope()).await.unwrap_err().to_string(),
            "Signaling queue is full or disconnected."
        );
        socket.close().await;
    }

    #[tokio::test]
    async fn rejected_authorization_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = tokio_tungstenite::accept_hdr_async(stream, |_: &Request, _: Response| {
                Err(Response::builder().status(401).body(None).unwrap())
            })
            .await;
        });
        let error = SignalingSocket::connect(&server, SESSION, &ticket())
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Session authorization rejected.");
    }

    #[tokio::test]
    async fn validates_connection_parameters() {
        for (session, ticket) in [("bad", "c".repeat(64)), (SESSION, "short".to_string())] {
            let error = SignalingSocket::connect("http://127.0.0.1:9", session, &ticket)
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "Invalid session connection.");
        }
    }

    #[tokio::test]
    async fn close_ends_the_connection() {
        let (server, _) = echo_server(usize::MAX).await;
        let (socket, mut incoming) = SignalingSocket::connect(&server, SESSION, &ticket())
            .await
            .unwrap();
        socket.close().await;
        assert_eq!(
            incoming.recv().await.unwrap(),
            json!({"kind":"disconnected"})
        );
    }
}
