//! WebSocket hub for `/ws`.
//!
//! [`WsBroadcaster`] is the process-wide fan-out point: any part of the app (player events,
//! handoffs, sponsor skips, toasts) pushes a [`WsEvent`] and every connected session receives
//! it. Each session additionally polls the backend for [`SpectrumFrame`]s every
//! [`SPECTRUM_INTERVAL`] while playback is running, exactly as the contract requires.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use rytm_core::{PlaybackStatus, WsEvent};
use tokio::sync::broadcast;
use tokio::time::MissedTickBehavior;

use crate::ServerState;

/// How often a playing session receives a `spectrum` frame.
pub const SPECTRUM_INTERVAL: Duration = Duration::from_millis(250);

struct PreSerializedWsEvent {
    event: WsEvent,
    json: OnceLock<Utf8Bytes>,
}

impl PreSerializedWsEvent {
    fn new(event: WsEvent) -> Self {
        Self {
            event,
            json: OnceLock::new(),
        }
    }

    fn to_utf8_bytes(&self) -> Utf8Bytes {
        self.json
            .get_or_init(|| encode_ws_event(&self.event))
            .clone()
    }
}

fn encode_ws_event(event: &WsEvent) -> Utf8Bytes {
    serde_json::to_string(event).map_or_else(|_| Utf8Bytes::from_static("{}"), Utf8Bytes::from)
}

/// Process-wide `WsEvent` fan-out hub.
pub struct WsBroadcaster {
    tx: broadcast::Sender<WsEvent>,
    wire_tx: broadcast::Sender<Arc<PreSerializedWsEvent>>,
    send_lock: parking_lot::Mutex<()>,
}

impl WsBroadcaster {
    /// Create a broadcaster with a bounded queue of 256 events per subscriber.
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(256);
        let (wire_tx, _wire_rx) = broadcast::channel(256);
        Self {
            tx,
            wire_tx,
            send_lock: parking_lot::Mutex::new(()),
        }
    }

    /// Broadcast an event to all connected sessions (no-op when nobody listens).
    pub fn send(&self, event: WsEvent) {
        let _guard = self.send_lock.lock();
        let has_in_proc = self.tx.receiver_count() > 0;
        let has_wire = self.wire_tx.receiver_count() > 0;
        match (has_in_proc, has_wire) {
            (false, false) => {}
            (true, false) => {
                let _ = self.tx.send(event);
            }
            (false, true) => {
                let _ = self
                    .wire_tx
                    .send(Arc::new(PreSerializedWsEvent::new(event)));
            }
            (true, true) => {
                let _ = self.tx.send(event.clone());
                let _ = self
                    .wire_tx
                    .send(Arc::new(PreSerializedWsEvent::new(event)));
            }
        }
    }

    /// Whether anybody would receive an event sent now.
    pub fn has_listeners(&self) -> bool {
        self.tx.receiver_count() > 0 || self.wire_tx.receiver_count() > 0
    }

    /// Subscribe a new session (or test observer).
    pub fn subscribe(&self) -> broadcast::Receiver<WsEvent> {
        self.tx.subscribe()
    }

    fn subscribe_wire(&self) -> broadcast::Receiver<Arc<PreSerializedWsEvent>> {
        self.wire_tx.subscribe()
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

#[derive(Default)]
pub struct LaggedEvents {
    retained: std::collections::VecDeque<WsEvent>,
    timer: Option<rytm_core::SleepTimerStatus>,
    handoff: Option<rytm_core::HandoffPayload>,
}

impl LaggedEvents {
    fn observe(&mut self, event: WsEvent) {
        match event {
            WsEvent::State(_)
            | WsEvent::VideoSync(_)
            | WsEvent::Spectrum { .. }
            | WsEvent::SignalPath(_)
            | WsEvent::Loudness(_) => {}
            WsEvent::SleepTimer(timer) => self.timer = Some(timer),
            WsEvent::Handoff(handoff) => self.handoff = Some(handoff),
            WsEvent::ChordChartUpdated(update) => {
                self.retained.retain(|existing| {
                    !matches!(existing, WsEvent::ChordChartUpdated(previous) if previous.track_id == update.track_id)
                });
                self.retained.push_back(WsEvent::ChordChartUpdated(update));
            }
            other => self.retained.push_back(other),
        }
    }

    pub fn drain(events: &mut broadcast::Receiver<WsEvent>) -> Self {
        let mut pending = Self::default();
        for _ in 0..events.len() {
            match events.try_recv() {
                Ok(event) => pending.observe(event),
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        pending
    }

    fn drain_wire(events: &mut broadcast::Receiver<Arc<PreSerializedWsEvent>>) -> Self {
        let mut pending = Self::default();
        for _ in 0..events.len() {
            match events.try_recv() {
                Ok(item) => match &item.event {
                    WsEvent::State(_)
                    | WsEvent::VideoSync(_)
                    | WsEvent::Spectrum { .. }
                    | WsEvent::SignalPath(_)
                    | WsEvent::Loudness(_) => {}
                    other => pending.observe(other.clone()),
                },
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        pending
    }

    pub fn replay(
        mut self,
        snapshot: Option<rytm_core::PlaybackSnapshot>,
        timer: Option<rytm_core::SleepTimerStatus>,
    ) -> std::collections::VecDeque<WsEvent> {
        if let Some(snapshot) = snapshot {
            let id = match snapshot.axis {
                rytm_core::AppAxis::Music => snapshot.current_track.as_ref().map(|t| &t.id),
                rytm_core::AppAxis::YouTube => snapshot.current_video.as_ref().map(|v| &v.id),
            };
            if let Some(mut handoff) = self.handoff
                && handoff.to_axis == snapshot.axis
                && Some(&handoff.media_id) == id
            {
                handoff.position_ms = snapshot.position_ms;
                handoff.was_playing = snapshot.status == PlaybackStatus::Playing;
                self.retained.push_front(WsEvent::Handoff(handoff));
            }
            self.retained.push_front(WsEvent::State(snapshot));
        }
        if let Some(timer) = timer.or(self.timer) {
            self.retained.push_back(WsEvent::SleepTimer(timer));
        }
        self.retained.push_back(WsEvent::RecommendationsInvalidated);
        self.retained
    }
}

async fn pump_session(socket: &mut WebSocket, state: &ServerState) {
    let mut events = state.ws.subscribe_wire();

    // Push the current snapshot immediately so the UI boots into a known state.
    let Ok(mut is_playing) = send_snapshot(socket, state).await else {
        return;
    };

    let broadcasts_spectrum = state.backend.broadcasts_spectrum();
    let mut ticker = tokio::time::interval(SPECTRUM_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(item) => {
                    if let WsEvent::State(ref snapshot) = item.event {
                        is_playing = snapshot.status == PlaybackStatus::Playing;
                    }
                    if socket.send(Message::Text(item.to_utf8_bytes())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(skipped, "ws session lagged behind broadcasts");
                    let pending = LaggedEvents::drain_wire(&mut events);
                    let (snapshot, timer) = tokio::join!(
                        state.backend.snapshot(),
                        state.backend.sleep_timer_status()
                    );
                    if snapshot.is_err() {
                        is_playing = false;
                    }
                    let mut replay = pending.replay(snapshot.ok(), timer.ok());
                    while let Some(event) = replay.pop_front() {
                        if let WsEvent::State(ref snapshot) = event {
                            is_playing = snapshot.status == PlaybackStatus::Playing;
                        }
                        if send_event(socket, event).await.is_err() {
                            return;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ticker.tick(), if !broadcasts_spectrum && is_playing => {
                let playing = matches!(
                    state.backend.snapshot().await.map(|snapshot| snapshot.status),
                    Ok(PlaybackStatus::Playing)
                );
                is_playing = playing;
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

async fn send_snapshot(socket: &mut WebSocket, state: &ServerState) -> Result<bool, axum::Error> {
    if let Ok(snapshot) = state.backend.snapshot().await {
        let playing = snapshot.status == PlaybackStatus::Playing;
        send_event(socket, WsEvent::State(snapshot)).await?;
        return Ok(playing);
    }
    Ok(false)
}

async fn send_event(socket: &mut WebSocket, event: WsEvent) -> Result<(), axum::Error> {
    socket.send(Message::Text(encode_ws_event(&event))).await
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

    #[test]
    fn lagged_handoff_follows_the_current_media_and_clock() {
        use rytm_core::{AppAxis, HandoffPayload, PlaybackSnapshot, Track};

        let snapshot = PlaybackSnapshot {
            axis: AppAxis::Music,
            current_track: Some(Track {
                id: "current".into(),
                ..Default::default()
            }),
            status: PlaybackStatus::Paused,
            position_ms: 51_000,
            ..Default::default()
        };
        for (target, media, keep) in [
            (AppAxis::Music, "previous", false),
            (AppAxis::YouTube, "current", false),
            (AppAxis::Music, "current", true),
        ] {
            let ws = WsBroadcaster::new();
            let mut rx = ws.subscribe();
            for _ in 0..300 {
                ws.send(WsEvent::State(snapshot.clone()));
            }
            ws.send(WsEvent::Handoff(HandoffPayload {
                from_axis: if target == AppAxis::Music {
                    AppAxis::YouTube
                } else {
                    AppAxis::Music
                },
                to_axis: target,
                media_id: media.into(),
                position_ms: 10,
                was_playing: true,
            }));
            let mut events = LaggedEvents::drain(&mut rx).replay(Some(snapshot.clone()), None);
            assert!(matches!(events.pop_front(), Some(WsEvent::State(s)) if s == snapshot));
            if keep {
                assert!(matches!(events.pop_front(), Some(WsEvent::Handoff(h))
                    if h.position_ms == 51_000 && !h.was_playing && h.media_id == "current"));
            }
            assert_eq!(
                events.pop_front(),
                Some(WsEvent::RecommendationsInvalidated)
            );
            assert!(events.is_empty());
        }
    }

    #[tokio::test]
    async fn lagged_video_resync_never_replays_stale_clocks() {
        let state = test_state();
        let playing = state
            .backend
            .play(crate::backend::PlayRequest {
                video_id: Some("AbCd0123-_Z".into()),
                position_ms: Some(20_000),
                ..Default::default()
            })
            .await
            .unwrap();
        let paused = state.backend.pause().await.unwrap();
        assert_eq!(playing.sync_epoch, paused.sync_epoch);
        let timer = state
            .backend
            .set_sleep_timer("minutes".into(), Some(30))
            .await
            .unwrap();
        let (port, server) = start_server(state.clone(), 0).await.unwrap();
        let mut socket = connect(port).await;
        let _ = read_frame(&mut socket).await;
        for _ in 0..512 {
            state.ws.send(WsEvent::State(playing.clone()));
        }
        state.ws.send(WsEvent::VideoSync(rytm_core::VideoSyncFrame {
            media_id: "AbCd0123-_Z".into(),
            sync_epoch: playing.sync_epoch,
            seq: 9,
            media_pts_ms: 13_500,
            rate: 1.0,
            running: true,
        }));
        state.ws.send(WsEvent::Spectrum {
            bands: vec![],
            peak: 0.0,
            position_ms: 13_500,
        });
        state.ws.send(WsEvent::SleepTimer(Default::default()));
        let result = serde_json::json!({"kind":"final","run_id":"kept"});
        state.ws.send(WsEvent::AiStep(result.clone()));
        for expected in [
            WsEvent::State(paused),
            WsEvent::AiStep(result),
            WsEvent::SleepTimer(timer),
            WsEvent::RecommendationsInvalidated,
        ] {
            let (opcode, frame) = read_frame(&mut socket).await;
            assert_eq!(opcode, 1);
            assert_eq!(serde_json::from_slice::<WsEvent>(&frame).unwrap(), expected);
        }
        let after = serde_json::json!({"kind":"final","run_id":"post"});
        state.ws.send(WsEvent::AiStep(after.clone()));
        let (_, frame) = read_frame(&mut socket).await;
        assert_eq!(
            serde_json::from_slice::<WsEvent>(&frame).unwrap(),
            WsEvent::AiStep(after)
        );
        server.abort();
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
        let (opcode, frame) = read_frame(&mut socket).await;
        assert_eq!(opcode, 1);
        match serde_json::from_slice(&frame).unwrap() {
            WsEvent::AiStep(event) => assert_eq!(event, retained),
            event => panic!("unexpected event after resync: {event:?}"),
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

    #[tokio::test]
    async fn idle_session_suppresses_spectrum_polling_and_zero_listeners_short_circuit() {
        let ws = WsBroadcaster::new();
        assert!(!ws.has_listeners());
        ws.send(WsEvent::RecommendationsInvalidated);
        let rx = ws.subscribe();
        assert!(ws.has_listeners());
        drop(rx);
        assert!(!ws.has_listeners());

        let state = test_state();
        let (port, server) = start_server(state.clone(), 0).await.unwrap();
        let mut socket = connect(port).await;
        let (_, initial) = read_frame(&mut socket).await;
        assert!(matches!(
            serde_json::from_slice::<WsEvent>(&initial).unwrap(),
            WsEvent::State(s) if s.status != PlaybackStatus::Playing
        ));

        let playing = state
            .backend
            .play(crate::backend::PlayRequest {
                video_id: Some("AbCd0123-_Z".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(playing.status, PlaybackStatus::Playing);
        assert!(
            tokio::time::timeout(
                SPECTRUM_INTERVAL + Duration::from_millis(120),
                socket.fill_buf()
            )
            .await
            .is_err()
        );

        state.ws.send(WsEvent::State(playing.clone()));
        let (_, state_frame) = read_frame(&mut socket).await;
        assert_eq!(
            serde_json::from_slice::<WsEvent>(&state_frame).unwrap(),
            WsEvent::State(playing)
        );
        let (_, spectrum_frame) = read_frame(&mut socket).await;
        assert!(matches!(
            serde_json::from_slice::<WsEvent>(&spectrum_frame).unwrap(),
            WsEvent::Spectrum { .. }
        ));

        let paused = state.backend.pause().await.unwrap();
        state.ws.send(WsEvent::State(paused.clone()));
        loop {
            let (_, frame) = read_frame(&mut socket).await;
            if serde_json::from_slice::<WsEvent>(&frame).unwrap() == WsEvent::State(paused.clone())
            {
                break;
            }
        }
        assert!(
            tokio::time::timeout(
                SPECTRUM_INTERVAL + Duration::from_millis(120),
                socket.fill_buf()
            )
            .await
            .is_err()
        );

        let _ = state.backend.resume().await.unwrap();
        let mut late_playing = connect(port).await;
        let (_, snap_frame) = read_frame(&mut late_playing).await;
        assert!(matches!(
            serde_json::from_slice::<WsEvent>(&snap_frame).unwrap(),
            WsEvent::State(s) if s.status == PlaybackStatus::Playing
        ));
        let (_, late_spectrum) = read_frame(&mut late_playing).await;
        assert!(matches!(
            serde_json::from_slice::<WsEvent>(&late_spectrum).unwrap(),
            WsEvent::Spectrum { .. }
        ));

        server.abort();
    }

    #[tokio::test]
    async fn wire_broadcast_serializes_once_for_multiple_clients_and_stays_lazy() {
        let ws = WsBroadcaster::new();
        let mut wire_a = ws.subscribe_wire();
        let mut wire_b = ws.subscribe_wire();
        let mut in_proc = ws.subscribe();
        assert!(ws.has_listeners());

        let toast = WsEvent::Toast {
            level: "info".into(),
            message: "single-serialize".into(),
        };
        ws.send(toast.clone());

        assert_eq!(in_proc.recv().await.unwrap(), toast);
        let item_a = wire_a.recv().await.unwrap();
        let item_b = wire_b.recv().await.unwrap();
        assert!(Arc::ptr_eq(&item_a, &item_b));
        assert!(
            item_a.json.get().is_none(),
            "lazy until first WS client encodes"
        );

        let bytes_a = item_a.to_utf8_bytes();
        let bytes_b = item_b.to_utf8_bytes();
        assert_eq!(bytes_a.as_str().as_ptr(), bytes_b.as_str().as_ptr());
        assert_eq!(
            serde_json::from_str::<WsEvent>(bytes_a.as_str()).unwrap(),
            toast
        );

        drop(in_proc);
        assert!(ws.has_listeners(), "wire listeners still count");
        drop(wire_a);
        drop(wire_b);
        assert!(!ws.has_listeners());

        let state = test_state();
        let (port, server) = start_server(state.clone(), 0).await.unwrap();
        let mut client_1 = connect(port).await;
        let mut client_2 = connect(port).await;
        let mut client_3 = connect(port).await;
        let _ = read_frame(&mut client_1).await;
        let _ = read_frame(&mut client_2).await;
        let _ = read_frame(&mut client_3).await;

        let broadcast_event = WsEvent::Toast {
            level: "info".into(),
            message: "fan-out-3".into(),
        };
        state.ws.send(broadcast_event.clone());
        for client in [&mut client_1, &mut client_2, &mut client_3] {
            let (opcode, payload) = read_frame(client).await;
            assert_eq!(opcode, 1);
            assert_eq!(
                serde_json::from_slice::<WsEvent>(&payload).unwrap(),
                broadcast_event
            );
        }
        server.abort();
    }

    #[tokio::test]
    async fn native_and_wire_subscribers_observe_identical_event_order() {
        let ws = Arc::new(WsBroadcaster::new());
        let mut in_proc = ws.subscribe();
        let mut wire = ws.subscribe_wire();
        let producers = 4usize;
        let per_producer = 50usize;
        let barrier = Arc::new(std::sync::Barrier::new(producers));

        let mut handles = Vec::with_capacity(producers);
        for p in 0..producers {
            let ws = Arc::clone(&ws);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                for i in 0..per_producer {
                    ws.send(WsEvent::Toast {
                        level: "info".into(),
                        message: format!("p{p}-{i}"),
                    });
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        let total = producers * per_producer;
        let mut native_seq = Vec::with_capacity(total);
        let mut wire_seq = Vec::with_capacity(total);
        for _ in 0..total {
            native_seq.push(in_proc.recv().await.unwrap());
            wire_seq.push(wire.recv().await.unwrap().event.clone());
        }
        assert_eq!(native_seq, wire_seq);
    }
}
