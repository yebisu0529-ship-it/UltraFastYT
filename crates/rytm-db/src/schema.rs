//! Idempotent SQLite schema migration and connection tuning.

use std::time::Duration;

use rusqlite::Connection;

use crate::error::Result;

/// Schema generation recorded in `PRAGMA user_version` after a successful migration.
pub const SCHEMA_VERSION: i64 = 2;

/// Every table and index, created only when missing so re-opening is a no-op.
const MIGRATION_SQL: &str = "
CREATE TABLE IF NOT EXISTS liked_tracks (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL,
    artist        TEXT NOT NULL,
    artist_id     TEXT,
    album         TEXT,
    album_id      TEXT,
    duration_ms   INTEGER NOT NULL,
    thumbnail_url TEXT NOT NULL,
    is_explicit   INTEGER NOT NULL DEFAULT 0,
    source        TEXT NOT NULL,
    liked_at      TEXT NOT NULL,
    local_path    TEXT
);

CREATE TABLE IF NOT EXISTS playlists (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT,
    cover_url   TEXT,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_tracks (
    playlist_id TEXT NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    track_json  TEXT NOT NULL,
    PRIMARY KEY (playlist_id, position)
);

CREATE TABLE IF NOT EXISTS play_history (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id   TEXT NOT NULL,
    track_json TEXT NOT NULL,
    played_at  TEXT NOT NULL,
    listen_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS lyrics_cache (
    track_id    TEXT PRIMARY KEY,
    bundle_json TEXT NOT NULL,
    cached_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sponsorblock_cache (
    cache_key     TEXT PRIMARY KEY,
    segments_json TEXT NOT NULL,
    cached_at     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS audio_cache_index (
    id               TEXT PRIMARY KEY,
    file_name        TEXT NOT NULL,
    size_bytes       INTEGER NOT NULL,
    mime_type        TEXT NOT NULL,
    last_accessed_at TEXT NOT NULL,
    created_at       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS yt_subscriptions (
    channel_id    TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    avatar_url    TEXT,
    subscribed_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS yt_watch_later (
    id         TEXT PRIMARY KEY,
    video_json TEXT NOT NULL,
    added_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS queue_snapshot (
    id         TEXT PRIMARY KEY CHECK (id = 'active'),
    queue_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_liked_tracks_liked_at ON liked_tracks (liked_at);
CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history (played_at);
CREATE INDEX IF NOT EXISTS idx_play_history_track_id ON play_history (track_id);
CREATE INDEX IF NOT EXISTS idx_audio_cache_index_last_accessed ON audio_cache_index (last_accessed_at);

CREATE TABLE IF NOT EXISTS video_progress (
    video_id    TEXT PRIMARY KEY,
    position_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS lyrics_offsets (
    track_id   TEXT PRIMARY KEY,
    offset_ms  INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_video_progress_updated ON video_progress (updated_at DESC);
";

/// Prepares a fresh or existing connection: WAL journaling, normal sync,
/// foreign keys and a small busy timeout for the rare cross-process case.
pub fn configure(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

/// Creates every table and index that is missing; safe to run on every open.
pub fn migrate(conn: &Connection) -> Result<()> {
    configure(conn)?;
    conn.execute_batch(MIGRATION_SQL)?;
    ensure_liked_tracks_local_path(conn)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

fn ensure_liked_tracks_local_path(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(liked_tracks)")?;
    let has_local_path = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .iter()
        .any(|name| name == "local_path");
    if !has_local_path {
        conn.execute_batch("ALTER TABLE liked_tracks ADD COLUMN local_path TEXT;")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::params;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn migrate_is_idempotent_and_creates_every_table() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("schema.db");
        let conn = Connection::open(&db_path)?;

        migrate(&conn)?;
        migrate(&conn)?; // running twice must be a no-op

        let version: i64 = conn.query_row("PRAGMA user_version", params![], |row| row.get(0))?;
        assert_eq!(version, SCHEMA_VERSION);

        let mode: String = conn.query_row("PRAGMA journal_mode", params![], |row| row.get(0))?;
        assert_eq!(mode, "wal", "the library must run in WAL mode");

        for table in [
            "liked_tracks",
            "playlists",
            "playlist_tracks",
            "play_history",
            "lyrics_cache",
            "sponsorblock_cache",
            "audio_cache_index",
            "yt_subscriptions",
            "yt_watch_later",
            "queue_snapshot",
            "video_progress",
            "lyrics_offsets",
        ] {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                params![table],
                |row| row.get(0),
            )?;
            assert!(exists, "missing table {table}");
        }

        for index in ["idx_video_progress_updated"] {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
                params![index],
                |row| row.get(0),
            )?;
            assert!(exists, "missing index {index}");
        }
        Ok(())
    }

    #[test]
    fn migrate_adds_local_path_column_to_legacy_liked_tracks() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("legacy.db");
        let conn = Connection::open(&db_path)?;

        conn.execute_batch(
            "CREATE TABLE liked_tracks (
                id            TEXT PRIMARY KEY,
                title         TEXT NOT NULL,
                artist        TEXT NOT NULL,
                artist_id     TEXT,
                album         TEXT,
                album_id      TEXT,
                duration_ms   INTEGER NOT NULL,
                thumbnail_url TEXT NOT NULL,
                is_explicit   INTEGER NOT NULL DEFAULT 0,
                source        TEXT NOT NULL,
                liked_at      TEXT NOT NULL
            );
            INSERT INTO liked_tracks
                (id, title, artist, duration_ms, thumbnail_url, is_explicit, source, liked_at)
            VALUES
                ('legacy-1', 'Old Song', 'Artist', 180000, '', 0, 'youtube_music', '2025-01-01T00:00:00Z');",
        )?;

        migrate(&conn)?;
        migrate(&conn)?;

        let mut stmt = conn.prepare("PRAGMA table_info(liked_tracks)")?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert!(columns.iter().any(|c| c == "local_path"));

        let legacy_local_path: Option<String> = conn.query_row(
            "SELECT local_path FROM liked_tracks WHERE id = 'legacy-1'",
            params![],
            |row| row.get(0),
        )?;
        assert_eq!(legacy_local_path, None);
        Ok(())
    }
}
