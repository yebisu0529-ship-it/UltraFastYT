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
    let mut events = state.ws.subscribe();

    // Push the current snapshot immediately so the UI boots into a known state.
    if let Ok(snapshot) = state.backend.snapshot().await {
        if send_event(&mut socket, WsEvent::State(snapshot))
            .await
            .is_err()
        {
            return;
        }
    }

    let mut ticker = tokio::time::interval(SPECTRUM_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    if send_event(&mut socket, event).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(skipped, "ws session lagged behind broadcasts");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ticker.tick() => {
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
                        if send_event(&mut socket, event).await.is_err() {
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

async fn send_event(socket: &mut WebSocket, event: WsEvent) -> Result<(), axum::Error> {
    let text = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
    socket.send(Message::Text(text.into())).await
}
