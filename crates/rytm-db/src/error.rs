//! Errors for the library database and the audio cache manager.

use thiserror::Error;

/// Convenient alias used across the crate.
pub type Result<T> = std::result::Result<T, DbError>;

#[derive(Debug, Error)]
pub enum DbError {
    /// SQLite statement or connection failure.
    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),

    /// JSON (de)serialization failure for a stored payload.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// Local filesystem failure (cache directory, atomic rename).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// The requested playlist does not exist.
    #[error("playlist {0} not found")]
    PlaylistNotFound(String),

    /// The playlist no longer has the named song at the named place.
    #[error("playlist {0} changed in the meantime")]
    PlaylistChanged(String),

    /// A stored `source` value could not be interpreted.
    #[error("unknown media source in database: {0}")]
    UnknownSource(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_the_failing_playlist() {
        assert_eq!(
            DbError::PlaylistNotFound("p1".to_string()).to_string(),
            "playlist p1 not found"
        );
    }

    #[test]
    fn json_failures_convert_and_format() {
        let parse_error = serde_json::from_str::<rytm_core::Track>("not json").unwrap_err();
        assert!(DbError::from(parse_error).to_string().starts_with("json error"));
    }
}
