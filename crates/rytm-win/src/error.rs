//! Unified error type for KODAMA's OS-integration layer (`rytm-win`).

use thiserror::Error;

/// Errors surfaced by `rytm-win`'s OS integrations.
#[derive(Debug, Error)]
pub enum WinError {
    /// Tray icon creation or update failed.
    #[error("tray icon error: {0}")]
    Tray(String),

    /// System Media Transport Controls (souvlaki) setup or update failed.
    #[error("media controls (SMTC) error: {0}")]
    Smtc(String),

    /// The global-hotkey subsystem failed in a way that cannot be recovered.
    ///
    /// A *single* binding owned by another application is not fatal — the
    /// hotkey controller logs a warning and keeps the remaining bindings
    /// (see [`crate::hotkeys`]).
    #[error("global hotkey error: {0}")]
    Hotkey(String),

    /// DWM window-attribute calls failed entirely (no usable DWM).
    #[error("DWM window attribute error: {0}")]
    Dwm(String),

    /// Querying the current process' memory failed.
    #[error("process memory query failed: {0}")]
    Memory(String),

    /// Single-instance IPC problem that is not a transport error:
    /// missing/corrupt `instance.json` or an unreachable instance.
    #[error("single-instance IPC error: {0}")]
    Ipc(String),

    /// HTTP transport error while talking to a running instance.
    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    /// Serialization / deserialization failure.
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    /// Filesystem error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Convenience alias used throughout `rytm-win`.
pub type WinResult<T> = Result<T, WinError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_include_context() {
        let e = WinError::Tray("boom".to_string());
        assert_eq!(e.to_string(), "tray icon error: boom");

        let e = WinError::from(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "gone",
        ));
        assert!(e.to_string().contains("gone"));
    }
}
