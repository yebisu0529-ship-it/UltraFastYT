//! Errors for the InnerTube client and the stream resolver.

use thiserror::Error;

/// Convenient alias used across the crate.
pub type Result<T> = std::result::Result<T, InnerTubeError>;

#[derive(Debug, Error)]
pub enum InnerTubeError {
    /// HTTP transport failure (DNS, connection, timeout, decode).
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    /// Upstream answered with a non-success HTTP status.
    #[error("upstream responded with HTTP {0}")]
    HttpStatus(u16),

    /// The URL or identifier is empty or structurally invalid.
    #[error("invalid or unsupported URL: {0}")]
    InvalidUrl(String),

    /// JSON decoding failure.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Local I/O failure (usually spawning yt-dlp).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// No usable yt-dlp executable was discovered.
    #[error("yt-dlp executable not found ({0})")]
    YtDlpNotFound(String),

    /// yt-dlp ran but exited with a failure.
    #[error("yt-dlp exited with {code:?}: {stderr}")]
    YtDlpFailed { code: Option<i32>, stderr: String },

    /// A background operation exceeded its deadline.
    #[error("operation timed out: {0}")]
    TimedOut(String),

    /// A required optional integration was not configured.
    #[error("{0} is not configured")]
    NotConfigured(String),

    /// Every tier failed to produce a playable stream.
    #[error("no playable stream found for {0}")]
    NoStream(String),

    /// YouTube wants this connection to sign in and show that it is no bot. That says nothing
    /// about the media, and every further question makes it last longer.
    #[error("YouTube asks this connection to show that it is not a bot")]
    BotCheck,

    /// The page answered without content: a wrong or removed id.
    #[error("{0} was not found")]
    NotFound(String),
    /// YouTube did not answer on any tier.
    #[error("YouTube could not be reached: {0}")]
    Unreachable(String),
}

/// Standard prefix rendered by [`InnerTubeError::NoStream`]'s `Display`.
const NO_STREAM_PREFIX: &str = "no playable stream found for ";

impl InnerTubeError {
    /// True when no usable answer came back: the connection is down, or YouTube
    /// is too busy. Such a failure says nothing about the media itself.
    pub fn is_unreachable(&self) -> bool {
        match self {
            Self::Network(error) => !error.is_decode() && !error.is_builder(),
            Self::HttpStatus(status) => matches!(status, 408 | 429 | 500..),
            Self::Unreachable(_) | Self::TimedOut(_) => true,
            _ => false,
        }
    }

    /// Wrap `detail` in a [`InnerTubeError::NoStream`] exactly once.
    ///
    /// A detail that already starts with the rendered `NoStream` prefix
    /// (e.g. a message formatted from an existing [`InnerTubeError::NoStream`]
    /// via its `Display`) is kept as-is — the final message is the detail
    /// itself, without a second `"no playable stream found for "` wrap.
    /// Otherwise the raw detail is stored and the prefix is added exactly
    /// once by the variant's `Display`.
    pub fn no_stream(detail: impl Into<String>) -> Self {
        let detail = detail.into();
        match detail.strip_prefix(NO_STREAM_PREFIX) {
            // Already carries the prefix: unwrap it so `Display` re-adds it
            // once instead of nesting it.
            Some(rest) => Self::NoStream(rest.to_string()),
            None => Self::NoStream(detail),
        }
    }
}
