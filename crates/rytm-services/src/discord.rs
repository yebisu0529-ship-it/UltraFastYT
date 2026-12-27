//! Minimal pure-Rust Discord Rich Presence client.
//!
//! Protocol: connect to the local Discord IPC endpoint — named pipes
//! `\\.\pipe\discord-ipc-0..9` on Windows, or Unix domain sockets
//! `discord-ipc-0..9` under `$XDG_RUNTIME_DIR` (including Flatpak/Snap
//! subdirs), `/run/user/$UID`, `$TMPDIR`, and `/tmp` on Unix — send a
//! handshake frame (opcode `0`, payload `{"v":1,"client_id":...}`) and
//! then activity updates (opcode `1`, `SET_ACTIVITY`). Every frame is
//! `[opcode: u32 LE][payload length: u32 LE][UTF-8 JSON payload]`.
//!
//! Failure philosophy: presence is decoration. If Discord is not running, if
//! the platform is unsupported, or if the socket/pipe misbehaves, updates
//! silently no-op on a background worker thread — callers never block and
//! never receive a fatal error.

use std::sync::atomic::{AtomicBool, Ordering};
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
    shutdown_flag: AtomicBool,
    state: Mutex<WorkerState>,
    cv: Condvar,
}

struct Inner {
    shared: Arc<WorkerShared>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.shutdown_flag.store(true, Ordering::Release);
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
                    shutdown_flag: AtomicBool::new(false),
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
    let mut conn: Option<imp::IpcStream> = None;
    let mut backoff = ReconnectBackoff::new();
    let mut last_sent: Option<Activity> = None;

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
            last_sent = None;
            backoff.reset();
        }

        if let Some(PendingCmd::Update(activity)) = cmd {
            process_update(
                &shared.client_id,
                &mut conn,
                &mut backoff,
                &mut last_sent,
                &activity,
                &shared.shutdown_flag,
            );
        }
    }
}

fn process_update(
    client_id: &str,
    conn: &mut Option<imp::IpcStream>,
    backoff: &mut ReconnectBackoff,
    last_sent: &mut Option<Activity>,
    activity: &Activity,
    shutdown: &AtomicBool,
) {
    process_update_with(
        conn,
        backoff,
        last_sent,
        activity,
        shutdown,
        || imp::try_connect(client_id, shutdown),
        |sock, act| imp::send_activity(sock, act, shutdown),
    );
}

fn process_update_with<S, Connect, SendFn>(
    conn: &mut Option<S>,
    backoff: &mut ReconnectBackoff,
    last_sent: &mut Option<Activity>,
    activity: &Activity,
    shutdown: &AtomicBool,
    connect: Connect,
    send: SendFn,
) where
    Connect: FnOnce() -> std::io::Result<S>,
    SendFn: FnOnce(&mut S, &Activity) -> crate::error::Result<()>,
{
    if shutdown.load(Ordering::Acquire) {
        return;
    }
    if conn.is_some() && last_sent.as_ref() == Some(activity) {
        tracing::trace!("discord rpc: skipping duplicate activity update");
        return;
    }
    let now = Instant::now();
    if conn.is_none() {
        *last_sent = None;
        if !backoff.can_attempt(now) {
            tracing::trace!("discord rpc: skipping connect during backoff window");
            return;
        }
        match connect() {
            Ok(sock) => {
                *conn = Some(sock);
                *last_sent = None;
                backoff.reset();
            }
            Err(err) => {
                // Discord not running or platform unsupported: stay silent and back off.
                tracing::trace!(error = %err, "discord rpc unavailable");
                backoff.record_failure(now);
                return;
            }
        }
    }

    if let Some(sock) = conn.as_mut() {
        match send(sock, activity) {
            Ok(()) => {
                *last_sent = Some(activity.clone());
            }
            Err(err) => {
                // Pipe/socket broke: drop it so the next update reconnects.
                tracing::debug!(error = %err, "discord rpc: dropping connection after failure");
                *conn = None;
                *last_sent = None;
                backoff.reset();
            }
        }
    }
}

#[cfg(any(windows, unix, test))]
mod wire {
    #[cfg(any(unix, test))]
    use super::{Activity, build_activity_payload, build_handshake_payload, encode_frame, opcode};
    #[cfg(any(unix, test))]
    use crate::error::{Result, ServiceError};
    #[cfg(any(unix, test))]
    use std::io::{Read, Write};
    #[cfg(any(unix, test))]
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(any(unix, test))]
    use std::time::{SystemTime, UNIX_EPOCH};

    /// How many `discord-ipc-N` pipe/socket slots to probe (0..9 inclusive).
    pub(super) const PIPE_SLOTS: u32 = 10;
    /// Sanity cap for one inbound frame (Discord never sends near this).
    pub(super) const MAX_FRAME_BYTES: usize = 1024 * 1024;

    #[cfg(any(unix, test))]
    pub(super) fn handshake<S: Read + Write>(sock: &mut S, client_id: &str) -> std::io::Result<()> {
        let payload = build_handshake_payload(client_id);
        sock.write_all(&encode_frame(opcode::HANDSHAKE, &payload))?;
        let (frame_opcode, body) = read_frame(sock)?;
        if frame_opcode == opcode::CLOSE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "discord closed the ipc connection during handshake",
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
    #[cfg(any(unix, test))]
    pub(super) fn send_activity<S: Read + Write>(sock: &mut S, activity: &Activity) -> Result<()> {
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
                "discord closed the ipc connection".to_string(),
            )),
            other => Err(ServiceError::Ipc(format!("unexpected ipc opcode {other}"))),
        }
    }

    #[cfg(any(unix, test))]
    pub(super) fn read_frame<S: Read>(sock: &mut S) -> std::io::Result<(u32, String)> {
        let mut header = [0u8; 8];
        sock.read_exact(&mut header)?;
        let frame_opcode = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
        let len = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes")) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("discord frame too large: {len} bytes"),
            ));
        }
        let mut payload = vec![0u8; len];
        sock.read_exact(&mut payload)?;
        Ok((frame_opcode, String::from_utf8_lossy(&payload).into_owned()))
    }

    /// Collision-resistant-enough nonce without pulling in a uuid dependency.
    #[cfg(any(unix, test))]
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

#[cfg(any(unix, test))]
fn collect_unix_ipc_dirs(
    xdg_runtime_dir: Option<&str>,
    tmpdir: Option<&str>,
    tmp: Option<&str>,
    uid: Option<u32>,
) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    let mut push_runtime_base = |base: PathBuf| {
        push_unique(base.clone());
        push_unique(base.join("app/com.discordapp.Discord"));
        push_unique(base.join("snap.discord"));
    };

    if let Some(xdg) = xdg_runtime_dir.map(str::trim).filter(|s| !s.is_empty()) {
        push_runtime_base(PathBuf::from(xdg));
    }
    if let Some(u) = uid {
        push_runtime_base(PathBuf::from(format!("/run/user/{u}")));
    }
    for env_dir in [tmpdir, tmp] {
        if let Some(val) = env_dir.map(str::trim).filter(|s| !s.is_empty()) {
            push_unique(PathBuf::from(val));
        }
    }
    push_unique(PathBuf::from("/tmp"));
    dirs
}

#[cfg(windows)]
mod imp {
    use super::{
        Activity, build_activity_payload, build_handshake_payload, encode_frame, opcode, wire,
    };
    use crate::error::{Result, ServiceError};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

    const PIPE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
    const PIPE_IO_TIMEOUT: Duration = Duration::from_secs(3);
    const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(25);

    pub(super) struct IpcStream {
        rt: tokio::runtime::Runtime,
        pipe: NamedPipeClient,
    }

    async fn wait_for_shutdown(shutdown: &AtomicBool) {
        while !shutdown.load(Ordering::Acquire) {
            tokio::time::sleep(SHUTDOWN_POLL_INTERVAL).await;
        }
    }

    async fn run_bounded<T, F>(
        timeout: Duration,
        shutdown: &AtomicBool,
        fut: F,
    ) -> std::io::Result<T>
    where
        F: std::future::Future<Output = std::io::Result<T>>,
    {
        if shutdown.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "discord ipc cancelled by shutdown",
            ));
        }
        tokio::select! {
            res = fut => res,
            _ = tokio::time::sleep(timeout) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "discord ipc pipe operation timed out",
            )),
            _ = wait_for_shutdown(shutdown) => Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "discord ipc cancelled by shutdown",
            )),
        }
    }

    async fn async_read_frame<R: AsyncRead + Unpin>(
        sock: &mut R,
    ) -> std::io::Result<(u32, String)> {
        let mut header = [0u8; 8];
        sock.read_exact(&mut header).await?;
        let frame_opcode = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
        let len = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes")) as usize;
        if len > wire::MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("discord frame too large: {len} bytes"),
            ));
        }
        let mut payload = vec![0u8; len];
        sock.read_exact(&mut payload).await?;
        Ok((frame_opcode, String::from_utf8_lossy(&payload).into_owned()))
    }

    async fn async_handshake(sock: &mut NamedPipeClient, client_id: &str) -> std::io::Result<()> {
        let payload = build_handshake_payload(client_id);
        sock.write_all(&encode_frame(opcode::HANDSHAKE, &payload))
            .await?;
        sock.flush().await?;
        let (frame_opcode, body) = async_read_frame(sock).await?;
        if frame_opcode == opcode::CLOSE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "discord closed the ipc connection during handshake",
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

    fn build_current_thread_runtime() -> std::io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    }

    fn try_open_pipe_on_rt(
        rt: &tokio::runtime::Runtime,
        pipe_name: &str,
        client_id: &str,
        timeout: Duration,
        shutdown: &AtomicBool,
    ) -> std::io::Result<NamedPipeClient> {
        if shutdown.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "discord ipc cancelled by shutdown",
            ));
        }
        let mut pipe = rt.block_on(async { ClientOptions::new().open(pipe_name) })?;
        rt.block_on(run_bounded(
            timeout,
            shutdown,
            async_handshake(&mut pipe, client_id),
        ))?;
        Ok(pipe)
    }

    #[cfg(test)]
    pub(super) fn try_connect_pipe(
        pipe_name: &str,
        client_id: &str,
        timeout: Duration,
        shutdown: &AtomicBool,
    ) -> std::io::Result<IpcStream> {
        if shutdown.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "discord ipc cancelled by shutdown",
            ));
        }
        let rt = build_current_thread_runtime()?;
        let pipe = try_open_pipe_on_rt(&rt, pipe_name, client_id, timeout, shutdown)?;
        Ok(IpcStream { rt, pipe })
    }

    pub(super) fn try_connect_candidates<I, S>(
        candidates: I,
        client_id: &str,
        timeout: Duration,
        shutdown: &AtomicBool,
    ) -> std::io::Result<IpcStream>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if shutdown.load(Ordering::Acquire) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "discord ipc cancelled by shutdown",
            ));
        }
        let rt = build_current_thread_runtime()?;
        let mut last_error = None;
        for candidate in candidates {
            if shutdown.load(Ordering::Acquire) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "discord ipc cancelled by shutdown",
                ));
            }
            let pipe_name = candidate.as_ref();
            match try_open_pipe_on_rt(&rt, pipe_name, client_id, timeout, shutdown) {
                Ok(pipe) => return Ok(IpcStream { rt, pipe }),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => return Err(err),
                Err(err) => {
                    // Missing, busy, or unresponsive pipe: fall through to the next slot.
                    tracing::trace!(pipe = %pipe_name, error = %err, "discord rpc pipe unavailable");
                    last_error = Some(err);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "no discord ipc pipe found")
        }))
    }

    /// Connect to a running Discord instance and complete the handshake within
    /// bounded deadlines and cooperative shutdown checks.
    pub(super) fn try_connect(
        client_id: &str,
        shutdown: &AtomicBool,
    ) -> std::io::Result<IpcStream> {
        try_connect_candidates(
            (0..wire::PIPE_SLOTS).map(|slot| format!(r"\\.\pipe\discord-ipc-{slot}")),
            client_id,
            PIPE_HANDSHAKE_TIMEOUT,
            shutdown,
        )
    }

    pub(super) fn send_activity_with_timeout(
        sock: &mut IpcStream,
        activity: &Activity,
        timeout: Duration,
        shutdown: &AtomicBool,
    ) -> Result<()> {
        let payload = build_activity_payload(
            &format!("{:x}", std::process::id()),
            std::process::id(),
            activity,
        );
        let frame = encode_frame(opcode::FRAME, &payload);
        let (frame_opcode, body) = sock.rt.block_on(run_bounded(timeout, shutdown, async {
            sock.pipe.write_all(&frame).await?;
            sock.pipe.flush().await?;
            async_read_frame(&mut sock.pipe).await
        }))?;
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
                "discord closed the ipc connection".to_string(),
            )),
            other => Err(ServiceError::Ipc(format!("unexpected ipc opcode {other}"))),
        }
    }

    pub(super) fn send_activity(
        sock: &mut IpcStream,
        activity: &Activity,
        shutdown: &AtomicBool,
    ) -> Result<()> {
        send_activity_with_timeout(sock, activity, PIPE_IO_TIMEOUT, shutdown)
    }
}

#[cfg(unix)]
mod imp {
    use super::{Activity, collect_unix_ipc_dirs, wire};
    use crate::error::Result;
    use std::os::unix::fs::MetadataExt as _;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    pub(super) type IpcStream = UnixStream;

    const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(3);

    fn unix_ipc_candidate_dirs() -> Vec<PathBuf> {
        let xdg = std::env::var("XDG_RUNTIME_DIR").ok();
        let tmpdir = std::env::var("TMPDIR").ok();
        let tmp = std::env::var("TMP").ok();
        let uid = std::fs::metadata("/proc/self").ok().map(|m| m.uid());
        collect_unix_ipc_dirs(xdg.as_deref(), tmpdir.as_deref(), tmp.as_deref(), uid)
    }

    pub(super) fn try_connect(
        client_id: &str,
        _shutdown: &std::sync::atomic::AtomicBool,
    ) -> std::io::Result<IpcStream> {
        let dirs = unix_ipc_candidate_dirs();
        try_connect_in_dirs(&dirs, client_id)
    }

    pub(super) fn try_connect_in_dirs(
        dirs: &[PathBuf],
        client_id: &str,
    ) -> std::io::Result<IpcStream> {
        let mut last_error = None;
        for dir in dirs {
            for slot in 0..wire::PIPE_SLOTS {
                let path = dir.join(format!("discord-ipc-{slot}"));
                match UnixStream::connect(&path) {
                    Ok(mut sock) => {
                        let _ = sock.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                        let _ = sock.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                        match wire::handshake(&mut sock, client_id) {
                            Ok(()) => return Ok(sock),
                            Err(err) => {
                                tracing::trace!(socket = %path.display(), error = %err, "discord rpc handshake failed");
                                last_error = Some(err);
                            }
                        }
                    }
                    Err(err) => {
                        tracing::trace!(socket = %path.display(), error = %err, "discord rpc socket unavailable");
                        last_error = Some(err);
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "no discord ipc socket found")
        }))
    }

    pub(super) fn send_activity(
        sock: &mut IpcStream,
        activity: &Activity,
        _shutdown: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        wire::send_activity(sock, activity)
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use super::Activity;
    use crate::error::{Result, ServiceError};

    pub(super) type IpcStream = ();

    pub(super) fn try_connect(
        _client_id: &str,
        _shutdown: &std::sync::atomic::AtomicBool,
    ) -> std::io::Result<IpcStream> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "discord rich presence is supported on Windows and Unix only",
        ))
    }

    pub(super) fn send_activity(
        _sock: &mut IpcStream,
        _activity: &Activity,
        _shutdown: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        Err(ServiceError::Ipc(
            "discord rich presence is supported on Windows and Unix only".to_string(),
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
        assert_eq!(
            payload["args"]["activity"]["assets"]["large_image"],
            "yt:cover"
        );
        assert_eq!(payload["args"]["activity"]["assets"]["large_text"], "Album");

        // Omitted fields and snake_case leftovers must not leak through.
        assert!(payload["args"]["activity"].get("small_image").is_none());
        assert!(payload["args"]["activity"].get("start_ms").is_none());
        assert!(payload["args"]["activity"].get("end_ms").is_none());
        assert!(payload["args"]["activity"].get("large_image").is_none());
        assert!(
            payload["args"]["activity"]
                .get("timestamps_start")
                .is_none()
        );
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

    struct MockPipe {
        inbound: std::io::Cursor<Vec<u8>>,
        outbound: Vec<u8>,
    }

    impl MockPipe {
        fn with_reply(opcode: u32, json: &str) -> Self {
            Self {
                inbound: std::io::Cursor::new(encode_frame(opcode, json)),
                outbound: Vec::new(),
            }
        }
    }

    impl std::io::Read for MockPipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.inbound.read(buf)
        }
    }

    impl std::io::Write for MockPipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.outbound.write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn wire_handshake_and_send_activity_frame_parity() {
        let mut pipe = MockPipe::with_reply(opcode::FRAME, r#"{"evt":"READY"}"#);
        wire::handshake(&mut pipe, "app-99").expect("handshake succeeds");
        let mut cursor = std::io::Cursor::new(&pipe.outbound);
        let (op, body) = wire::read_frame(&mut cursor).expect("decode outbound handshake");
        assert_eq!(op, opcode::HANDSHAKE);
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["client_id"], "app-99");
        assert_eq!(parsed["v"], 1);

        let mut act_pipe = MockPipe::with_reply(opcode::FRAME, r#"{"cmd":"SET_ACTIVITY"}"#);
        wire::send_activity(
            &mut act_pipe,
            &Activity {
                details: Some("Song".to_string()),
                state: Some("Artist".to_string()),
                ..Activity::default()
            },
        )
        .expect("send_activity succeeds");
        let mut out_cursor = std::io::Cursor::new(&act_pipe.outbound);
        let (act_op, act_body) =
            wire::read_frame(&mut out_cursor).expect("decode outbound activity");
        assert_eq!(act_op, opcode::FRAME);
        let act_json: Value = serde_json::from_str(&act_body).unwrap();
        assert_eq!(act_json["cmd"], "SET_ACTIVITY");
        assert_eq!(act_json["args"]["activity"]["details"], "Song");

        let mut err_pipe =
            MockPipe::with_reply(opcode::FRAME, r#"{"evt":"ERROR","data":{"message":"bad"}}"#);
        assert!(wire::send_activity(&mut err_pipe, &Activity::default()).is_err());

        let mut close_pipe = MockPipe::with_reply(opcode::CLOSE, "");
        assert!(wire::handshake(&mut close_pipe, "app-99").is_err());

        let mut oversized = Vec::new();
        oversized.extend_from_slice(&opcode::FRAME.to_le_bytes());
        oversized.extend_from_slice(&((wire::MAX_FRAME_BYTES as u32) + 1).to_le_bytes());
        let mut oversize_cursor = std::io::Cursor::new(oversized);
        assert!(wire::read_frame(&mut oversize_cursor).is_err());
    }

    #[test]
    fn collect_unix_ipc_dirs_orders_and_dedups_candidates() {
        use std::path::PathBuf;
        let dirs = collect_unix_ipc_dirs(
            Some("/run/user/1000"),
            Some("/tmp/custom"),
            Some("/tmp"),
            Some(1000),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/run/user/1000"),
                PathBuf::from("/run/user/1000/app/com.discordapp.Discord"),
                PathBuf::from("/run/user/1000/snap.discord"),
                PathBuf::from("/tmp/custom"),
                PathBuf::from("/tmp"),
            ]
        );
    }

    #[test]
    #[cfg(unix)]
    fn unix_domain_socket_handshake_and_activity_round_trip() {
        use std::io::{Read as _, Write as _};
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "rytm-discord-unix-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp socket dir");

        let sock_path = dir.join("discord-ipc-2");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");

        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            let (hs_op, hs_body) = wire::read_frame(&mut conn).expect("read handshake");
            assert_eq!(hs_op, opcode::HANDSHAKE);
            let hs_json: Value = serde_json::from_str(&hs_body).unwrap();
            assert_eq!(hs_json["client_id"], "unix-test-app");
            conn.write_all(&encode_frame(opcode::FRAME, r#"{"evt":"READY"}"#))
                .expect("write ready");

            let (act_op, act_body) = wire::read_frame(&mut conn).expect("read activity");
            assert_eq!(act_op, opcode::FRAME);
            let act_json: Value = serde_json::from_str(&act_body).unwrap();
            assert_eq!(act_json["cmd"], "SET_ACTIVITY");
            assert_eq!(act_json["args"]["activity"]["details"], "Linux Hi-Fi");
            conn.write_all(&encode_frame(opcode::FRAME, r#"{"cmd":"SET_ACTIVITY"}"#))
                .expect("write activity ack");
            // Keep stream open briefly until client reads reply.
            let mut sink = [0u8; 1];
            let _ = conn.read(&mut sink);
        });

        let mut client =
            imp::try_connect_in_dirs(std::slice::from_ref(&dir), "unix-test-app").expect("connect");
        let shutdown = AtomicBool::new(false);
        imp::send_activity(
            &mut client,
            &Activity {
                details: Some("Linux Hi-Fi".to_string()),
                ..Activity::default()
            },
            &shutdown,
        )
        .expect("send activity");
        drop(client);
        server.join().expect("server thread");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_pipe_bounds_unresponsive_server_and_respects_shutdown() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::net::windows::named_pipe::ServerOptions;

        let rt = tokio::runtime::Runtime::new().unwrap();

        // 1. Silent server -> handshake times out instead of hanging forever.
        let silent_pipe = format!(r"\\.\pipe\rytm-discord-silent-{}", std::process::id());
        let silent_name = silent_pipe.clone();
        let (silent_ready_tx, silent_ready_rx) = tokio::sync::oneshot::channel::<()>();
        let silent_server = rt.spawn(async move {
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&silent_name)
                .unwrap();
            let _ = silent_ready_tx.send(());
            server.connect().await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
        });
        rt.block_on(silent_ready_rx).unwrap();

        let silent_handle = std::thread::spawn(move || {
            let shutdown = AtomicBool::new(false);
            imp::try_connect_pipe(
                &silent_pipe,
                "win-test",
                Duration::from_millis(80),
                &shutdown,
            )
        });
        let silent_res = silent_handle.join().unwrap();
        assert_eq!(
            silent_res.err().map(|e| e.kind()),
            Some(std::io::ErrorKind::TimedOut)
        );
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), silent_server)
                .await
                .unwrap()
                .unwrap();
        });

        // 2. Cooperative shutdown aborts a blocked pipe wait promptly.
        let cancel_pipe = format!(r"\\.\pipe\rytm-discord-cancel-{}", std::process::id());
        let cancel_name = cancel_pipe.clone();
        let (cancel_ready_tx, cancel_ready_rx) = tokio::sync::oneshot::channel::<()>();
        let (cancel_connected_tx, cancel_connected_rx) = tokio::sync::oneshot::channel::<()>();
        let (cancel_release_tx, cancel_release_rx) = tokio::sync::oneshot::channel::<()>();
        let cancel_server = rt.spawn(async move {
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&cancel_name)
                .unwrap();
            let _ = cancel_ready_tx.send(());
            server.connect().await.unwrap();
            let _ = cancel_connected_tx.send(());
            let _ = cancel_release_rx.await;
        });
        rt.block_on(cancel_ready_rx).unwrap();

        let shutdown = Arc::new(AtomicBool::new(false));
        let cancel_shutdown = Arc::clone(&shutdown);
        let cancel_handle = std::thread::spawn(move || {
            imp::try_connect_pipe(
                &cancel_pipe,
                "win-test",
                Duration::from_secs(5),
                &cancel_shutdown,
            )
        });
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), cancel_connected_rx)
                .await
                .unwrap()
                .unwrap();
        });
        shutdown.store(true, Ordering::Release);
        let cancel_res = cancel_handle.join().unwrap();
        assert_eq!(
            cancel_res.err().map(|e| e.kind()),
            Some(std::io::ErrorKind::Interrupted)
        );
        let _ = cancel_release_tx.send(());
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), cancel_server)
                .await
                .unwrap()
                .unwrap();
        });

        // 3. Responsive server round-trips handshake + SET_ACTIVITY.
        let ok_pipe = format!(r"\\.\pipe\rytm-discord-ok-{}", std::process::id());
        let ok_name = ok_pipe.clone();
        let (ok_ready_tx, ok_ready_rx) = tokio::sync::oneshot::channel::<()>();
        let ok_server = rt.spawn(async move {
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&ok_name)
                .unwrap();
            let _ = ok_ready_tx.send(());
            server.connect().await.unwrap();

            let mut hdr = [0u8; 8];
            server.read_exact(&mut hdr).await.unwrap();
            let len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            server.read_exact(&mut body).await.unwrap();
            server
                .write_all(&encode_frame(opcode::FRAME, r#"{"evt":"READY"}"#))
                .await
                .unwrap();
            server.flush().await.unwrap();

            server.read_exact(&mut hdr).await.unwrap();
            let act_len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut act_body = vec![0u8; act_len];
            server.read_exact(&mut act_body).await.unwrap();
            server
                .write_all(&encode_frame(opcode::FRAME, r#"{"cmd":"SET_ACTIVITY"}"#))
                .await
                .unwrap();
            server.flush().await.unwrap();
        });
        rt.block_on(ok_ready_rx).unwrap();

        let ok_handle = std::thread::spawn(move || {
            let shutdown = AtomicBool::new(false);
            let mut stream =
                imp::try_connect_pipe(&ok_pipe, "win-test", Duration::from_secs(2), &shutdown)
                    .unwrap();
            imp::send_activity_with_timeout(
                &mut stream,
                &Activity {
                    details: Some("Windows Hi-Fi".to_string()),
                    ..Activity::default()
                },
                Duration::from_secs(2),
                &shutdown,
            )
            .unwrap();
        });
        ok_handle.join().unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), ok_server)
                .await
                .unwrap()
                .unwrap();
        });
    }

    #[test]
    fn suppresses_duplicate_activities_and_resets_on_disconnect_or_error() {
        use crate::error::ServiceError;

        let mut conn: Option<u32> = None;
        let mut backoff = ReconnectBackoff::new();
        let mut last_sent: Option<Activity> = None;
        let shutdown = AtomicBool::new(false);
        let mut connects = 0usize;
        let mut sends = 0usize;

        let act_a = Activity {
            details: Some("Track A".to_string()),
            state: Some("Artist A".to_string()),
            ..Activity::default()
        };
        let act_b = Activity {
            details: Some("Track B".to_string()),
            state: Some("Artist B".to_string()),
            ..Activity::default()
        };

        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_a,
            &shutdown,
            || {
                connects += 1;
                Ok(1u32)
            },
            |_, _| {
                sends += 1;
                Ok(())
            },
        );
        assert_eq!(connects, 1);
        assert_eq!(sends, 1);
        assert_eq!(last_sent.as_ref(), Some(&act_a));

        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_a,
            &shutdown,
            || {
                connects += 1;
                Ok(99u32)
            },
            |_, _| {
                sends += 1;
                Ok(())
            },
        );
        assert_eq!(connects, 1);
        assert_eq!(sends, 1);

        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_b,
            &shutdown,
            || {
                connects += 1;
                Ok(99u32)
            },
            |_, _| {
                sends += 1;
                Ok(())
            },
        );
        assert_eq!(connects, 1);
        assert_eq!(sends, 2);
        assert_eq!(last_sent.as_ref(), Some(&act_b));

        conn = None;
        last_sent = None;
        backoff.reset();
        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_b,
            &shutdown,
            || {
                connects += 1;
                Ok(2u32)
            },
            |_, _| {
                sends += 1;
                Ok(())
            },
        );
        assert_eq!(connects, 2);
        assert_eq!(sends, 3);

        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_a,
            &shutdown,
            || {
                connects += 1;
                Ok(99u32)
            },
            |_, _| {
                sends += 1;
                Err(ServiceError::Ipc("broken pipe".to_string()))
            },
        );
        assert!(conn.is_none());
        assert!(last_sent.is_none());
        assert_eq!(connects, 2);
        assert_eq!(sends, 4);

        process_update_with(
            &mut conn,
            &mut backoff,
            &mut last_sent,
            &act_a,
            &shutdown,
            || {
                connects += 1;
                Ok(3u32)
            },
            |_, _| {
                sends += 1;
                Ok(())
            },
        );
        assert_eq!(connects, 3);
        assert_eq!(sends, 5);
        assert_eq!(last_sent.as_ref(), Some(&act_a));
    }

    #[cfg(windows)]
    #[test]
    fn windows_try_connect_candidates_reuses_single_runtime_across_failed_slots() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::net::windows::named_pipe::ServerOptions;

        let rt = tokio::runtime::Runtime::new().unwrap();
        let pid = std::process::id();
        let missing_pipe = format!(r"\\.\pipe\rytm-discord-missing-{pid}");
        let closed_pipe = format!(r"\\.\pipe\rytm-discord-closed-{pid}");
        let valid_pipe = format!(r"\\.\pipe\rytm-discord-valid-{pid}");

        let closed_name = closed_pipe.clone();
        let (closed_ready_tx, closed_ready_rx) = tokio::sync::oneshot::channel::<()>();
        let closed_server = rt.spawn(async move {
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&closed_name)
                .unwrap();
            let _ = closed_ready_tx.send(());
            server.connect().await.unwrap();
            let mut hdr = [0u8; 8];
            server.read_exact(&mut hdr).await.unwrap();
            let len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            server.read_exact(&mut body).await.unwrap();
            server
                .write_all(&encode_frame(opcode::CLOSE, ""))
                .await
                .unwrap();
            server.flush().await.unwrap();
        });
        rt.block_on(closed_ready_rx).unwrap();

        let valid_name = valid_pipe.clone();
        let (valid_ready_tx, valid_ready_rx) = tokio::sync::oneshot::channel::<()>();
        let valid_server = rt.spawn(async move {
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&valid_name)
                .unwrap();
            let _ = valid_ready_tx.send(());
            server.connect().await.unwrap();

            let mut hdr = [0u8; 8];
            server.read_exact(&mut hdr).await.unwrap();
            let len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            server.read_exact(&mut body).await.unwrap();
            server
                .write_all(&encode_frame(opcode::FRAME, r#"{"evt":"READY"}"#))
                .await
                .unwrap();
            server.flush().await.unwrap();

            server.read_exact(&mut hdr).await.unwrap();
            let act_len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut act_body = vec![0u8; act_len];
            server.read_exact(&mut act_body).await.unwrap();
            server
                .write_all(&encode_frame(opcode::FRAME, r#"{"cmd":"SET_ACTIVITY"}"#))
                .await
                .unwrap();
            server.flush().await.unwrap();
        });
        rt.block_on(valid_ready_rx).unwrap();

        let client_handle = std::thread::spawn(move || {
            let shutdown = AtomicBool::new(false);
            let candidates = [missing_pipe, closed_pipe, valid_pipe];
            let mut stream = imp::try_connect_candidates(
                &candidates,
                "win-multi-slot",
                Duration::from_secs(2),
                &shutdown,
            )
            .unwrap();
            imp::send_activity_with_timeout(
                &mut stream,
                &Activity {
                    details: Some("Reused Runtime".to_string()),
                    ..Activity::default()
                },
                Duration::from_secs(2),
                &shutdown,
            )
            .unwrap();
        });
        client_handle.join().unwrap();

        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), closed_server)
                .await
                .unwrap()
                .unwrap();
            tokio::time::timeout(Duration::from_secs(3), valid_server)
                .await
                .unwrap()
                .unwrap();
        });
    }
}
