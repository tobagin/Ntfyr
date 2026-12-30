use std::sync::Arc;
use std::time::Duration;

use futures::{StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use tokio::task::{spawn_local, LocalSet};
use tokio::{
    select,
    sync::{mpsc, oneshot, watch},
};
use tracing::{debug, error, info, warn, Instrument};

use crate::credentials::{Credential, Credentials};
use crate::http_client::HttpClient;
use crate::{models, Error};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose, Engine as _};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event")]
pub enum ServerEvent {
    #[serde(rename = "open")]
    Open {
        id: String,
        time: usize,
        expires: Option<usize>,
        topic: String,
    },
    #[serde(rename = "message")]
    Message(models::ReceivedMessage),
    #[serde(rename = "keepalive")]
    KeepAlive {
        id: String,
        time: usize,
        expires: Option<usize>,
        topic: String,
    },
    /// Sender cleared (mark-read + dismiss) the notification with this sequence_id.
    #[serde(rename = "message_clear")]
    MessageClear { sequence_id: String },
    /// Sender deleted the notification with this sequence_id.
    #[serde(rename = "message_delete")]
    MessageDelete { sequence_id: String },
}

#[derive(Debug, Clone)]
pub enum ListenerEvent {
    Message(models::ReceivedMessage),
    /// A notification was cleared or deleted by the sender; remove the message
    /// whose seq_key matches this sequence_id.
    MessageRemoved {
        seq_id: String,
    },
    ConnectionStateChanged(ConnectionState),
    /// Replace in-memory message list after a durable clear/read bump (serialized with other events).
    MessagesReset {
        read_until: u64,
        messages: Vec<models::ReceivedMessage>,
    },
}

pub const DEFAULT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// ntfy emits a keepalive event every ~45s on an open stream. A stream that
/// delivers nothing for this long is half-open (NAT dropped the mapping, dead
/// upstream behind a silent LB) and `stream.next()` would block forever, so we
/// force the reconnect path. Sized to tolerate ~2 missed keepalives plus jitter.
pub const DEFAULT_INACTIVITY_TIMEOUT: Duration = Duration::from_secs(100);

#[derive(Clone)]
pub struct ListenerConfig {
    pub(crate) http_client: HttpClient,
    pub(crate) credentials: Credentials,
    pub(crate) keys: crate::keys::Keys,
    pub(crate) endpoint: String,
    pub(crate) topic: String,
    pub(crate) since: u64,
    pub(crate) response_timeout: Duration,
    pub(crate) inactivity_timeout: Duration,
}

#[derive(Debug)]
pub enum ListenerCommand {
    Restart,
    Shutdown,
    GetState(oneshot::Sender<ConnectionState>),
}

fn topic_request(
    client: &HttpClient,
    endpoint: &str,
    topic: &str,
    since: u64,
    credential: Option<&Credential>,
) -> anyhow::Result<reqwest::Request> {
    let url = models::Subscription::build_url(endpoint, topic, since)?;
    let mut req = client
        .get(url.as_str())
        .header("Accept", "application/x-ndjson");
    if let Some(credential) = credential {
        req = credential.authenticate(req);
    }

    Ok(req.build()?)
}

async fn response_lines(
    res: impl tokio::io::AsyncRead,
) -> Result<impl futures::Stream<Item = Result<String, std::io::Error>>, reqwest::Error> {
    use tokio_util::codec::{FramedRead, LinesCodec};
    // Bound per-line buffering so a malicious or compromised server cannot
    // stream an arbitrarily long line (no newline) and grow a single buffer
    // until the daemon runs out of memory. Overflow surfaces as an io error,
    // which drops to the existing retry/backoff path.
    const MAX_LINE_BYTES: usize = 1 << 20; // 1 MiB
    let lines = FramedRead::new(res, LinesCodec::new_with_max_length(MAX_LINE_BYTES)).map(|r| {
        r.map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))
    });
    Ok(lines)
}

#[derive(Clone, Debug)]
pub enum ConnectionState {
    Unitialized,
    Connected,
    Reconnecting {
        retry_count: u64,
        delay: Duration,
        error: Option<Arc<anyhow::Error>>,
    },
}

pub struct ListenerActor {
    pub event_tx: async_channel::Sender<ListenerEvent>,
    pub commands_rx: Option<mpsc::Receiver<ListenerCommand>>,
    pub config: ListenerConfig,
    state_tx: watch::Sender<ConnectionState>,
}

impl ListenerActor {
    pub async fn run_loop(mut self) {
        let span = tracing::info_span!("listener_loop", topic = %self.config.topic);
        async {
            let mut commands_rx = self.commands_rx.take().unwrap();
            let state_rx = self.state_tx.subscribe();
            'outer: loop {
                let mut supervised = std::pin::pin!(self.run_supervised_loop());
                loop {
                    select! {
                        _ = &mut supervised => {
                            info!("supervised loop ended");
                            break 'outer;
                        },
                        cmd = commands_rx.recv() => {
                            match cmd {
                                Some(ListenerCommand::Restart) => {
                                    info!("restarting listener");
                                    continue 'outer;
                                }
                                Some(ListenerCommand::Shutdown) => {
                                    info!("shutting down listener");
                                    break 'outer;
                                }
                                Some(ListenerCommand::GetState(tx)) => {
                                    debug!("getting listener state");
                                    let state = state_rx.borrow().clone();
                                    if tx.send(state).is_err() {
                                        warn!("failed to send state - receiver dropped");
                                    }
                                }
                                None => {
                                    error!("command channel closed");
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
        }
        .instrument(span)
        .await;
    }

    async fn set_state(&mut self, state: ConnectionState) {
        self.state_tx.send_replace(state.clone());
        let _ = self
            .event_tx
            .send(ListenerEvent::ConnectionStateChanged(state))
            .await;
    }
    async fn run_supervised_loop(&mut self) {
        let span = tracing::info_span!("supervised_loop");
        async {
            let retrier = || {
                crate::retry::WaitExponentialRandom::builder()
                    .min(Duration::from_secs(1))
                    .max(Duration::from_secs(5 * 60))
                    .build()
            };
            let mut retry = retrier();
            loop {
                let start_time = std::time::Instant::now();

                if let Err(e) = self.recv_and_forward_loop().await {
                    let uptime = std::time::Instant::now().duration_since(start_time);
                    // Reset retry delay to minimum if uptime was decent enough
                    if uptime > Duration::from_secs(60 * 4) {
                        debug!("resetting retry delay due to sufficient uptime");
                        retry = retrier();
                    }
                    error!(error = ?e, "connection error");
                    self.set_state(ConnectionState::Reconnecting {
                        retry_count: retry.count(),
                        delay: retry.next_delay(),
                        error: Some(Arc::new(e)),
                    })
                    .await;
                    info!(delay = ?retry.next_delay(), "waiting before reconnect attempt");
                    retry.wait().await;
                } else {
                    break;
                }
            }
        }
        .instrument(span)
        .await;
    }

    async fn recv_and_forward_loop(&mut self) -> anyhow::Result<()> {
        let span = tracing::info_span!("receive_loop",
            endpoint = %self.config.endpoint,
            topic = %self.config.topic,
            since = %self.config.since
        );
        async {
            let creds = self.config.credentials.get(&self.config.endpoint);
            debug!("creating request");
            let req = topic_request(
                &self.config.http_client,
                &self.config.endpoint,
                &self.config.topic,
                self.config.since,
                creds.as_ref(),
            );

            debug!("executing request");
            info!(has_credentials = creds.is_some(), "connecting");
            let timeout = self.config.response_timeout;
            let res = tokio::time::timeout(timeout, self.config.http_client.execute(req?))
                .await
                .map_err(|_| {
                    anyhow::anyhow!(
                        "timed out after {}s waiting for response headers from {} (if behind a reverse proxy, disable proxy buffering for /json)",
                        timeout.as_secs(),
                        self.config.endpoint
                    )
                })??;
            let res = res.error_for_status()?;
            debug!(status = %res.status(), version = ?res.version(), "received response headers");
            let reader = tokio_util::io::StreamReader::new(
                res.bytes_stream()
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string())),
            );
            let stream = response_lines(reader).await?;
            tokio::pin!(stream);

            // ntfy immediately emits an `open` event on `/<topic>/json`. Waiting for
            // the first valid line before reporting Connected detects reverse proxies
            // that send 200 OK headers but buffer the streaming body indefinitely.
            let first_line = tokio::time::timeout(timeout, stream.next())
                .await
                .map_err(|_| {
                    anyhow::anyhow!(
                        "timed out after {}s waiting for initial stream event from {} (if behind a reverse proxy, disable proxy buffering for /json)",
                        timeout.as_secs(),
                        self.config.endpoint
                    )
                })?
                .ok_or_else(|| anyhow::anyhow!("connection closed by server before initial stream event"))??;

            let first_event = self.parse_server_event(&first_line)?;
            self.set_state(ConnectionState::Connected).await;
            info!("connection established");

            info!(topic = %&self.config.topic, "listening");
            if !self.dispatch_event(first_event).await {
                return Ok(());
            }

            loop {
                let next = tokio::time::timeout(self.config.inactivity_timeout, stream.next())
                    .await
                    .map_err(|_| {
                        anyhow::anyhow!(
                            "stream idle for {}s (no message or keepalive) from {}; forcing reconnect",
                            self.config.inactivity_timeout.as_secs(),
                            self.config.endpoint
                        )
                    })?;
                let Some(msg) = next else { break };
                let msg = msg?;
                let event = self.parse_server_event(&msg)?;
                if !self.dispatch_event(event).await {
                    return Ok(());
                }
            }

            // A `/<topic>/json` stream is meant to stay open indefinitely; a clean EOF
            // (for example, a reverse proxy idle read timeout) must trigger reconnect.
            Err(anyhow::anyhow!("connection closed by server"))
        }
        .instrument(span)
        .await
    }

    fn parse_server_event(&mut self, msg: &str) -> anyhow::Result<ServerEvent> {
        let min_msg = serde_json::from_str::<models::MinMessage>(msg)
            .map_err(|e| Error::InvalidMinMessage(msg.to_string(), e))?;
        self.config.since = min_msg.time.max(self.config.since);

        let event =
            serde_json::from_str(msg).map_err(|e| Error::InvalidMessage(msg.to_string(), e))?;
        Ok(event)
    }

    /// Forward a parsed server event to the subscription actor. Returns `false` if
    /// the receiver was dropped (listener is being torn down).
    async fn dispatch_event(&self, event: ServerEvent) -> bool {
        match event {
            ServerEvent::Message(mut msg) => {
                self.try_decrypt(&mut msg);
                debug!(id = %msg.id, "forwarding message");
                self.event_tx
                    .send(ListenerEvent::Message(msg))
                    .await
                    .is_ok()
            }
            ServerEvent::KeepAlive { id, .. } => {
                debug!(id = %id, "received keepalive");
                true
            }
            ServerEvent::Open { id, .. } => {
                debug!(id = %id, "received open event");
                true
            }
            ServerEvent::MessageClear { sequence_id }
            | ServerEvent::MessageDelete { sequence_id } => {
                debug!(seq_id = %sequence_id, "received clear/delete event");
                self.event_tx
                    .send(ListenerEvent::MessageRemoved {
                        seq_id: sequence_id,
                    })
                    .await
                    .is_ok()
            }
        }
    }

    fn try_decrypt(&self, msg: &mut models::ReceivedMessage) {
        let Some(key) = self
            .config
            .keys
            .get(&self.config.endpoint, &self.config.topic)
        else {
            return;
        };
        let Some(ciphertext) = &msg.message else {
            return;
        };

        // ntfy.sh keys: "base64 encoded 32-byte keys"
        // Let's decode the key
        let Ok(key_bytes) = general_purpose::STANDARD.decode(&key) else {
            error!("Invalid base64 key for topic {}", self.config.topic);
            return;
        };
        if key_bytes.len() != 32 {
            error!(
                "Invalid key length for topic {} (expected 32 bytes)",
                self.config.topic
            );
            return;
        }

        // Ciphertext format:
        // ntfy uses AES-GCM. The raw message is base64 encoded.
        // It consists of version (1 byte) + nonce (12 bytes) + ciphertext.
        // But ntfy docs say: "The message is encrypted using AES-256-GCM. The encryption key is derived from the password using PBKDF2... Wait."
        // Let's re-read ntfy docs on encryption.
        // "End-to-end encryption ... You can generate a key ... The key is a 32-byte random string."
        // "Messages are encrypted using AES-GCM (256 bit). The nonce (IV) is 12 bytes long."
        // "The encrypted message is constructed as follows: <1 byte version> <12 bytes nonce> <ciphertext>"
        // Version is currently 1.

        let Ok(raw) = general_purpose::STANDARD.decode(ciphertext) else {
            // Not base64, maybe not encrypted or just garbage?
            // If we have a key, we expect it to be encrypted.
            return;
        };

        if raw.len() < 1 + 12 {
            return;
        }

        let version = raw[0];
        if version != 1 {
            error!("Unsupported encryption version: {}", version);
            return;
        }

        let nonce = Nonce::try_from(&raw[1..13]).expect("12-byte nonce");
        let ciphertext_body = &raw[13..];

        let cipher = Aes256Gcm::new_from_slice(&key_bytes).expect("Key size verified");

        match cipher.decrypt(&nonce, ciphertext_body) {
            Ok(plaintext) => {
                if let Ok(utf8) = String::from_utf8(plaintext) {
                    debug!("Decrypted message for topic {}", self.config.topic);
                    msg.message = Some(utf8);
                }
            }
            Err(_) => {
                error!("Failed to decrypt message for topic {}", self.config.topic);
            }
        }
    }
}

// Reliable listener implementation
#[derive(Clone)]
pub struct ListenerHandle {
    pub events: async_channel::Receiver<ListenerEvent>,
    pub config: ListenerConfig,
    pub commands: mpsc::Sender<ListenerCommand>,
    state_rx: watch::Receiver<ConnectionState>,
}

impl ListenerHandle {
    pub fn new(config: ListenerConfig) -> ListenerHandle {
        let (event_tx, event_rx) = async_channel::bounded(64);
        let (commands_tx, commands_rx) = mpsc::channel(1);
        let (state_tx, state_rx) = watch::channel(ConnectionState::Unitialized);

        let config_clone = config.clone();

        // use a new local set to isolate panics
        let local_set = LocalSet::new();
        local_set.spawn_local(async move {
            let this = ListenerActor {
                event_tx,
                commands_rx: Some(commands_rx),
                config: config_clone,
                state_tx,
            };

            this.run_loop().await;
        });
        spawn_local(local_set);

        Self {
            events: event_rx,
            config,
            commands: commands_tx,
            state_rx,
        }
    }

    pub async fn state(&self) -> ConnectionState {
        self.state_rx.borrow().clone()
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    // JSON captured live from ntfy.sh (see issue #24).
    #[test]
    fn parses_update_and_clear_events() {
        let update = r#"{"id":"upd","sequence_id":"orig","time":1,"event":"message","topic":"t","message":"50%"}"#;
        match serde_json::from_str::<ServerEvent>(update).unwrap() {
            ServerEvent::Message(m) => {
                assert_eq!(m.id, "upd");
                assert_eq!(m.sequence_id.as_deref(), Some("orig"));
                assert_eq!(m.seq_key(), "orig");
            }
            other => panic!("expected Message, got {other:?}"),
        }

        let clear =
            r#"{"id":"x","sequence_id":"orig","time":2,"event":"message_clear","topic":"t"}"#;
        match serde_json::from_str::<ServerEvent>(clear).unwrap() {
            ServerEvent::MessageClear { sequence_id } => assert_eq!(sequence_id, "orig"),
            other => panic!("expected MessageClear, got {other:?}"),
        }

        // A plain message has no sequence_id; seq_key falls back to its own id.
        let plain = r#"{"id":"solo","time":3,"event":"message","topic":"t","message":"hi"}"#;
        match serde_json::from_str::<ServerEvent>(plain).unwrap() {
            ServerEvent::Message(m) => {
                assert!(m.sequence_id.is_none());
                assert_eq!(m.seq_key(), "solo");
            }
            other => panic!("expected Message, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use models::Subscription;
    use serde_json::json;
    use tokio::task::LocalSet;

    use crate::http_client::NullableClient;

    use super::*;

    async fn test_listener_config(http_client: HttpClient) -> ListenerConfig {
        ListenerConfig {
            http_client,
            credentials: Credentials::new_nullable(vec![]).await.unwrap(),
            keys: crate::keys::Keys::new_nullable(std::collections::HashMap::new()).unwrap(),
            endpoint: "http://localhost".to_string(),
            topic: "test".to_string(),
            since: 0,
            response_timeout: Duration::from_secs(5),
            inactivity_timeout: DEFAULT_INACTIVITY_TIMEOUT,
        }
    }

    #[tokio::test]
    async fn test_listener_reconnects_on_http_status_500() {
        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new_nullable({
                    let url = Subscription::build_url("http://localhost", "test", 0).unwrap();
                    NullableClient::builder()
                        .text_response(url.clone(), 500, "failed")
                        .json_response(
                            url,
                            200,
                            json!({"id":"SLiKI64DOt","time":1635528757,"event":"open","topic":"mytopic"}),
                        )
                        .unwrap()
                        .build()
                });
                let config = test_listener_config(http_client).await;

                let listener = ListenerHandle::new(config);
                let items: Vec<_> = listener.events.take(2).collect().await;

                assert!(
                    matches!(
                        &items[..],
                        &[
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting { .. }),
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Connected),
                        ]
                    ),
                    "unexpected events: {items:?}"
                );
            })
            .await;
    }

    #[tokio::test]
    async fn test_listener_reconnects_on_invalid_message() {
        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new_nullable({
                    let url = Subscription::build_url("http://localhost", "test", 0).unwrap();
                    NullableClient::builder()
                        .text_response(url.clone(), 200, "invalid message\n")
                        .json_response(
                            url,
                            200,
                            json!({"id":"SLiKI64DOt","time":1635528757,"event":"open","topic":"mytopic"}),
                        )
                        .unwrap()
                        .build()
                });
                let config = test_listener_config(http_client).await;

                let listener = ListenerHandle::new(config);
                let items: Vec<_> = listener.events.take(2).collect().await;

                assert!(
                    matches!(
                        &items[..],
                        &[
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting { .. }),
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Connected),
                        ]
                    ),
                    "unexpected events: {items:?}"
                );
            })
            .await;
    }

    #[tokio::test]
    async fn test_listener_replays_cached_messages_from_since_zero() {
        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let body = format!(
                    "{}\n{}\n",
                    json!({"id":"open","time":1_700_000_000,"event":"open","topic":"test"}),
                    json!({"id":"old1","time":1_700_000_001,"event":"message","topic":"test","message":"old"})
                );

                let http_client = HttpClient::new_nullable({
                    let url = Subscription::build_url("http://localhost", "test", 0).unwrap();
                    NullableClient::builder()
                        .text_response(url, 200, body)
                        .build()
                });
                let config = test_listener_config(http_client).await;

                let listener = ListenerHandle::new(config);
                let items: Vec<_> = listener.events.take(2).collect().await;

                assert!(
                    matches!(
                        &items[..],
                        &[
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Connected),
                            ListenerEvent::Message(_),
                        ]
                    ),
                    "unexpected events: {items:?}"
                );
                if let ListenerEvent::Message(msg) = &items[1] {
                    assert_eq!(msg.id, "old1");
                } else {
                    panic!("expected historical message");
                }
            })
            .await;
    }

    #[tokio::test]
    async fn test_listener_reconnects_on_clean_eof() {
        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let url0 = Subscription::build_url("http://localhost", "test", 0).unwrap();
                let url1 =
                    Subscription::build_url("http://localhost", "test", 1_700_000_000).unwrap();
                let body1 = format!(
                    "{}\n",
                    json!({"id":"open1","time":1_700_000_000,"event":"open","topic":"test"}),
                );
                let body2 = format!(
                    "{}\n{}\n",
                    json!({"id":"open2","time":1_700_000_005,"event":"open","topic":"test"}),
                    json!({"id":"after_eof","time":1_700_000_006,"event":"message","topic":"test","message":"hi"})
                );

                let http_client = HttpClient::new_nullable(
                    NullableClient::builder()
                        .text_response(url0, 200, body1)
                        .text_response(url1, 200, body2)
                        .build(),
                );
                let config = test_listener_config(http_client).await;

                let listener = ListenerHandle::new(config);
                let items: Vec<_> = listener.events.take(4).collect().await;

                assert!(
                    matches!(
                        &items[..],
                        &[
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Connected),
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting { .. }),
                            ListenerEvent::ConnectionStateChanged(ConnectionState::Connected),
                            ListenerEvent::Message(_),
                        ]
                    ),
                    "unexpected events: {items:?}"
                );
                if let ListenerEvent::Message(msg) = &items[3] {
                    assert_eq!(msg.id, "after_eof");
                } else {
                    panic!("expected message after EOF reconnect");
                }
            })
            .await;
    }

    #[tokio::test]
    async fn test_listener_times_out_when_headers_hang() {
        use tokio::net::TcpListener;

        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        // Accept TCP connections and hold them open without sending any bytes.
        let server_task = tokio::spawn(async move {
            let mut sockets = Vec::new();
            if let Ok((sock, _)) = tcp.accept().await {
                sockets.push(sock);
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });

        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new(crate::ntfy::build_client().unwrap());
                let mut config = test_listener_config(http_client).await;
                config.endpoint = format!("http://{addr}");
                config.response_timeout = Duration::from_millis(150);

                let listener = ListenerHandle::new(config);
                let ev = tokio::time::timeout(Duration::from_secs(2), listener.events.recv())
                    .await
                    .expect("expected timeout event promptly")
                    .unwrap();
                match ev {
                    ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting {
                        error: Some(err),
                        ..
                    }) => {
                        let msg = err.to_string();
                        assert!(
                            msg.contains("timed out"),
                            "expected timeout error, got: {msg}"
                        );
                    }
                    other => panic!("expected Reconnecting with timeout error, got: {other:?}"),
                }
                let _ = listener.commands.send(ListenerCommand::Shutdown).await;
            })
            .await;

        server_task.abort();
    }

    #[tokio::test]
    async fn test_listener_times_out_when_stream_body_is_buffered() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = tcp.accept().await {
                // Send 200 OK headers immediately, then withhold the body (simulating proxy buffering).
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n")
                    .await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });

        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new(crate::ntfy::build_client().unwrap());
                let mut config = test_listener_config(http_client).await;
                config.endpoint = format!("http://{addr}");
                config.response_timeout = Duration::from_millis(150);

                let listener = ListenerHandle::new(config);
                let ev = tokio::time::timeout(Duration::from_secs(2), listener.events.recv())
                    .await
                    .expect("expected timeout event promptly")
                    .unwrap();
                match ev {
                    ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting {
                        error: Some(err),
                        ..
                    }) => {
                        let msg = err.to_string();
                        assert!(
                            msg.contains("initial stream event"),
                            "expected initial stream event timeout, got: {msg}"
                        );
                    }
                    other => panic!("expected Reconnecting with timeout error, got: {other:?}"),
                }
                let _ = listener.commands.send(ListenerCommand::Shutdown).await;
            })
            .await;

        server_task.abort();
    }

    #[tokio::test]
    async fn test_listener_reconnects_when_established_stream_goes_silent() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = tcp.accept().await {
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n")
                    .await;
                // Valid `open` event, then silence forever: a half-open stream that
                // never EOFs and never sends a keepalive.
                let line =
                    "{\"id\":\"SLiKI64DOt\",\"time\":1635528757,\"event\":\"open\",\"topic\":\"mytopic\"}\n";
                let _ = sock
                    .write_all(format!("{:x}\r\n{}\r\n", line.len(), line).as_bytes())
                    .await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });

        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new(crate::ntfy::build_client().unwrap());
                let mut config = test_listener_config(http_client).await;
                config.endpoint = format!("http://{addr}");
                config.inactivity_timeout = Duration::from_millis(150);

                let listener = ListenerHandle::new(config);
                loop {
                    let ev = tokio::time::timeout(Duration::from_secs(2), listener.events.recv())
                        .await
                        .expect("expected inactivity timeout event promptly")
                        .unwrap();
                    match ev {
                        ListenerEvent::ConnectionStateChanged(ConnectionState::Connected) => {
                            continue;
                        }
                        ListenerEvent::ConnectionStateChanged(ConnectionState::Reconnecting {
                            error: Some(err),
                            ..
                        }) => {
                            let msg = err.to_string();
                            assert!(
                                msg.contains("stream idle"),
                                "expected stream idle timeout, got: {msg}"
                            );
                            break;
                        }
                        other => panic!("expected Connected then idle-timeout Reconnecting, got: {other:?}"),
                    }
                }
                let _ = listener.commands.send(ListenerCommand::Shutdown).await;
            })
            .await;

        server_task.abort();
    }

    #[tokio::test]
    async fn test_get_state_does_not_cancel_active_connection() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_clone = accepts.clone();
        let server_task = tokio::spawn(async move {
            let mut sockets = Vec::new();
            while let Ok((mut sock, _)) = tcp.accept().await {
                accepts_clone.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let line = r#"{"id":"open1","time":1700000000,"event":"open","topic":"test"}"#;
                let chunk = format!("{:x}\r\n{}\n\r\n", line.len() + 1, line);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n{chunk}"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                sockets.push(sock);
            }
        });

        let local_set = LocalSet::new();
        local_set
            .run_until(async {
                let http_client = HttpClient::new(crate::ntfy::build_client().unwrap());
                let mut config = test_listener_config(http_client).await;
                config.endpoint = format!("http://{addr}");

                let listener = ListenerHandle::new(config);
                let ev = tokio::time::timeout(Duration::from_secs(2), listener.events.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert!(matches!(
                    ev,
                    ListenerEvent::ConnectionStateChanged(ConnectionState::Connected)
                ));

                // Both handle.state() and ListenerCommand::GetState must not tear down the stream.
                assert!(matches!(listener.state().await, ConnectionState::Connected));
                let (tx, rx) = oneshot::channel();
                listener
                    .commands
                    .send(ListenerCommand::GetState(tx))
                    .await
                    .unwrap();
                assert!(matches!(rx.await.unwrap(), ConnectionState::Connected));

                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(accepts.load(Ordering::SeqCst), 1);

                let _ = listener.commands.send(ListenerCommand::Shutdown).await;
            })
            .await;

        server_task.abort();
    }
}
