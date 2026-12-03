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

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use rytm_core::AppAxis;

use crate::error::{WinError, WinResult};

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

/// Atomically-enough write of the instance descriptor: the directory is
/// created if missing and the payload is flushed to disk before returning.
pub fn write_instance_info(data_dir: &Path, info: &InstanceInfo) -> WinResult<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = instance_info_path(data_dir);
    let json = serde_json::to_string_pretty(info)?;
    let mut file = std::fs::File::create(&path)?;
    file.write_all(json.as_bytes())?;
    file.write_all(b"\n")?;
    let _ = file.sync_all();
    tracing::debug!(path = %path.display(), pid = info.pid, "instance descriptor written");
    Ok(())
}

/// Reads the instance descriptor; `Ok(None)` when it simply does not exist.
pub fn read_instance_info(data_dir: &Path) -> WinResult<Option<InstanceInfo>> {
    let path = instance_info_path(data_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(WinError::Io(e)),
    }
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
        .timeout(Duration::from_secs(3))
        .build()?;
    let request = CliRequest { token, command };
    let response = client
        .post(format!("http://127.0.0.1:{port}/cli"))
        .json(&request)
        .send()
        .await?
        .error_for_status()?;
    Ok(response.json::<InstanceReply>().await?)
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
}
