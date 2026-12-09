//! WebSocket hub for `/ws`.
//!
//! [`WsBroadcaster`] is the process-wide fan-out point: any part of the app (player events,
//! handoffs, sponsor skips, toasts) pushes a [`WsEvent`] and every connected session receives
//! it. Each session additionally polls the backend for [`SpectrumFrame`]s every
//! [`SPECTRUM_INTERVAL`] while playback is running, exactly as the contract requires.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use rytm_core::{PlaybackStatus, WsEvent};
use tokio::sync::broadcast;
use tokio::time::MissedTickBehavior;

use crate::ServerState;

/// How often a playing session receives a `spectrum` frame.
pub const SPECTRUM_INTERVAL: Duration = Duration::from_millis(250);

/// Process-wide `WsEvent` fan-out hub.
pub struct WsBroadcaster {
    tx: broadcast::Sender<WsEvent>,
}

impl WsBroadcaster {
    /// Create a broadcaster with a bounded queue of 256 events per subscriber.
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(256);
        Self { tx }
    }

    /// Broadcast an event to all connected sessions (no-op when nobody listens).
    pub fn send(&self, event: WsEvent) {
        let _ = self.tx.send(event);
    }

    /// Subscribe a new session (or test observer).
    pub fn subscribe(&self) -> broadcast::Receiver<WsEvent> {
        self.tx.subscribe()
    }
}

impl Default for WsBroadcaster {
    fn default() -> Self {
        Self::new()
    }
}

/// `GET /ws?token=..` — upgrade and run a session loop.
pub async fn ws_handler(
    State(state): State<Arc<ServerState>>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| ws_session(socket, state))
}

async fn ws_session(mut socket: WebSocket, state: Arc<ServerState>) {
    let mut shutdown = state.subscribe_shutdown();
    let shutting_down = *shutdown.borrow_and_update();
    if !shutting_down {
        tokio::select! {
            biased;
            _ = shutdown.changed() => {}
            _ = pump_session(&mut socket, &state) => return,
        }
    }
    let _ = tokio::time::timeout(SPECTRUM_INTERVAL, socket.send(Message::Close(None))).await;
}

async fn pump_session(socket: &mut WebSocket, state: &ServerState) {
    let mut events = state.ws.subscribe();

    // Push the current snapshot immediately so the UI boots into a known state.
    if send_snapshot(socket, state).await.is_err() {
        return;
    }

    let broadcasts_spectrum = state.backend.broadcasts_spectrum();
    let mut ticker = tokio::time::interval(SPECTRUM_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    if send_event(socket, event).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(skipped, "ws session lagged behind broadcasts");
                    let mut retained = Vec::new();
                    let mut closed = false;
                    loop {
                        match events.try_recv() {
                            Ok(WsEvent::State(_)) => {}
                            Ok(other) => retained.push(other),
                            Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                            Err(broadcast::error::TryRecvError::Empty) => break,
                            Err(broadcast::error::TryRecvError::Closed) => {
                                closed = true;
                                break;
                            }
                        }
                    }
                    if send_snapshot(socket, state).await.is_err() {
                        break;
                    }
                    for other in retained {
                        if send_event(socket, other).await.is_err() {
                            closed = true;
                            break;
                        }
                    }
                    if closed {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ticker.tick(), if !broadcasts_spectrum => {
                let playing = matches!(
                    state.backend.snapshot().await.map(|snapshot| snapshot.status),
                    Ok(PlaybackStatus::Playing)
                );
                if playing {
                    if let Ok(frame) = state.backend.spectrum().await {
                        let event = WsEvent::Spectrum {
                            bands: frame.bands,
                            peak: frame.peak,
                            position_ms: frame.position_ms,
                        };
                        if send_event(socket, event).await.is_err() {
                            break;
                        }
                    }
                }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {} // client pings/texts are ignored; protocol pongs are automatic
                Some(Err(_)) => break,
            },
        }
    }
}

async fn send_snapshot(socket: &mut WebSocket, state: &ServerState) -> Result<(), axum::Error> {
    if let Ok(snapshot) = state.backend.snapshot().await {
        send_event(socket, WsEvent::State(snapshot)).await?;
    }
    Ok(())
}

async fn send_event(socket: &mut WebSocket, event: WsEvent) -> Result<(), axum::Error> {
    let text = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
    socket.send(Message::Text(text.into())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockBackend, start_server};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;

    fn test_state() -> Arc<ServerState> {
        let cache_dir = std::env::temp_dir().join(format!("rytm-ws-{}", uuid::Uuid::new_v4()));
        Arc::new(ServerState::new(
            Arc::new(MockBackend::new(cache_dir)),
            "ws-test",
        ))
    }

    async fn connect(port: u16) -> BufReader<TcpStream> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let upgrade = format!(
            "GET /ws?token=ws-test HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Connection: Upgrade\r\n\
             Upgrade: websocket\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(upgrade.as_bytes()).await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("HTTP/1.1 101"), "{line}");
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        reader
    }

    async fn read_frame(reader: &mut BufReader<TcpStream>) -> (u8, Vec<u8>) {
        tokio::time::timeout(Duration::from_secs(2), async {
            let opcode = reader.read_u8().await.unwrap() & 0x0f;
            let length = match reader.read_u8().await.unwrap() {
                126 => reader.read_u16().await.unwrap() as usize,
                127 => reader.read_u64().await.unwrap() as usize,
                length => length as usize,
            };
            let mut payload = vec![0; length];
            reader.read_exact(&mut payload).await.unwrap();
            (opcode, payload)
        })
        .await
        .expect("WebSocket frame timed out")
    }

    #[tokio::test]
    async fn lagged_session_resyncs_and_delivers_retained_event() {
        let state = test_state();
        let (port, server) = start_server(state.clone(), 0).await.unwrap();
        let mut socket = connect(port).await;
        let (opcode, frame) = read_frame(&mut socket).await;
        assert_eq!(opcode, 1);
        let WsEvent::State(before) = serde_json::from_slice(&frame).unwrap() else {
            panic!("expected initial snapshot");
        };
        let updated = state
            .backend
            .set_volume(Some(0.25), None, None)
            .await
            .unwrap();
        assert_ne!(before.volume, updated.volume);
        for _ in 0..512 {
            state.ws.send(WsEvent::State(before.clone()));
        }
        let retained = serde_json::json!({"kind": "tool_result", "summary": "retained"});
        state.ws.send(WsEvent::AiStep(retained.clone()));
        let (opcode, frame) = read_frame(&mut socket).await;
        assert_eq!(opcode, 1);
        let WsEvent::State(snapshot) = serde_json::from_slice(&frame).unwrap() else {
            panic!("expected a resync snapshot");
        };
        assert_eq!(snapshot, updated);
        loop {
            let (opcode, frame) = read_frame(&mut socket).await;
            assert_eq!(opcode, 1);
            match serde_json::from_slice(&frame).unwrap() {
                WsEvent::State(stale) => panic!("unexpected stale state after resync: {stale:?}"),
                WsEvent::AiStep(event) => {
                    assert_eq!(event, retained);
                    break;
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
        server.abort();
    }

    #[tokio::test]
    async fn shutdown_closes_open_and_late_websocket_connections() {
        let state = test_state();
        let (port, server) = start_server(state.clone(), 0).await.unwrap();
        let mut socket = connect(port).await;
        assert_eq!(read_frame(&mut socket).await.0, 1);
        state.trigger_shutdown();
        assert_eq!(read_frame(&mut socket).await, (8, Vec::new()));

        let mut late = connect(port).await;
        assert_eq!(read_frame(&mut late).await, (8, Vec::new()));
        server.abort();
    }
}
