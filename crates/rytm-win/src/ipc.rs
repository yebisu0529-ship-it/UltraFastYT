//! Single-instance discovery and command forwarding.
//!
//! A running KODAMA instance publishes itself by writing an
//! [`InstanceInfo`] to `<data_dir>/instance.json`; a second invocation (the
//! `ryt` CLI, or a freshly launched `rytm`) reads it and forwards CLI
//! actions instead of starting a second player.
//!
//! # Wire contract (implemented by `rytm-server`)
//!
//! ```text
//! POST http://127.0.0.1:{port}/cli
//! Content-Type: application/json
//!
//! { "token": "<shared secret>", "command": { "cmd": "play" } }
//!
//! → 200 { "ok": true, "message": "playing" }
//! ```
//!
//! The `token` is the shared secret minted by the running instance and
//! stored next to the port; the server must reject mismatched tokens.
//! Commands use a serde-internally-tagged representation, e.g.
//! `{"cmd":"play"}`, `{"cmd":"next"}`, `{"cmd":"switch_axis","axis":"youtube"}`,
//! `{"cmd":"yt","query":"yorushika"}`, `{"cmd":"status"}`.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use rytm_core::AppAxis;

use crate::error::{WinError, WinResult};

/// Held by the primary running KODAMA instance so concurrent launches wait and
/// forward commands cleanly without racing startup.
#[derive(Debug)]
pub struct InstanceGuard {
    #[cfg(windows)]
    mutex_handle: isize,
    #[cfg(not(windows))]
    _lock_file: std::fs::File,
}

impl InstanceGuard {
    /// Claims the per-`data_dir` single-instance lock. Returns `Ok(Some(guard))`
    /// if this process owns the lock, or `Ok(None)` if another process already
    /// holds it.
    pub fn claim(data_dir: &Path) -> WinResult<Option<Self>> {
        crate::dpapi::ensure_private_dir(data_dir)?;
        let canonical = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());

        #[cfg(windows)]
        {
            use sha2::{Digest as _, Sha256};
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
            use windows::Win32::System::Threading::CreateMutexW;

            let digest = Sha256::digest(canonical.to_string_lossy().as_bytes());
            let mut prefix = String::with_capacity(16);
            for byte in &digest[..8] {
                use std::fmt::Write as _;
                let _ = write!(prefix, "{byte:02x}");
            }
            let name = format!("Local\\UltraFastYT-{prefix}");
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) }
                .map_err(|e| WinError::Ipc(format!("CreateMutexW failed: {e}")))?;
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Ok(None);
            }
            Ok(Some(Self {
                mutex_handle: handle.0 as isize,
            }))
        }

        #[cfg(not(windows))]
        {
            let lock_path = canonical.join("instance.lock");
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true).write(true).create(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.mode(0o600);
            }
            let file = opts.open(&lock_path)?;
            match file.try_lock() {
                Ok(()) => Ok(Some(Self { _lock_file: file })),
                Err(std::fs::TryLockError::WouldBlock) => Ok(None),
                Err(std::fs::TryLockError::Error(err)) => Err(WinError::Io(err)),
            }
        }
    }
}

#[cfg(windows)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if self.mutex_handle != 0 {
            let handle = windows::Win32::Foundation::HANDLE(self.mutex_handle as *mut _);
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
            self.mutex_handle = 0;
        }
    }
}

/// Hard cap on `<data_dir>/instance.json` before parsing into memory.
const MAX_INSTANCE_INFO_BYTES: u64 = 16 * 1024;
/// Hard cap on the `/cli` JSON reply body before parsing.
const MAX_INSTANCE_REPLY_BYTES: usize = 64 * 1024;
/// Tight connect timeout for loopback IPC so unreachable ports fail fast.
const IPC_CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
/// Overall request timeout for a forwarded `/cli` command.
const IPC_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

static INSTANCE_PART_SEQ: AtomicU64 = AtomicU64::new(0);

/// Returns `true` when `pid` still refers to a live OS process.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(
                dw_desired_access: u32,
                b_inherit_handle: i32,
                dw_process_id: u32,
            ) -> *mut core::ffi::c_void;
            fn GetExitCodeProcess(
                h_process: *mut core::ffi::c_void,
                lp_exit_code: *mut u32,
            ) -> i32;
            fn CloseHandle(h_object: *mut core::ffi::c_void) -> i32;
        }
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const ERROR_ACCESS_DENIED: i32 = 5;
        const STILL_ACTIVE: u32 = 259;

        // SAFETY: Win32 process handle query with null/error checks and guaranteed CloseHandle.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
            }
            let mut exit_code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut exit_code);
            let _ = CloseHandle(handle);
            ok != 0 && exit_code == STILL_ACTIVE
        }
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const EPERM: i32 = 1;
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        // Signal zero checks existence and permission without delivering a signal.
        (unsafe { kill(pid, 0) == 0 })
            || std::io::Error::last_os_error().raw_os_error() == Some(EPERM)
    }
    #[cfg(not(any(windows, unix)))]
    {
        true
    }
}

/// Identity of a running KODAMA instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceInfo {
    /// TCP port of the instance's local server (127.0.0.1 only).
    pub port: u16,
    /// Shared secret the instance expects on every forwarded command.
    pub token: String,
    /// Process id of the instance (diagnostics / stale-file detection).
    pub pid: u32,
}

/// CLI actions forwardable to a running instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum InstanceCommand {
    /// Start playback.
    Play,
    /// Pause playback.
    Pause,
    /// Toggle play/pause.
    Toggle,
    /// Next track.
    Next,
    /// Previous track.
    Prev,
    /// Ask for the current playback status.
    Status,
    /// Show the main window.
    Show,
    /// Hide the main window (keeps audio running).
    Hide,
    /// Switch the active axis.
    SwitchAxis {
        /// Target axis (`music` or `youtube`).
        axis: AppAxis,
    },
    /// Jump to the YouTube axis, optionally with a search query.
    Yt {
        /// Optional search text.
        query: Option<String>,
    },
    /// Ask the instance to exit.
    Quit,
}

/// Reply from a running instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct InstanceReply {
    /// Whether the command was accepted.
    pub ok: bool,
    /// Human-readable outcome.
    pub message: String,
}

/// Request body for the `/cli` endpoint.
#[derive(Debug, Serialize)]
struct CliRequest<'a> {
    token: &'a str,
    command: &'a InstanceCommand,
}

/// The app's default data directory (`%APPDATA%\rytm` on Windows).
///
/// Falls back to a `rytm-data` scratch dir under the system temp dir when
/// the OS provides no standard data dir.
pub fn default_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("rytm-data"))
        .join("rytm")
}

/// Path of the instance descriptor inside `data_dir`.
pub fn instance_info_path(data_dir: &Path) -> PathBuf {
    data_dir.join("instance.json")
}

/// Atomically writes the instance descriptor via a sibling `.part` file +
/// rename: the directory is created if missing, the payload is flushed to
/// disk, and any write or rename failure cleans up the staging `.part` file.
pub fn write_instance_info(data_dir: &Path, info: &InstanceInfo) -> WinResult<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = instance_info_path(data_dir);
    let seq = INSTANCE_PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let part = data_dir.join(format!("instance.json.{}.{seq}.part", std::process::id()));
    let json = serde_json::to_string_pretty(info)?;
    let write_res = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        let mut file = {
            use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
            let f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&part)?;
            std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o600))?;
            f
        };
        #[cfg(not(unix))]
        let mut file = std::fs::File::create(&part)?;
        file.write_all(json.as_bytes())?;
        file.write_all(b"\n")?;
        let _ = file.sync_all();
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&part);
        return Err(WinError::Io(err));
    }
    if let Err(err) = std::fs::rename(&part, &path) {
        let _ = std::fs::remove_file(&part);
        return Err(WinError::Io(err));
    }
    tracing::debug!(path = %path.display(), pid = info.pid, "instance descriptor written");
    Ok(())
}

/// Reads the instance descriptor; `Ok(None)` when it simply does not exist.
/// Files larger than 16 KiB are rejected before parsing.
pub fn read_instance_info(data_dir: &Path) -> WinResult<Option<InstanceInfo>> {
    let path = instance_info_path(data_dir);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(WinError::Io(e)),
    };
    let meta = file.metadata()?;
    if meta.len() > MAX_INSTANCE_INFO_BYTES {
        return Err(WinError::Ipc(format!(
            "instance.json exceeds maximum size of {MAX_INSTANCE_INFO_BYTES} bytes"
        )));
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_INSTANCE_INFO_BYTES as usize));
    file.take(MAX_INSTANCE_INFO_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_INSTANCE_INFO_BYTES {
        return Err(WinError::Ipc(format!(
            "instance.json exceeds maximum size of {MAX_INSTANCE_INFO_BYTES} bytes"
        )));
    }
    Ok(Some(serde_json::from_slice(&buf)?))
}

/// Removes the instance descriptor (clean shutdown); missing is fine.
pub fn clear_instance_info(data_dir: &Path) -> WinResult<()> {
    let path = instance_info_path(data_dir);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(WinError::Io(e)),
    }
}

/// Forwards one CLI action to an already running instance.
///
/// Errors map to:
/// * [`WinError::Http`] for genuine transport failures,
/// * [`WinError::Ipc`] when no instance is reachable (connect refused /
///   timeout / missing descriptor), so callers can fall back to a cold start.
///
/// The three-second timeout doubles as a cheap liveness check for a stale
/// `instance.json` left behind by a crashed process.
pub async fn send_instance_command(
    port: u16,
    token: &str,
    command: &InstanceCommand,
) -> WinResult<InstanceReply> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(IPC_CONNECT_TIMEOUT)
        .timeout(IPC_REQUEST_TIMEOUT)
        .build()?;
    let request = CliRequest { token, command };
    let mut response = client
        .post(format!("http://127.0.0.1:{port}/cli"))
        .json(&request)
        .send()
        .await?
        .error_for_status()?;
    if let Some(len) = response.content_length() {
        if len > MAX_INSTANCE_REPLY_BYTES as u64 {
            return Err(WinError::Ipc(format!(
                "instance reply exceeds maximum size of {MAX_INSTANCE_REPLY_BYTES} bytes"
            )));
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len().saturating_add(chunk.len()) > MAX_INSTANCE_REPLY_BYTES {
            return Err(WinError::Ipc(format!(
                "instance reply exceeds maximum size of {MAX_INSTANCE_REPLY_BYTES} bytes"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice::<InstanceReply>(&body)?)
}

/// Convenience: reads `<data_dir>/instance.json` and forwards `command` to
/// that instance, translating "nothing there / nothing listening" into a
/// friendly [`WinError::Ipc`].
pub async fn forward_command(
    data_dir: &Path,
    command: &InstanceCommand,
) -> WinResult<InstanceReply> {
    let Some(info) = read_instance_info(data_dir)? else {
        return Err(WinError::Ipc(
            "no running instance found (instance.json missing)".into(),
        ));
    };
    if info.pid != 0 && !is_process_alive(info.pid) {
        let _ = clear_instance_info(data_dir);
        return Err(WinError::Ipc(format!(
            "instance pid {} is no longer running",
            info.pid
        )));
    }
    match send_instance_command(info.port, &info.token, command).await {
        Ok(reply) => Ok(reply),
        Err(WinError::Http(e)) if e.is_connect() || e.is_timeout() => {
            Err(WinError::Ipc(format!(
                "instance on port {} (pid {}) is not reachable: {e}",
                info.port, info.pid
            )))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_info_round_trips() {
        let info = InstanceInfo {
            port: 49152,
            token: "tok-α-123".to_string(),
            pid: 4242,
        };
        let json = serde_json::to_string(&info).expect("serialize");
        assert!(json.contains("\"port\":49152"));
        assert!(json.contains("\"pid\":4242"));
        let back: InstanceInfo = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, info);
    }

    #[test]
    fn commands_serialize_as_tagged_json() {
        let json = serde_json::to_value(InstanceCommand::Play).unwrap();
        assert_eq!(json, serde_json::json!({ "cmd": "play" }));

        let json = serde_json::to_value(InstanceCommand::SwitchAxis {
            axis: AppAxis::YouTube,
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "cmd": "switch_axis", "axis": "youtube" })
        );

        let json = serde_json::to_value(InstanceCommand::Yt {
            query: Some("ずっと真夜中でいいのに".to_string()),
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "cmd": "yt", "query": "ずっと真夜中でいいのに" })
        );

        let back: InstanceCommand = serde_json::from_value(json).unwrap();
        assert_eq!(
            back,
            InstanceCommand::Yt {
                query: Some("ずっと真夜中でいいのに".to_string())
            }
        );
    }

    #[test]
    fn instance_descriptor_persists() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-ipc-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let info = InstanceInfo {
            port: 51000,
            token: "secret-token".to_string(),
            pid: std::process::id(),
        };
        write_instance_info(&dir, &info).expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(instance_info_path(&dir))
                .expect("instance.json metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "instance.json must enforce 0o600 permissions");
        }
        let back = read_instance_info(&dir)
            .expect("read")
            .expect("descriptor present");
        assert_eq!(back, info);

        // Missing directory → None, not an error.
        let missing = dir.join("nope");
        assert!(read_instance_info(&missing).expect("read").is_none());

        clear_instance_info(&dir).expect("clear");
        assert!(read_instance_info(&dir).expect("read").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_data_dir_is_namespaced() {
        let dir = default_data_dir();
        assert!(dir.ends_with("rytm"), "data dir must end in 'rytm': {dir:?}");
        assert_eq!(instance_info_path(&dir).file_name(), Some("instance.json".as_ref()));
    }

    #[test]
    fn oversized_instance_info_is_rejected() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-ipc-oversize-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let oversized = vec![b' '; (MAX_INSTANCE_INFO_BYTES as usize) + 1];
        std::fs::write(instance_info_path(&dir), &oversized).expect("write oversized file");

        let err = read_instance_info(&dir).expect_err("oversized instance.json must be rejected");
        assert!(matches!(err, WinError::Ipc(_)), "unexpected error: {err:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn process_liveness_distinguishes_self_and_dead_pid() {
        assert!(is_process_alive(std::process::id()));
        assert!(!is_process_alive(0));
        #[cfg(any(windows, unix))]
        assert!(!is_process_alive(u32::MAX - 1));
    }

    #[test]
    #[cfg(any(windows, unix))]
    fn forward_command_clears_stale_dead_pid_without_tcp_stall() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-ipc-stale-pid-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
        let dead_port = listener.local_addr().expect("local addr").port();
        drop(listener);

        let dead_pid = u32::MAX - 1;
        assert!(!is_process_alive(dead_pid));

        let info = InstanceInfo {
            port: dead_port,
            token: "stale-token".to_string(),
            pid: dead_pid,
        };
        write_instance_info(&dir, &info).expect("write stale instance");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");
        let started = std::time::Instant::now();
        let res = rt.block_on(forward_command(&dir, &InstanceCommand::Show));
        let elapsed = started.elapsed();

        assert!(
            matches!(res, Err(WinError::Ipc(_))),
            "expected WinError::Ipc for dead pid, got {res:?}"
        );
        // Windows retries a dead port for about two seconds.
        assert!(
            elapsed < Duration::from_millis(1500),
            "stale dead-pid forward took too long: {elapsed:?}"
        );
        assert!(
            read_instance_info(&dir).expect("read after cleanup").is_none(),
            "stale instance.json must be removed"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn instance_guard_excludes_second_claim_until_dropped() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-instance-guard-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let first = InstanceGuard::claim(&dir)
            .expect("first claim succeeds")
            .expect("first caller owns lock");
        let second = InstanceGuard::claim(&dir).expect("second claim returns Ok");
        assert!(second.is_none(), "second concurrent claim must return None");

        drop(first);
        let third = InstanceGuard::claim(&dir)
            .expect("third claim succeeds after drop")
            .expect("lock available once first guard drops");
        drop(third);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
