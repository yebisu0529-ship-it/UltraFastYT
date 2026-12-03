//! Error type shared by the external-service clients in [`crate`].

use thiserror::Error;

/// Errors surfaced by the pure-Rust service clients (LRCLIB lyrics,
/// SponsorBlock segments, Discord Rich Presence).
///
/// Service outages are part of normal life for this crate: "not found" is
/// modelled as an empty result, not an error. [`ServiceError`] is reserved
/// for genuine transport/protocol failures.
#[derive(Debug, Error)]
pub enum ServiceError {
    /// Underlying HTTP transport failed (DNS, connect, timeout, body read).
    #[error("http request failed: {0}")]
    Http(#[from] reqwest::Error),

    /// A response body could not be decoded as the expected JSON shape.
    #[error("failed to decode service response: {0}")]
    Json(#[from] serde_json::Error),

    /// The service answered with an unexpected non-2xx status.
    #[error("service responded with status {status}: {body}")]
    Status {
        status: u16,
        body: String,
    },

    /// The Discord IPC pipe misbehaved. Callers treat this as best-effort:
    /// the client resets its connection and keeps no-oping.
    #[error("discord ipc failure: {0}")]
    Ipc(String),

    /// Local I/O failure (named-pipe open/read/write on Windows).
    #[error("local i/o failure: {0}")]
    Io(#[from] std::io::Error),
}

/// Convenience alias for results produced by the service clients.
pub type Result<T> = std::result::Result<T, ServiceError>;
