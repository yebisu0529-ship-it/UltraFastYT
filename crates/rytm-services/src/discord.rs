//! Minimal pure-Rust Discord Rich Presence client.
//!
//! Protocol: connect to the local Discord IPC endpoint — named pipes
//! `\\.\pipe\discord-ipc-0..9` on Windows — send a handshake frame
//! (opcode `0`, payload `{"v":1,"client_id":...}`) and then activity updates
//! (opcode `1`, `SET_ACTIVITY`). Every frame is
//! `[opcode: u32 LE][payload length: u32 LE][UTF-8 JSON payload]`.
//!
//! Failure philosophy: presence is decoration. If Discord is not running, if
//! we are not on Windows, or if the pipe misbehaves, updates silently no-op
//! on a background worker thread — callers never block and never receive a
//! fatal error.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Discord IPC opcodes used by this client.
pub mod opcode {
    /// Handshake: `{"v":1,"client_id":"..."}`.
    pub const HANDSHAKE: u32 = 0;
    /// Regular framed message (and the reply to the handshake).
    pub const FRAME: u32 = 1;
    /// Server asks the client to close the connection.
    pub const CLOSE: u32 = 2;
}

/// Everything the player wants to show on the Discord profile.
///
/// Optional fields are omitted from the wire format (never serialized as
/// `null`); `start_ms`/`end_ms` and the image/text fields are regrouped into
/// the Discord `timestamps`/`assets` objects by
/// [`build_activity_payload`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Activity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Unix epoch milliseconds — "elapsed" timestamp.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    /// Unix epoch milliseconds — "remaining" timestamp.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_text: Option<String>,
}

/// Frame one IPC message:
/// `[opcode: u32 LE][payload length: u32 LE][UTF-8 JSON payload]`.
///
/// The length field counts payload **bytes**, not characters.
pub fn encode_frame(opcode: u32, json: &str) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + json.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(json.as_bytes());
    frame
}

/// Pure helper: the JSON payload of the opcode-0 handshake frame.
pub fn build_handshake_payload(client_id: &str) -> String {
    serde_json::json!({ "v": 1, "client_id": client_id }).to_string()
}

/// Pure helper: the JSON payload of a `SET_ACTIVITY` (opcode 1) frame.
///
/// Optional [`Activity`] fields are omitted entirely (never `null`);
/// `start_ms`/`end_ms` are regrouped under `timestamps` and the image/text
/// fields under `assets`, matching the Discord schema.
pub fn build_activity_payload(nonce: &str, pid: u32, activity: &Activity) -> String {
    let mut activity_map = match serde_json::to_value(activity) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };

    let mut timestamps = serde_json::Map::new();
    if let Some(start) = activity_map.remove("start_ms") {
        timestamps.insert("start".to_string(), start);
    }
    if let Some(end) = activity_map.remove("end_ms") {
        timestamps.insert("end".to_string(), end);
    }
    if !timestamps.is_empty() {
        activity_map.insert(
            "timestamps".to_string(),
            serde_json::Value::Object(timestamps),
        );
    }

    let mut assets = serde_json::Map::new();
    for key in ["large_image", "large_text", "small_image", "small_text"] {
        if let Some(value) = activity_map.remove(key) {
            assets.insert(key.to_string(), value);
        }
    }
    if !assets.is_empty() {
        activity_map.insert("assets".to_string(), serde_json::Value::Object(assets));
    }

    serde_json::json!({
        "nonce": nonce,
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": serde_json::Value::Object(activity_map),
        }
    })
    .to_string()
}

const RECONNECT_BACKOFF_INITIAL: Duration = Duration::from_secs(2);
const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
enum PendingCmd {
    Update(Activity),
    Disconnect,
}

struct WorkerState {
    pending: Option<PendingCmd>,
    disconnect_pending: bool,
    worker_started: bool,
    shutdown: bool,
}

struct WorkerShared {
    client_id: String,
    state: Mutex<WorkerState>,
    cv: Condvar,
}

struct Inner {
    shared: Arc<WorkerShared>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let mut guard = lock_unpoison(&self.shared.state);
        guard.shutdown = true;
        self.shared.cv.notify_one();
    }
}

/// Exponential backoff tracker (`2s -> 60s`) used when Discord is not running
/// so absent Discord does not probe all 10 named pipes on every track change.
struct ReconnectBackoff {
    delay: Duration,
    next_attempt: Option<Instant>,
}

impl ReconnectBackoff {
    fn new() -> Self {
        Self {
            delay: RECONNECT_BACKOFF_INITIAL,
            next_attempt: None,
        }
    }

    fn can_attempt(&self, now: Instant) -> bool {
        self.next_attempt.is_none_or(|at| now >= at)
    }

    fn record_failure(&mut self, now: Instant) {
        self.next_attempt = Some(now + self.delay);
        self.delay = self.delay.saturating_mul(2).min(RECONNECT_BACKOFF_MAX);
    }

    fn reset(&mut self) {
        self.delay = RECONNECT_BACKOFF_INITIAL;
        self.next_attempt = None;
    }
}

/// Fire-and-forget Discord Rich Presence handle. Cheap to clone.
#[derive(Clone)]
pub struct DiscordRpc {
    inner: Arc<Inner>,
}

impl DiscordRpc {
    /// Create a handle for a Discord application id. Performs no I/O.
    pub fn new(client_id: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Inner {
                shared: Arc::new(WorkerShared {
                    client_id: client_id.into(),
                    state: Mutex::new(WorkerState {
                        pending: None,
                        disconnect_pending: false,
                        worker_started: false,
                        shutdown: false,
                    }),
                    cv: Condvar::new(),
                }),
            }),
        }
    }

    /// Queue a presence update. Returns immediately; a single lazy persistent
    /// worker delivers the latest coalesced command without blocking callers.
    /// Rapid calls overwrite unconsumed updates rather than dropping them.
    pub fn update(&self, activity: Activity) {
        let mut guard = lock_unpoison(&self.inner.shared.state);
        guard.pending = Some(PendingCmd::Update(activity));
        ensure_worker_started(&self.inner.shared, &mut guard);
        self.inner.shared.cv.notify_one();
    }

    /// Forget the current pipe so the next update reconnects from scratch.
    pub fn disconnect(&self) {
        let mut guard = lock_unpoison(&self.inner.shared.state);
        guard.pending = Some(PendingCmd::Disconnect);
        guard.disconnect_pending = true;
        if guard.worker_started {
            self.inner.shared.cv.notify_one();
        }
    }
}

fn lock_unpoison<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    match lock.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn ensure_worker_started(shared: &Arc<WorkerShared>, guard: &mut WorkerState) {
    if guard.worker_started || guard.shutdown {
        return;
    }
    let worker_shared = Arc::clone(shared);
    match std::thread::Builder::new()
        .name("rytm-discord-rpc".to_string())
        .spawn(move || worker_loop(worker_shared))
    {
        Ok(_) => guard.worker_started = true,
        Err(err) => {
            tracing::debug!(error = %err, "discord rpc: worker thread could not be spawned");
        }
    }
}

fn worker_loop(shared: Arc<WorkerShared>) {
    let mut conn: Option<std::fs::File> = None;
    let mut backoff = ReconnectBackoff::new();

    loop {
        let (cmd, do_disconnect) = {
            let mut guard = lock_unpoison(&shared.state);
            while guard.pending.is_none() && !guard.disconnect_pending && !guard.shutdown {
                guard = shared.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            if guard.shutdown {
                return;
            }
            (
                guard.pending.take(),
                std::mem::take(&mut guard.disconnect_pending),
            )
        };

        if do_disconnect {
            conn = None;
            backoff.reset();
        }

        if let Some(PendingCmd::Update(activity)) = cmd {
            process_update(&shared.client_id, &mut conn, &mut backoff, &activity);
        }
    }
}

fn process_update(
    client_id: &str,
    conn: &mut Option<std::fs::File>,
    backoff: &mut ReconnectBackoff,
    activity: &Activity,
) {
    let now = Instant::now();
    if conn.is_none() {
        if !backoff.can_attempt(now) {
            tracing::trace!("discord rpc: skipping connect during backoff window");
            return;
        }
        match imp::try_connect(client_id) {
            Ok(sock) => {
                *conn = Some(sock);
                backoff.reset();
            }
            Err(err) => {
                // Discord not running (or not on Windows): stay silent and back off.
                tracing::trace!(error = %err, "discord rpc unavailable");
                backoff.record_failure(now);
                return;
            }
        }
    }

    if let Some(sock) = conn.as_mut() {
        if let Err(err) = imp::send_activity(sock, activity) {
            // Pipe broke: drop it so the next update reconnects.
            tracing::debug!(error = %err, "discord rpc: dropping connection after failure");
            *conn = None;
            backoff.reset();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Activity, build_activity_payload, build_handshake_payload, encode_frame, opcode};
    use crate::error::{Result, ServiceError};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// How many `discord-ipc-N` pipe slots to probe (0..9 inclusive).
    const PIPE_SLOTS: u32 = 10;
    /// Sanity cap for one inbound frame (Discord never sends near this).
    const MAX_FRAME_BYTES: usize = 1024 * 1024;

    /// Connect to a running Discord instance and complete the handshake.
    pub(super) fn try_connect(client_id: &str) -> std::io::Result<File> {
        let mut last_error = None;
        for slot in 0..PIPE_SLOTS {
            let pipe = format!(r"\\.\pipe\discord-ipc-{slot}");
            match OpenOptions::new().read(true).write(true).open(&pipe) {
                Ok(mut sock) => match handshake(&mut sock, client_id) {
                    Ok(()) => return Ok(sock),
                    Err(err) => {
                        tracing::trace!(pipe = %pipe, error = %err, "discord rpc handshake failed");
                        last_error = Some(err);
                    }
                },
                Err(err) => {
                    // Missing or busy pipe: fall through to the next slot.
                    tracing::trace!(pipe = %pipe, error = %err, "discord rpc pipe unavailable");
                    last_error = Some(err);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no discord ipc pipe found",
            )
        }))
    }

    fn handshake(sock: &mut File, client_id: &str) -> std::io::Result<()> {
        let payload = build_handshake_payload(client_id);
        sock.write_all(&encode_frame(opcode::HANDSHAKE, &payload))?;
        let (frame_opcode, body) = read_frame(sock)?;
        if frame_opcode == opcode::CLOSE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "discord closed the pipe during handshake",
            ));
        }
        if frame_opcode != opcode::FRAME {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unexpected handshake opcode {frame_opcode}"),
            ));
        }
        tracing::trace!(bytes = body.len(), "discord rpc handshake accepted");
        Ok(())
    }

    /// Send one `SET_ACTIVITY` frame and read Discord's reply.
    pub(super) fn send_activity(sock: &mut File, activity: &Activity) -> Result<()> {
        let payload = build_activity_payload(&new_nonce(), std::process::id(), activity);
        sock.write_all(&encode_frame(opcode::FRAME, &payload))?;
        let (frame_opcode, body) = read_frame(sock)?;
        match frame_opcode {
            opcode::FRAME => {
                let reply: serde_json::Value =
                    serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                if reply.get("evt").and_then(serde_json::Value::as_str) == Some("ERROR") {
                    Err(ServiceError::Ipc(format!(
                        "discord rejected the activity: {reply}"
                    )))
                } else {
                    Ok(())
                }
            }
            opcode::CLOSE => Err(ServiceError::Ipc(
                "discord closed the ipc pipe".to_string(),
            )),
            other => Err(ServiceError::Ipc(format!(
                "unexpected ipc opcode {other}"
            ))),
        }
    }

    fn read_frame(sock: &mut File) -> std::io::Result<(u32, String)> {
        let mut header = [0u8; 8];
        sock.read_exact(&mut header)?;
        let frame_opcode = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
        let len =
            u32::from_le_bytes(header[4..8].try_into().expect("4 bytes")) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("discord frame too large: {len} bytes"),
            ));
        }
        let mut payload = vec![0u8; len];
        sock.read_exact(&mut payload)?;
        Ok((
            frame_opcode,
            String::from_utf8_lossy(&payload).into_owned(),
        ))
    }

    /// Collision-resistant-enough nonce without pulling in a uuid dependency.
    fn new_nonce() -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or(0);
        let tick = COUNTER.fetch_add(1, Ordering::Relaxed);
        format!("{nanos:x}-{:x}-{tick:x}", std::process::id())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Activity;
    use crate::error::{Result, ServiceError};

    pub(super) fn try_connect(_client_id: &str) -> std::io::Result<std::fs::File> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "discord rich presence is implemented for windows only",
        ))
    }

    pub(super) fn send_activity(
        _sock: &mut std::fs::File,
        _activity: &Activity,
    ) -> Result<()> {
        Err(ServiceError::Ipc(
            "discord rich presence is implemented for windows only".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn encodes_frames_little_endian() {
        let frame = encode_frame(opcode::HANDSHAKE, "{\"v\":1}");

        assert_eq!(&frame[0..4], &0u32.to_le_bytes());
        assert_eq!(&frame[4..8], &7u32.to_le_bytes());
        assert_eq!(&frame[8..], b"{\"v\":1}");
        assert_eq!(frame.len(), 15);
    }

    #[test]
    fn frame_length_counts_bytes_not_chars() {
        let json = "{\"state\":\"夜に駆ける\"}";
        let frame = encode_frame(opcode::FRAME, json);

        let len = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
        assert_eq!(len, json.as_bytes().len());
        assert!(len > json.chars().count());
        assert_eq!(&frame[8..], json.as_bytes());
    }

    #[test]
    fn handshake_payload_matches_protocol() {
        let payload: Value = serde_json::from_str(&build_handshake_payload("app-123")).unwrap();

        assert_eq!(payload["v"], 1);
        assert_eq!(payload["client_id"], "app-123");
    }

    #[test]
    fn activity_payload_maps_fields() {
        let activity = Activity {
            details: Some("Track — Artist".to_string()),
            state: Some("Album".to_string()),
            start_ms: Some(1_700_000_000_000),
            end_ms: Some(1_700_000_254_000),
            large_image: Some("yt:cover".to_string()),
            large_text: Some("Album".to_string()),
            small_image: None,
            small_text: None,
        };
        let payload: Value =
            serde_json::from_str(&build_activity_payload("nonce-1", 4242, &activity)).unwrap();

        assert_eq!(payload["cmd"], "SET_ACTIVITY");
        assert_eq!(payload["nonce"], "nonce-1");
        assert_eq!(payload["args"]["pid"], 4242);
        assert_eq!(payload["args"]["activity"]["details"], "Track — Artist");
        assert_eq!(payload["args"]["activity"]["state"], "Album");
        assert_eq!(
            payload["args"]["activity"]["timestamps"]["start"],
            1_700_000_000_000u64
        );
        assert_eq!(
            payload["args"]["activity"]["timestamps"]["end"],
            1_700_000_254_000u64
        );
        assert_eq!(payload["args"]["activity"]["assets"]["large_image"], "yt:cover");
        assert_eq!(payload["args"]["activity"]["assets"]["large_text"], "Album");

        // Omitted fields and snake_case leftovers must not leak through.
        assert!(payload["args"]["activity"].get("small_image").is_none());
        assert!(payload["args"]["activity"].get("start_ms").is_none());
        assert!(payload["args"]["activity"].get("end_ms").is_none());
        assert!(payload["args"]["activity"].get("large_image").is_none());
        assert!(payload["args"]["activity"].get("timestamps_start").is_none());
    }

    #[test]
    fn empty_activity_stays_empty() {
        let payload: Value =
            serde_json::from_str(&build_activity_payload("n", 1, &Activity::default())).unwrap();
        let activity = &payload["args"]["activity"];

        assert_eq!(activity.as_object().map(|map| map.len()), Some(0));
        assert!(activity.get("timestamps").is_none());
        assert!(activity.get("assets").is_none());
    }

    #[test]
    fn frame_round_trips_payload_length() {
        let activity = Activity {
            details: Some("hello".to_string()),
            ..Activity::default()
        };
        let payload = build_activity_payload("nonce", 7, &activity);
        let frame = encode_frame(opcode::FRAME, &payload);

        let len = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
        assert_eq!(len, payload.len());
        assert_eq!(frame.len(), 8 + payload.len());
    }

    #[test]
    fn reconnect_backoff_doubles_and_caps_at_60s() {
        let start = Instant::now();
        let mut backoff = ReconnectBackoff::new();
        assert!(backoff.can_attempt(start));

        let expected_secs = [2u64, 4, 8, 16, 32, 60, 60];
        let mut t = start;
        for secs in expected_secs {
            backoff.record_failure(t);
            assert!(!backoff.can_attempt(t + Duration::from_millis(100)));
            t += Duration::from_secs(secs);
            assert!(backoff.can_attempt(t), "expected ready after {secs}s");
        }

        backoff.reset();
        assert!(backoff.can_attempt(start));
    }

    #[test]
    fn coalesces_rapid_updates_and_disconnects() {
        let rpc = DiscordRpc::new("test-app");
        for i in 0..10 {
            rpc.update(Activity {
                details: Some(format!("track-{i}")),
                ..Activity::default()
            });
        }
        rpc.disconnect();
        rpc.update(Activity {
            details: Some("final-track".to_string()),
            ..Activity::default()
        });
        drop(rpc);
    }
}
