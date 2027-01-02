//! Idempotent SQLite schema migration and connection tuning.

use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode};

use crate::error::Result;

/// Schema generation recorded in `PRAGMA user_version` after a successful migration.
pub const SCHEMA_VERSION: i64 = 7;

/// Every table and index, created only when missing so re-opening is a no-op.
const MIGRATION_SQL: &str = "
CREATE TABLE IF NOT EXISTS hidden_recommendations (
    seq INTEGER PRIMARY KEY,
    track_id TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    artist TEXT NOT NULL
);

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
    listen_ms  INTEGER NOT NULL,
    counted    INTEGER NOT NULL DEFAULT 1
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

CREATE TABLE IF NOT EXISTS playback_level (
    id     INTEGER PRIMARY KEY CHECK (id = 1),
    volume REAL NOT NULL CHECK (volume BETWEEN 0 AND 1),
    muted  INTEGER NOT NULL CHECK (muted IN (0, 1))
);

CREATE TABLE IF NOT EXISTS queue_snapshot (
    id         TEXT PRIMARY KEY CHECK (id = 'active'),
    queue_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS queue_resume (
    id          TEXT PRIMARY KEY REFERENCES queue_snapshot(id) ON DELETE CASCADE,
    queue_index INTEGER NOT NULL,
    track_id    TEXT NOT NULL,
    position_ms INTEGER NOT NULL
);

CREATE TRIGGER IF NOT EXISTS invalidate_queue_resume AFTER UPDATE OF queue_json ON queue_snapshot
BEGIN
    DELETE FROM queue_resume WHERE id = NEW.id;
END;

CREATE INDEX IF NOT EXISTS idx_liked_tracks_liked_at ON liked_tracks (liked_at);
CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history (played_at);
CREATE INDEX IF NOT EXISTS idx_play_history_track_id ON play_history (track_id);
CREATE INDEX IF NOT EXISTS idx_audio_cache_index_last_accessed ON audio_cache_index (last_accessed_at);
CREATE INDEX IF NOT EXISTS idx_audio_cache_lru ON audio_cache_index (last_accessed_at ASC, created_at ASC, id ASC);

CREATE TABLE IF NOT EXISTS video_progress (
    video_id    TEXT PRIMARY KEY,
    position_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS video_resume_details (
    video_id TEXT PRIMARY KEY REFERENCES video_progress(video_id) ON DELETE CASCADE,
    title    TEXT NOT NULL,
    channel  TEXT NOT NULL,
    is_short INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS lyrics_offsets (
    track_id   TEXT PRIMARY KEY,
    offset_ms  INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_video_progress_updated ON video_progress (updated_at DESC);

CREATE TABLE IF NOT EXISTS chord_chart_cache (
    track_id TEXT PRIMARY KEY,
    version INTEGER NOT NULL,
    chart_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chord_chart_cache_updated ON chord_chart_cache (updated_at DESC);

CREATE TABLE IF NOT EXISTS waveform_cache (
    track_id   TEXT PRIMARY KEY,
    version    INTEGER NOT NULL,
    map_json   TEXT NOT NULL,
    vocal_json TEXT,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_waveform_cache_updated ON waveform_cache (updated_at DESC);
";

/// Prepares a fresh or existing connection: WAL journaling, normal sync,
/// foreign keys and a small busy timeout for the rare cross-process case.
pub fn configure(conn: &Connection) -> Result<()> {
    let timeout = Duration::from_secs(5);
    let wal = enable_wal(conn, timeout);
    conn.busy_timeout(timeout)?;
    wal?;
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 67108864;
         PRAGMA journal_size_limit = 67108864;",
    )?;
    Ok(())
}

fn enable_wal(conn: &Connection, timeout: Duration) -> rusqlite::Result<()> {
    let deadline = Instant::now() + timeout;
    conn.busy_timeout(timeout)?;
    loop {
        let err = match conn.execute_batch("PRAGMA journal_mode = WAL;") {
            Err(err) if err.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => err,
            result => return result,
        };
        // SQLite can bypass its busy handler during a rollback-journal lock upgrade.
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(err);
        }
        std::thread::sleep(Duration::from_millis(10).min(remaining));
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(err);
        }
        conn.busy_timeout(remaining)?;
    }
}

struct TxRollbackGuard<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl Drop for TxRollbackGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK;");
        }
    }
}

fn migrate_with_version_writer(
    conn: &Connection,
    write_version: impl FnOnce(&Connection) -> Result<()>,
) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let mut guard = TxRollbackGuard {
        conn,
        committed: false,
    };
    conn.execute_batch(MIGRATION_SQL)?;
    if !has_column(conn, "liked_tracks", "local_path")? {
        conn.execute_batch("ALTER TABLE liked_tracks ADD COLUMN local_path TEXT;")?;
    }
    // A new database already has the column; only a table from before v7 needs sorting out.
    if !has_column(conn, "play_history", "counted")? {
        conn.execute_batch(include_str!("play_history_v7.sql"))?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_play_history_counted_played_at ON play_history (played_at, listen_ms) WHERE counted != 0;
         CREATE INDEX IF NOT EXISTS idx_play_history_counted_track_seq ON play_history (track_id, seq, listen_ms) WHERE counted != 0;",
    )?;
    write_version(conn)?;
    conn.execute_batch("COMMIT;")?;
    guard.committed = true;
    Ok(())
}

/// Creates every table and index that is missing; safe to run on every open.
pub fn migrate(conn: &Connection) -> Result<()> {
    configure(conn)?;
    migrate_with_version_writer(conn, |c| {
        c.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(())
    })
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use rusqlite::params;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn configure_waits_for_a_reserved_lock_during_wal_upgrade() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("library.db");
        let writer = Connection::open(&path)?;
        writer.execute_batch("CREATE TABLE probe (id INTEGER); BEGIN IMMEDIATE;")?;
        let connection = Connection::open(&path)?;
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(160));
            writer.execute_batch("ROLLBACK")
        });
        let result = configure(&connection);
        release.join().unwrap()?;
        result?;

        let journal_mode: String =
            connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        assert_eq!(journal_mode, "wal");
        let busy_timeout: i64 =
            connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
        assert_eq!(busy_timeout, 5000);
        Ok(())
    }

    #[test]
    fn wal_upgrade_respects_one_timeout_for_reserved_and_exclusive_locks() -> Result<()> {
        let budget = Duration::from_millis(80);
        for begin in ["BEGIN IMMEDIATE", "BEGIN EXCLUSIVE"] {
            let dir = tempdir()?;
            let path = dir.path().join("library.db");
            let writer = Connection::open(&path)?;
            writer.execute_batch("CREATE TABLE probe (id INTEGER)")?;
            writer.execute_batch(begin)?;
            let connection = Connection::open(&path)?;

            let start = Instant::now();
            let err = enable_wal(&connection, budget).unwrap_err();
            let elapsed = start.elapsed();
            assert_eq!(err.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
            assert!(elapsed >= budget, "{begin}: {elapsed:?}");
            // The lock is never released, so any end shows that the deadline holds.
            assert!(elapsed < Duration::from_secs(5), "{begin}: {elapsed:?}");
        }
        Ok(())
    }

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
            "hidden_recommendations",
            "playlists",
            "playlist_tracks",
            "play_history",
            "lyrics_cache",
            "sponsorblock_cache",
            "audio_cache_index",
            "yt_subscriptions",
            "yt_watch_later",
            "playback_level",
            "queue_snapshot",
            "video_progress",
            "lyrics_offsets",
            "waveform_cache",
            "chord_chart_cache",
        ] {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                params![table],
                |row| row.get(0),
            )?;
            assert!(exists, "missing table {table}");
        }

        for index in [
            "idx_video_progress_updated",
            "idx_waveform_cache_updated",
            "idx_chord_chart_cache_updated",
            "idx_play_history_counted_played_at",
            "idx_play_history_counted_track_seq",
            "idx_audio_cache_lru",
        ] {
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
    fn configure_applies_memory_and_wal_pragmas_and_covering_indexes_engage() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("pragmas.db");
        let conn = Connection::open(&db_path)?;
        migrate(&conn)?;

        let temp_store: i64 = conn.query_row("PRAGMA temp_store", [], |row| row.get(0))?;
        assert_eq!(temp_store, 2);
        let journal_limit: i64 =
            conn.query_row("PRAGMA journal_size_limit", [], |row| row.get(0))?;
        assert_eq!(journal_limit, 67_108_864);

        let plan_daily: String = conn.query_row(
            "EXPLAIN QUERY PLAN
             SELECT substr(played_at, 1, 10) AS day, COUNT(*), COALESCE(SUM(listen_ms), 0)
             FROM play_history WHERE counted != 0 GROUP BY day ORDER BY day ASC",
            [],
            |row| row.get(3),
        )?;
        assert!(
            plan_daily.contains("idx_play_history_counted_played_at"),
            "unexpected daily plan: {plan_daily}"
        );

        let plan_top: String = conn.query_row(
            "EXPLAIN QUERY PLAN
             SELECT track_json, COUNT(*), SUM(listen_ms), MAX(seq)
             FROM play_history WHERE counted != 0 GROUP BY track_id ORDER BY MAX(seq) DESC",
            [],
            |row| row.get(3),
        )?;
        assert!(
            plan_top.contains("idx_play_history_counted_track_seq"),
            "unexpected top_lists plan: {plan_top}"
        );

        let plan_lru: String = conn.query_row(
            "EXPLAIN QUERY PLAN
             SELECT id, file_name, size_bytes, mime_type, last_accessed_at, created_at
             FROM audio_cache_index
             ORDER BY last_accessed_at ASC, created_at ASC, id ASC",
            [],
            |row| row.get(3),
        )?;
        assert!(
            plan_lru.contains("idx_audio_cache_lru"),
            "unexpected audio cache LRU plan: {plan_lru}"
        );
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

    #[test]
    fn migrate_upgrades_v2_database_preserving_existing_rows() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("v2.db");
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
                liked_at      TEXT NOT NULL,
                local_path    TEXT
            );
            CREATE TABLE lyrics_cache (
                track_id    TEXT PRIMARY KEY,
                bundle_json TEXT NOT NULL,
                cached_at   TEXT NOT NULL
            );
            INSERT INTO liked_tracks
                (id, title, artist, duration_ms, thumbnail_url, is_explicit, source, liked_at, local_path)
            VALUES
                ('v2-track', 'Kept Song', 'Kept Artist', 210000, 'https://example.test/thumb.jpg', 0, 'youtube_music', '2026-01-01T00:00:00+00:00', NULL);
            INSERT INTO lyrics_cache
                (track_id, bundle_json, cached_at)
            VALUES
                ('v2-track', '{\"track_id\":\"v2-track\"}', '2026-01-01T00:00:00+00:00');
            PRAGMA user_version = 2;",
        )?;

        let before_version: i64 =
            conn.query_row("PRAGMA user_version", params![], |row| row.get(0))?;
        assert_eq!(before_version, 2);

        migrate(&conn)?;
        migrate(&conn)?;

        let after_version: i64 =
            conn.query_row("PRAGMA user_version", params![], |row| row.get(0))?;
        assert_eq!(after_version, SCHEMA_VERSION);
        let count: i64 =
            conn.query_row("SELECT count(*) FROM hidden_recommendations", [], |r| {
                r.get(0)
            })?;
        assert_eq!(count, 0);
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM playback_level", [], |row| row
                .get::<_, i64>(0))?,
            0
        );

        let has_waveform_table: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'waveform_cache')",
            params![],
            |row| row.get(0),
        )?;
        assert!(
            has_waveform_table,
            "waveform_cache table must be created on v2->v3 upgrade"
        );

        let has_waveform_index: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_waveform_cache_updated')",
            params![],
            |row| row.get(0),
        )?;
        assert!(
            has_waveform_index,
            "idx_waveform_cache_updated must be created on v2->v3 upgrade"
        );

        let liked_title: String = conn.query_row(
            "SELECT title FROM liked_tracks WHERE id = 'v2-track'",
            params![],
            |row| row.get(0),
        )?;
        assert_eq!(liked_title, "Kept Song");

        let cached_lyrics: String = conn.query_row(
            "SELECT bundle_json FROM lyrics_cache WHERE track_id = 'v2-track'",
            params![],
            |row| row.get(0),
        )?;
        assert_eq!(cached_lyrics, "{\"track_id\":\"v2-track\"}");
        Ok(())
    }

    /// Builds a history the way v6 wrote it: a row at every start, `listen_ms` filled in with
    /// the position when the song ended, or left at 0.
    fn v6_history(rows: &[(&str, &str, i64)]) -> Result<Connection> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE play_history (
                seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id   TEXT NOT NULL,
                track_json TEXT NOT NULL,
                played_at  TEXT NOT NULL,
                listen_ms  INTEGER NOT NULL
            );
            CREATE TABLE queue_snapshot (id TEXT PRIMARY KEY, queue_json TEXT NOT NULL, updated_at TEXT NOT NULL);
            CREATE TABLE queue_resume (
                id TEXT PRIMARY KEY, queue_index INTEGER NOT NULL,
                track_id TEXT NOT NULL, position_ms INTEGER NOT NULL
            );
            INSERT INTO queue_resume VALUES ('active', 0, 'last', 90000);
            PRAGMA user_version = 6;",
        )?;
        for (track, time, listen_ms) in rows {
            // A jingle of 20 seconds; the other songs are longer than a minute.
            let duration_ms = if track.starts_with("jingle") {
                20_000
            } else {
                200_000
            };
            let track_json = match *track {
                "damaged" => "not json".to_owned(),
                _ => format!("{{\"duration_ms\":{duration_ms}}}"),
            };
            conn.execute(
                "INSERT INTO play_history (track_id, track_json, played_at, listen_ms) VALUES (?1, ?2, ?3, ?4)",
                params![track, track_json, format!("2026-12-01T{time}+00:00"), listen_ms],
            )?;
        }
        Ok(conn)
    }

    /// Old listens are measured by today's rule, `rytm_core::listening::counts_as_play`.
    #[test]
    fn old_listens_count_under_the_same_rule_as_new_ones() -> Result<()> {
        let rows = [
            // Two starts, a minute each by the clock, and nothing written down: one play.
            ("twice", "10:00:00", 0),
            ("twice", "10:01:00", 0),
            ("quarter", "10:02:00", 15_000),
            ("half", "10:03:00", 30_000),
            // Exactly thirty seconds by the clock, which no floating point number holds.
            ("clock", "10:03:30", 0),
            ("unwritten-short", "10:04:00", 0),
            ("jingle", "10:04:20", 10_000),
            ("jingle-skipped", "10:05:00", 9_000),
            ("damaged", "10:06:00", 40_000),
            ("last", "10:08:00", 0),
        ];
        let conn = v6_history(&rows)?;
        migrate(&conn)?;
        let mut stmt = conn.prepare(
            "SELECT track_id, SUM(counted), MAX(listen_ms) FROM play_history GROUP BY track_id ORDER BY MIN(seq)",
        )?;
        let counted: Vec<(String, i64)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let expected = [
            ("twice", 1),
            ("quarter", 0),
            ("half", 1),
            ("clock", 1),
            ("unwritten-short", 0),
            ("jingle", 1),
            ("jingle-skipped", 0),
            ("damaged", 1),
            ("last", 1),
        ]
        .map(|(track, plays)| (track.to_owned(), plays));
        assert_eq!(counted, expected);
        for (heard_ms, duration_ms) in [
            (15_000, 200_000),
            (30_000, 200_000),
            (10_000, 20_000),
            (9_000, 20_000),
        ] {
            let counts = rytm_core::listening::counts_as_play(heard_ms, duration_ms);
            assert_eq!(counts, matches!(heard_ms, 30_000 | 10_000));
        }
        Ok(())
    }

    #[test]
    fn upgrading_the_history_keeps_every_row_and_counts_only_real_listens() -> Result<()> {
        let rows = [
            ("heard", "10:00:00", 180_000),
            // Three starts in a row that never played, then a skip.
            ("broken", "10:03:00", 0),
            ("broken", "10:03:02", 0),
            ("broken", "10:03:04", 0),
            ("skipped", "10:03:06", 2_000),
            // Heard for two minutes, but the length was never written down.
            ("unwritten", "10:03:08", 0),
            // Started twice; only the second start played.
            ("retried", "10:05:08", 0),
            ("retried", "10:05:10", 150_000),
            // Resumed near its end: the position says 3 minutes, the clock says 20 seconds.
            ("resumed", "10:07:40", 180_000),
            ("last", "10:08:00", 0),
        ];
        let conn = v6_history(&rows)?;
        migrate(&conn)?;
        let read = |sql: &str| -> Result<Vec<(String, i64, bool)>> {
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let sorted_out = [
            ("heard", 180_000, true),
            ("broken", 0, false),
            ("broken", 0, false),
            ("broken", 0, false),
            ("skipped", 2_000, false),
            ("unwritten", 0, true),
            ("retried", 0, false),
            ("retried", 150_000, true),
            ("resumed", 20_000, false),
            ("last", 90_000, true),
        ];
        let expected: Vec<_> = sorted_out
            .iter()
            .map(|(track, ms, counted)| ((*track).to_owned(), *ms, *counted))
            .collect();
        let history = "SELECT track_id, listen_ms, counted FROM play_history ORDER BY seq";
        let migrated = read(history)?;
        for (row, wanted) in migrated.iter().zip(&expected) {
            assert_eq!(row.0, wanted.0);
            assert_eq!(row.2, wanted.2, "{}", row.0);
            assert!((row.1 - wanted.1).abs() <= 1, "{}: {} ms", row.0, row.1);
        }
        assert_eq!(migrated.len(), rows.len());

        let before: Vec<_> = rows
            .iter()
            .map(|(track, _, ms)| ((*track).to_owned(), *ms, true))
            .collect();
        let backup = "SELECT track_id, listen_ms, 1 FROM play_history_v6 ORDER BY seq";
        assert_eq!(read(backup)?, before, "the old rows are still there");

        // Opening it again changes nothing.
        migrate(&conn)?;
        assert_eq!(read(history)?, migrated);
        Ok(())
    }

    #[test]
    fn migrate_rolls_back_atomically_when_version_write_fails() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("atomic_v2.db");
        let conn = Connection::open(&db_path)?;

        configure(&conn)?;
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
                liked_at      TEXT NOT NULL,
                local_path    TEXT
            );
            PRAGMA user_version = 2;",
        )?;

        let err = migrate_with_version_writer(&conn, |_| {
            Err(crate::error::DbError::Sql(rusqlite::Error::InvalidQuery))
        });
        assert!(
            err.is_err(),
            "injected version write error must fail migration"
        );

        let version_after_fail: i64 =
            conn.query_row("PRAGMA user_version", params![], |row| row.get(0))?;
        assert_eq!(
            version_after_fail, 2,
            "failed migration must keep user_version at 2"
        );

        let has_waveform_table: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'waveform_cache')",
            params![],
            |row| row.get(0),
        )?;
        assert!(
            !has_waveform_table,
            "failed migration must roll back waveform_cache creation"
        );

        let has_waveform_index: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_waveform_cache_updated')",
            params![],
            |row| row.get(0),
        )?;
        assert!(
            !has_waveform_index,
            "failed migration must roll back waveform_cache index creation"
        );

        migrate(&conn)?;
        let version_after_retry: i64 =
            conn.query_row("PRAGMA user_version", params![], |row| row.get(0))?;
        assert_eq!(version_after_retry, SCHEMA_VERSION);
        Ok(())
    }
}
