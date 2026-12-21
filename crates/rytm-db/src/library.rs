//! SQLite-backed library persistence: likes, playlists, play history and
//! stats, lyrics and SponsorBlock caches, YouTube subscriptions, watch later,
//! queue snapshots and the audio cache index.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use rytm_core::{
    ArtistCount, ChannelSubscription, DailyListenCount, ListeningStats, LyricsBundle, MediaSource,
    Playlist, QueueState, SponsorSegment, Track, TrackCount, VideoItem,
};

use crate::error::{DbError, Result};
use crate::schema;

mod recommendations;

/// How many entries `listening_stats` keeps in its ranked lists.
const TOP_LIST_LIMIT: usize = 10;

/// Positions below this are too trivial to persist as resume points: a video
/// watched for less than the first 5 s restarts from the beginning.
const MIN_RESUME_POSITION_MS: u64 = 5_000;

/// Maximum number of waveform analysis rows retained in `waveform_cache`.
pub const WAVEFORM_CACHE_MAX_ROWS: usize = 2000;

/// One row of `waveform_cache`, holding serialized waveform map data and an
/// optional vocal overlay payload for a single track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedWaveformRow {
    pub track_id: String,
    pub version: u8,
    pub map_json: String,
    pub vocal_json: Option<String>,
    pub updated_at: String,
}

/// One row of `video_progress`, describing where a video's playback left off
/// so it can be resumed later.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VideoProgress {
    pub video_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at: String,
}

/// One row of `audio_cache_index`, describing a cached audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCacheEntry {
    pub id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub last_accessed_at: String,
    pub created_at: String,
}

/// Number of dedicated read-only WAL reader connections per file-backed DB.
const WAL_READER_POOL_SIZE: usize = 3;

struct ReaderPool {
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

impl ReaderPool {
    fn open(db_path: &Path) -> Result<Self> {
        let mut readers = Vec::with_capacity(WAL_READER_POOL_SIZE);
        for _ in 0..WAL_READER_POOL_SIZE {
            let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            conn.busy_timeout(Duration::from_millis(5_000))?;
            conn.pragma_update(None, "query_only", true)?;
            conn.pragma_update(None, "foreign_keys", true)?;
            readers.push(Mutex::new(conn));
        }
        Ok(Self {
            readers,
            next: AtomicUsize::new(0),
        })
    }
}

fn should_create_parent_dir(db_path: &Path) -> bool {
    let raw = db_path.to_string_lossy();
    !(raw.is_empty() || raw.eq_ignore_ascii_case(":memory:") || raw.starts_with("file:"))
}

fn main_db_file(conn: &Connection) -> Result<Option<PathBuf>> {
    let mut stmt = conn.prepare("PRAGMA database_list")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == "main" {
            let file: String = row.get(2)?;
            return Ok((!file.is_empty()).then(|| PathBuf::from(file)));
        }
    }
    Ok(None)
}

/// Library persistence. Clones share one mutex-guarded write connection plus
/// a bounded read-only WAL reader pool on file-backed databases so writes stay
/// serialized without stalling concurrent reads.
#[derive(Clone)]
pub struct LibraryDb {
    conn: Arc<Mutex<Connection>>,
    readers: Option<Arc<ReaderPool>>,
}

impl LibraryDb {
    /// Opens (creating if needed) the database file at `db_path` and migrates it.
    pub fn open(db_path: &Path) -> Result<Self> {
        if should_create_parent_dir(db_path)
            && let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        schema::migrate(&conn)?;
        let readers = match main_db_file(&conn)? {
            Some(file_path) => Some(Arc::new(ReaderPool::open(&file_path)?)),
            None => None,
        };
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers,
        })
    }

    /// Opens a throwaway in-memory library (mainly for tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        schema::migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: None,
        })
    }

    fn with_reader<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        if let Some(pool) = &self.readers {
            let start = pool.next.fetch_add(1, Ordering::Relaxed) % pool.readers.len();
            for offset in 0..pool.readers.len() {
                let idx = (start + offset) % pool.readers.len();
                if let Some(guard) = pool.readers[idx].try_lock() {
                    return f(&guard);
                }
            }
            let guard = pool.readers[start].lock();
            return f(&guard);
        }
        let guard = self.conn.lock();
        f(&guard)
    }

    // ------------------------------------------------------------- likes

    /// Likes the track, or removes the like when it is already stored.
    /// Returns whether the track is liked after the call.
    pub fn toggle_like(&self, track: &Track) -> Result<bool> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let already_liked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM liked_tracks WHERE id = ?1)",
            params![track.id],
            |row| row.get(0),
        )?;
        if already_liked {
            tx.execute("DELETE FROM liked_tracks WHERE id = ?1", params![track.id])?;
            tx.commit()?;
            return Ok(false);
        }
        let duration_ms = i64::try_from(track.duration_ms).unwrap_or(i64::MAX);
        tx.execute(
            "INSERT INTO liked_tracks
                (id, title, artist, artist_id, album, album_id, duration_ms,
                 thumbnail_url, is_explicit, source, liked_at, local_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                track.id,
                track.title,
                track.artist,
                track.artist_id,
                track.album,
                track.album_id,
                duration_ms,
                track.thumbnail_url,
                track.is_explicit,
                source_to_str(track.source),
                now_iso(),
                track.local_path
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Returns whether the track id currently carries a like.
    pub fn is_liked(&self, id: &str) -> Result<bool> {
        self.with_reader(|conn| {
            let liked: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM liked_tracks WHERE id = ?1)",
                params![id],
                |row| row.get(0),
            )?;
            Ok(liked)
        })
    }

    pub(crate) fn browse_track_flags(&self, tracks: &mut [Track]) -> Result<Vec<(usize, String)>> {
        let mut files = Vec::new();
        self.with_reader(|conn| {
            visit_track_flags(conn, tracks, |index, file| files.push((index, file)))
        })?;
        Ok(files)
    }

    /// Lists every liked track, most recently liked first.
    pub fn list_liked(&self) -> Result<Vec<Track>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, title, artist, artist_id, album, album_id, duration_ms,
                        thumbnail_url, is_explicit, source, local_path
                 FROM liked_tracks
                 ORDER BY liked_at DESC, rowid DESC",
            )?;
            let rows = stmt
                .query_map(params![], liked_row_tuple)?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut tracks = Vec::with_capacity(rows.len());
            for (mut track, source_raw) in rows {
                track.source = source_from_str(&source_raw)?;
                tracks.push(track);
            }
            hydrate_flags(conn, &mut tracks)?;
            Ok(tracks)
        })
    }

    // --------------------------------------------------------- playlists

    /// Lists every playlist, most recently updated first, tracks included.
    pub fn list_playlists(&self) -> Result<Vec<Playlist>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, description, cover_url, created_at, updated_at
                 FROM playlists
                 ORDER BY updated_at DESC, rowid DESC",
            )?;
            let mut playlists = stmt
                .query_map(params![], playlist_row_mapper)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for playlist in &mut playlists {
                playlist.tracks = playlist_tracks(conn, &playlist.id)?;
                hydrate_flags(conn, &mut playlist.tracks)?;
            }
            Ok(playlists)
        })
    }

    /// Reads one playlist with its tracks, or `None` when the id is unknown.
    pub fn get_playlist(&self, id: &str) -> Result<Option<Playlist>> {
        self.with_reader(|conn| {
            let mut playlist = match playlist_row(conn, id)? {
                Some(playlist) => playlist,
                None => return Ok(None),
            };
            playlist.tracks = playlist_tracks(conn, id)?;
            hydrate_flags(conn, &mut playlist.tracks)?;
            Ok(Some(playlist))
        })
    }

    /// Creates a playlist, optionally seeded with tracks in order.
    pub fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        tracks: Vec<Track>,
    ) -> Result<Playlist> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_iso();
        tx.execute(
            "INSERT INTO playlists (id, name, description, cover_url, created_at, updated_at)
             VALUES (?1, ?2, ?3, NULL, ?4, ?4)",
            params![id, name, description, now],
        )?;
        for (position, track) in tracks.iter().enumerate() {
            let track_json = serde_json::to_string(track)?;
            tx.execute(
                "INSERT INTO playlist_tracks (playlist_id, position, track_json)
                 VALUES (?1, ?2, ?3)",
                params![id, position as i64, track_json],
            )?;
        }
        tx.commit()?;

        let mut playlist = Playlist {
            id,
            name: name.to_string(),
            description: description.map(str::to_string),
            cover_url: None,
            tracks,
            created_at: now.clone(),
            updated_at: now,
        };
        hydrate_flags(&conn, &mut playlist.tracks)?;
        Ok(playlist)
    }

    /// Appends a track at the end of the playlist and returns the updated
    /// playlist with its `updated_at` bumped.
    pub fn add_track_to_playlist(&self, playlist_id: &str, track: &Track) -> Result<Playlist> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlists WHERE id = ?1)",
            params![playlist_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(DbError::PlaylistNotFound(playlist_id.to_string()));
        }

        let next_position: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )?;
        let track_json = serde_json::to_string(track)?;
        tx.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, track_json)
             VALUES (?1, ?2, ?3)",
            params![playlist_id, next_position, track_json],
        )?;
        tx.execute(
            "UPDATE playlists SET updated_at = ?2 WHERE id = ?1",
            params![playlist_id, now_iso()],
        )?;
        tx.commit()?;

        let mut playlist = playlist_row(&conn, playlist_id)?
            .ok_or_else(|| DbError::PlaylistNotFound(playlist_id.to_string()))?;
        playlist.tracks = playlist_tracks(&conn, playlist_id)?;
        hydrate_flags(&conn, &mut playlist.tracks)?;
        Ok(playlist)
    }

    /// Removes the first row in the playlist whose stored track has
    /// `track.id == track_id`, normalizes the remaining `position` values
    /// sequentially (`0..N`), bumps `playlists.updated_at` when a row is
    /// deleted, and returns the hydrated playlist.
    pub fn remove_playlist_track(&self, playlist_id: &str, track_id: &str) -> Result<Playlist> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlists WHERE id = ?1)",
            params![playlist_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(DbError::PlaylistNotFound(playlist_id.to_string()));
        }

        let rows = {
            let mut stmt = tx.prepare(
                "SELECT rowid, position, track_json
                 FROM playlist_tracks
                 WHERE playlist_id = ?1
                 ORDER BY position ASC, rowid ASC",
            )?;
            stmt.query_map(params![playlist_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };

        let mut target_rowid: Option<i64> = None;
        let mut remaining: Vec<(i64, i64, String)> = Vec::with_capacity(rows.len());
        for (rowid, position, track_json) in rows {
            if target_rowid.is_none() {
                let track: Track = serde_json::from_str(&track_json)?;
                if track.id == track_id {
                    target_rowid = Some(rowid);
                    continue;
                }
            }
            remaining.push((rowid, position, track_json));
        }

        if let Some(rowid) = target_rowid {
            tx.execute(
                "DELETE FROM playlist_tracks WHERE rowid = ?1",
                params![rowid],
            )?;
            let needs_normalization = remaining
                .iter()
                .enumerate()
                .any(|(idx, (_, pos, _))| *pos != idx as i64);
            if needs_normalization {
                let all_non_negative = remaining.iter().all(|(_, pos, _)| *pos >= 0);
                if all_non_negative {
                    for (idx, (rem_rowid, pos, _)) in remaining.iter().enumerate() {
                        let new_pos = idx as i64;
                        if *pos != new_pos {
                            tx.execute(
                                "UPDATE playlist_tracks SET position = ?2 WHERE rowid = ?1",
                                params![rem_rowid, new_pos],
                            )?;
                        }
                    }
                } else {
                    tx.execute(
                        "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
                        params![playlist_id],
                    )?;
                    for (idx, (_, _, track_json)) in remaining.into_iter().enumerate() {
                        tx.execute(
                            "INSERT INTO playlist_tracks (playlist_id, position, track_json)
                             VALUES (?1, ?2, ?3)",
                            params![playlist_id, idx as i64, track_json],
                        )?;
                    }
                }
            }
            tx.execute(
                "UPDATE playlists SET updated_at = ?2 WHERE id = ?1",
                params![playlist_id, now_iso()],
            )?;
        }
        tx.commit()?;

        let mut playlist = playlist_row(&conn, playlist_id)?
            .ok_or_else(|| DbError::PlaylistNotFound(playlist_id.to_string()))?;
        playlist.tracks = playlist_tracks(&conn, playlist_id)?;
        hydrate_flags(&conn, &mut playlist.tracks)?;
        Ok(playlist)
    }

    /// Deletes a playlist together with its track rows. Returns whether the
    /// playlist existed.
    pub fn delete_playlist(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
            params![id],
        )?;
        let removed = tx.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(removed > 0)
    }

    /// Exports a playlist as an extended M3U8 document. YouTube-backed tracks
    /// point at their watch URLs; local tracks keep their id (path) as-is.
    pub fn export_playlist_m3u8(&self, id: &str) -> Result<String> {
        let playlist = self
            .get_playlist(id)?
            .ok_or_else(|| DbError::PlaylistNotFound(id.to_string()))?;

        let mut out = String::new();
        out.push_str("#EXTM3U\n");
        out.push_str(&format!("#PLAYLIST:{}\n", playlist.name));
        for track in &playlist.tracks {
            let seconds = track.duration_ms.div_ceil(1_000);
            out.push_str(&format!(
                "#EXTINF:{seconds},{} - {}\n",
                track.artist, track.title
            ));
            out.push_str(&track_uri(track));
            out.push('\n');
        }
        Ok(out)
    }

    /// Exports a playlist as pretty-printed JSON.
    pub fn export_playlist_json(&self, id: &str) -> Result<String> {
        let playlist = self
            .get_playlist(id)?
            .ok_or_else(|| DbError::PlaylistNotFound(id.to_string()))?;
        Ok(serde_json::to_string_pretty(&playlist)?)
    }

    // ----------------------------------------------------------- history

    /// Records one play event for the track.
    pub fn record_play(&self, track: &Track, listen_ms: u64) -> Result<()> {
        let conn = self.conn.lock();
        let track_json = serde_json::to_string(track)?;
        conn.execute(
            "INSERT INTO play_history (track_id, track_json, played_at, listen_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                track.id,
                track_json,
                now_iso(),
                i64::try_from(listen_ms).unwrap_or(i64::MAX)
            ],
        )?;
        Ok(())
    }

    /// Updates `listen_ms` in place on the single highest-`seq` `play_history`
    /// row when `row.track_id == track_id && row.listen_ms == 0`. Returns
    /// `Ok(true)` if the row was updated, `Ok(false)` otherwise.
    pub fn update_latest_play_listen_ms(&self, track_id: &str, listen_ms: u64) -> Result<bool> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let latest: Option<(i64, String, i64)> = tx
            .query_row(
                "SELECT seq, track_id, listen_ms
                 FROM play_history
                 ORDER BY seq DESC
                 LIMIT 1",
                params![],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        let Some((seq, latest_track_id, current_listen_ms)) = latest else {
            return Ok(false);
        };
        if latest_track_id != track_id || current_listen_ms != 0 {
            return Ok(false);
        }

        let updated = tx.execute(
            "UPDATE play_history SET listen_ms = ?2 WHERE seq = ?1",
            params![seq, i64::try_from(listen_ms).unwrap_or(i64::MAX)],
        )?;
        tx.commit()?;
        Ok(updated > 0)
    }

    /// Lists the most recent plays, newest first.
    pub fn list_history(&self, limit: usize) -> Result<Vec<Track>> {
        self.with_reader(|conn| {
            let mut stmt =
                conn.prepare("SELECT track_json FROM play_history ORDER BY seq DESC LIMIT ?1")?;
            let rows = stmt
                .query_map(params![i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut tracks = Vec::with_capacity(rows.len());
            for json in rows {
                tracks.push(serde_json::from_str(&json)?);
            }
            hydrate_flags(conn, &mut tracks)?;
            Ok(tracks)
        })
    }

    /// Aggregates the play history into totals, top artists, top tracks and
    /// per-day counts.
    pub fn listening_stats(&self) -> Result<ListeningStats> {
        self.with_reader(|conn| {
            let (total_plays, total_listen_ms): (i64, i64) = conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(listen_ms), 0) FROM play_history",
                params![],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;

            // Grouping by `track_id` collapses every play of the same media; the
            // stored JSON carries the same track on each of its rows.
            let mut stmt = conn.prepare(
                "SELECT track_json, COUNT(*) AS play_count, SUM(listen_ms) AS total_ms
                 FROM play_history
                 GROUP BY track_id",
            )?;
            let grouped = stmt
                .query_map(params![], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut artist_totals: HashMap<String, (u64, u64)> = HashMap::new();
            let mut top_tracks: Vec<TrackCount> = Vec::new();
            for (json, play_count, listen_ms) in grouped {
                let track: Track = serde_json::from_str(&json)?;
                let play_count = play_count.max(0) as u64;
                let listen_ms = listen_ms.max(0) as u64;
                let entry = artist_totals.entry(track.artist.clone()).or_default();
                entry.0 += play_count;
                entry.1 += listen_ms;
                top_tracks.push(TrackCount { track, play_count });
            }

            let mut top_artists: Vec<ArtistCount> = artist_totals
                .into_iter()
                .map(|(artist, (play_count, total_ms))| ArtistCount {
                    artist,
                    play_count,
                    total_ms,
                })
                .collect();
            top_artists.sort_by(|a, b| {
                b.play_count
                    .cmp(&a.play_count)
                    .then(b.total_ms.cmp(&a.total_ms))
                    .then(a.artist.cmp(&b.artist))
            });
            top_artists.truncate(TOP_LIST_LIMIT);
            top_tracks.sort_by(|a, b| {
                b.play_count
                    .cmp(&a.play_count)
                    .then(a.track.id.cmp(&b.track.id))
            });
            top_tracks.truncate(TOP_LIST_LIMIT);

            // All timestamps are RFC 3339 UTC, so the first ten characters are the
            // calendar date.
            let mut daily_stmt = conn.prepare(
                "SELECT substr(played_at, 1, 10) AS day, COUNT(*) AS play_count,
                        COALESCE(SUM(listen_ms), 0) AS total_ms
                 FROM play_history
                 GROUP BY day
                 ORDER BY day ASC",
            )?;
            let daily_counts = daily_stmt
                .query_map(params![], |row| {
                    Ok(DailyListenCount {
                        date: row.get(0)?,
                        play_count: row.get::<_, i64>(1)?.max(0) as u64,
                        total_ms: row.get::<_, i64>(2)?.max(0) as u64,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            Ok(ListeningStats {
                total_plays: total_plays.max(0) as u64,
                total_listen_ms: total_listen_ms.max(0) as u64,
                top_artists,
                top_tracks,
                daily_counts,
            })
        })
    }

    // ------------------------------------------------- lyrics / sponsorblock

    /// Reads a fresh cached lyrics bundle for one track, if any.
    pub fn get_cached_lyrics(&self, track_id: &str) -> Result<Option<LyricsBundle>> {
        let conn = self.conn.lock();
        let cached: Option<(String, String)> = conn
            .query_row(
                "SELECT bundle_json, cached_at FROM lyrics_cache WHERE track_id = ?1",
                params![track_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((json, cached_at)) = cached else {
            return Ok(None);
        };
        let bundle: LyricsBundle = serde_json::from_str(&json)?;
        if bundle.source == "user:instrumental" {
            return Ok(Some(bundle));
        }
        let ttl = TimeDelta::days(if bundle.synced || bundle.instrumental {
            30
        } else {
            7
        });
        let timestamp = DateTime::parse_from_rfc3339(&cached_at)
            .map(|time| time.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDateTime::parse_from_str(&cached_at, "%Y-%m-%d %H:%M:%S%.f")
                    .map(|time| time.and_utc())
            });
        if timestamp.is_ok_and(|time| Utc::now() - time <= ttl) {
            return Ok(Some(bundle));
        }
        conn.execute(
            "DELETE FROM lyrics_cache WHERE track_id = ?1 AND cached_at = ?2 AND bundle_json = ?3",
            params![track_id, cached_at, json],
        )?;
        Ok(None)
    }

    pub fn delete_cached_lyrics_variants(&self, raw_id: &str) -> Result<usize> {
        Ok(self.conn.lock().execute(
            "DELETE FROM lyrics_cache WHERE track_id IN (?1, 'v4:' || ?1, 'v5:' || ?1, 'v6:' || ?1)",
            params![raw_id],
        )?)
    }

    pub fn purge_legacy_lyrics_cache(&self) -> Result<usize> {
        Ok(self.conn.lock().execute(
            r#"DELETE FROM lyrics_cache WHERE track_id NOT LIKE 'v6:%'
               AND bundle_json NOT LIKE '%"user:instrumental"%'"#,
            [],
        )?)
    }

    pub fn get_chord_chart(&self, track_id: &str) -> Result<Option<(u8, String)>> {
        let conn = self.conn.lock();
        let chart = conn
            .query_row(
                "SELECT version, chart_json FROM chord_chart_cache WHERE track_id = ?1",
                params![track_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if chart.is_some() {
            conn.execute(
                "UPDATE chord_chart_cache SET updated_at = ?2 WHERE track_id = ?1",
                params![track_id, now_iso()],
            )?;
        }
        Ok(chart)
    }

    pub fn upsert_chord_chart(&self, track_id: &str, version: u8, chart_json: &str) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO chord_chart_cache (track_id, version, chart_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (track_id) DO UPDATE SET version = excluded.version,
                 chart_json = excluded.chart_json, updated_at = excluded.updated_at",
            params![track_id, version, chart_json, now_iso()],
        )?;
        tx.execute(
            "DELETE FROM chord_chart_cache WHERE rowid IN (
                SELECT rowid FROM chord_chart_cache ORDER BY updated_at DESC, rowid DESC
                LIMIT -1 OFFSET ?1
             )",
            params![WAVEFORM_CACHE_MAX_ROWS as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_chord_chart(&self, track_id: &str) -> Result<bool> {
        Ok(self.conn.lock().execute(
            "DELETE FROM chord_chart_cache WHERE track_id = ?1",
            params![track_id],
        )? != 0)
    }

    /// Stores (or replaces) the lyrics bundle of one track.
    pub fn put_cached_lyrics(&self, bundle: &LyricsBundle) -> Result<()> {
        let conn = self.conn.lock();
        let json = serde_json::to_string(bundle)?;
        conn.execute(
            "INSERT INTO lyrics_cache (track_id, bundle_json, cached_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (track_id) DO UPDATE SET
                bundle_json = excluded.bundle_json,
                cached_at = excluded.cached_at",
            params![bundle.track_id, json, now_iso()],
        )?;
        Ok(())
    }

    /// Reads the saved lyrics timing offset in milliseconds for one track, if any.
    pub fn get_lyrics_offset(&self, track_id: &str) -> Result<Option<i64>> {
        self.with_reader(|conn| {
            let offset_ms: Option<i64> = conn
                .query_row(
                    "SELECT offset_ms FROM lyrics_offsets WHERE track_id = ?1",
                    params![track_id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(offset_ms)
        })
    }

    /// Stores (or replaces) the lyrics timing offset in milliseconds for one track,
    /// or deletes the row when `offset_ms == 0`.
    pub fn set_lyrics_offset(&self, track_id: &str, offset_ms: i64) -> Result<()> {
        let conn = self.conn.lock();
        if offset_ms == 0 {
            conn.execute(
                "DELETE FROM lyrics_offsets WHERE track_id = ?1",
                params![track_id],
            )?;
        } else {
            let updated_at = Utc::now().timestamp();
            conn.execute(
                "INSERT INTO lyrics_offsets (track_id, offset_ms, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (track_id) DO UPDATE SET
                    offset_ms = excluded.offset_ms,
                    updated_at = excluded.updated_at",
                params![track_id, offset_ms, updated_at],
            )?;
        }
        Ok(())
    }

    /// Reads the cached SponsorBlock segments for one cache key, if any.
    pub fn get_cached_sponsorblock(&self, cache_key: &str) -> Result<Option<Vec<SponsorSegment>>> {
        self.with_reader(|conn| {
            let json: Option<String> = conn
                .query_row(
                    "SELECT segments_json FROM sponsorblock_cache WHERE cache_key = ?1",
                    params![cache_key],
                    |row| row.get(0),
                )
                .optional()?;
            match json {
                Some(json) => Ok(Some(serde_json::from_str(&json)?)),
                None => Ok(None),
            }
        })
    }

    /// Stores (or replaces) the SponsorBlock segments for one cache key.
    pub fn put_cached_sponsorblock(
        &self,
        cache_key: &str,
        segments: &[SponsorSegment],
    ) -> Result<()> {
        let conn = self.conn.lock();
        let json = serde_json::to_string(segments)?;
        conn.execute(
            "INSERT INTO sponsorblock_cache (cache_key, segments_json, cached_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (cache_key) DO UPDATE SET
                segments_json = excluded.segments_json,
                cached_at = excluded.cached_at",
            params![cache_key, json, now_iso()],
        )?;
        Ok(())
    }

    // -------------------------------------------------- YouTube axis data

    /// Lists subscriptions ordered by channel name.
    pub fn list_subscriptions(&self) -> Result<Vec<ChannelSubscription>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT channel_id, name, avatar_url, subscribed_at
                 FROM yt_subscriptions
                 ORDER BY name COLLATE NOCASE ASC, channel_id ASC",
            )?;
            let subs = stmt
                .query_map(params![], |row| {
                    Ok(ChannelSubscription {
                        channel_id: row.get(0)?,
                        name: row.get(1)?,
                        avatar_url: row.get(2)?,
                        subscribed_at: row.get(3)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(subs)
        })
    }

    /// Inserts or replaces one subscription.
    pub fn upsert_subscription(&self, subscription: &ChannelSubscription) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO yt_subscriptions (channel_id, name, avatar_url, subscribed_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (channel_id) DO UPDATE SET
                name = excluded.name,
                avatar_url = excluded.avatar_url,
                subscribed_at = excluded.subscribed_at",
            params![
                subscription.channel_id,
                subscription.name,
                subscription.avatar_url,
                subscription.subscribed_at
            ],
        )?;
        Ok(())
    }

    /// Removes one subscription; returns whether it existed.
    pub fn remove_subscription(&self, channel_id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let removed = conn.execute(
            "DELETE FROM yt_subscriptions WHERE channel_id = ?1",
            params![channel_id],
        )?;
        Ok(removed > 0)
    }

    /// Lists the watch-later videos, most recently added first.
    pub fn list_watch_later(&self) -> Result<Vec<VideoItem>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT video_json FROM yt_watch_later
                 ORDER BY added_at DESC, rowid DESC",
            )?;
            let rows = stmt
                .query_map(params![], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut videos = Vec::with_capacity(rows.len());
            for json in rows {
                videos.push(serde_json::from_str(&json)?);
            }
            Ok(videos)
        })
    }

    /// Adds (or re-adds) one video; a fresh insert moves it to the top.
    pub fn add_watch_later(&self, video: &VideoItem) -> Result<()> {
        let conn = self.conn.lock();
        let json = serde_json::to_string(video)?;
        conn.execute(
            "INSERT INTO yt_watch_later (id, video_json, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET
                video_json = excluded.video_json,
                added_at = excluded.added_at",
            params![video.id, json, now_iso()],
        )?;
        Ok(())
    }

    /// Removes one video from watch later; returns whether it existed.
    pub fn remove_watch_later(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let removed = conn.execute("DELETE FROM yt_watch_later WHERE id = ?1", params![id])?;
        Ok(removed > 0)
    }

    pub fn load_playback_level(&self) -> Result<Option<(f32, bool)>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row(
                "SELECT volume, muted FROM playback_level WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub fn save_playback_level(&self, volume: f32, muted: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO playback_level (id, volume, muted) VALUES (1, ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET volume = excluded.volume, muted = excluded.muted",
            params![volume, muted],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------- queue

    /// Persists the current queue snapshot, overwriting the previous one.
    pub fn save_queue(&self, queue: &QueueState) -> Result<()> {
        self.save_queue_with_position(queue, Some(0))
    }

    /// A background queue edit keeps the focused song's last position.
    pub fn save_queue_with_position(
        &self,
        queue: &QueueState,
        position: Option<u64>,
    ) -> Result<()> {
        let json = serde_json::to_string(queue)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let focus = queue
            .current_index
            .and_then(|i| Some((i, queue.items.get(i)?)));
        let position = match (position, focus) {
            (Some(ms), _) => i64::try_from(ms).unwrap_or(i64::MAX),
            (None, Some((_, track))) => tx
                .query_row(
                    "SELECT position_ms FROM queue_resume WHERE track_id = ?1",
                    [&track.id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0),
            _ => 0,
        };
        tx.execute(
            "INSERT INTO queue_snapshot (id, queue_json, updated_at) VALUES ('active', ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET
                queue_json = excluded.queue_json,
                updated_at = excluded.updated_at",
            params![json, now_iso()],
        )?;
        if let Some((index, track)) = focus {
            tx.execute(
                "INSERT OR REPLACE INTO queue_resume (id, queue_index, track_id, position_ms)
                 VALUES ('active', ?1, ?2, ?3)",
                params![index as i64, track.id, position],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn update_queue_position(&self, index: usize, id: &str, position: u64) -> Result<()> {
        let index = i64::try_from(index).unwrap_or(i64::MAX);
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        let conn = self.conn.lock();
        if conn.execute(
            "UPDATE queue_resume SET position_ms = ?3
             WHERE queue_index = ?1 AND track_id = ?2",
            params![index, id, position],
        )? == 0
        {
            // An older player may have saved this queue without a resume row.
            conn.execute(
                "INSERT OR IGNORE INTO queue_resume (id, queue_index, track_id, position_ms)
                 SELECT id, ?1, ?2, ?3 FROM queue_snapshot
                 WHERE json_extract(queue_json, '$.current_index') = ?1
                   AND json_extract(queue_json, '$.items[' || ?1 || '].id') = ?2",
                params![index, id, position],
            )?;
        }
        Ok(())
    }

    /// Loads the persisted queue snapshot, if one was ever saved.
    pub fn load_queue(&self) -> Result<Option<QueueState>> {
        Ok(self.load_queue_with_position()?.map(|(queue, _)| queue))
    }

    pub fn load_queue_with_position(&self) -> Result<Option<(QueueState, u64)>> {
        self.with_reader(|conn| {
            let saved = conn
                .query_row(
                    "SELECT queue_json, COALESCE(position_ms, 0) FROM queue_snapshot
                     LEFT JOIN queue_resume USING (id) WHERE id = 'active'",
                    params![],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?.max(0) as u64,
                        ))
                    },
                )
                .optional()?;
            match saved {
                Some((json, ms)) => Ok(Some((serde_json::from_str(&json)?, ms))),
                None => Ok(None),
            }
        })
    }

    // -------------------------------------------- audio cache index (LRU)

    /// Inserts or replaces the index row for one cached file. `created_at`
    /// keeps the value from the first write.
    pub(crate) fn cache_record(
        &self,
        id: &str,
        file_name: &str,
        size_bytes: u64,
        mime_type: &str,
    ) -> Result<()> {
        let conn = self.conn.lock();
        let now = now_iso();
        conn.execute(
            "INSERT INTO audio_cache_index
                (id, file_name, size_bytes, mime_type, last_accessed_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (id) DO UPDATE SET
                file_name = excluded.file_name,
                size_bytes = excluded.size_bytes,
                mime_type = excluded.mime_type,
                last_accessed_at = excluded.last_accessed_at",
            params![
                id,
                file_name,
                i64::try_from(size_bytes).unwrap_or(i64::MAX),
                mime_type,
                now
            ],
        )?;
        Ok(())
    }

    /// Reads one index row.
    pub(crate) fn cache_entry(&self, id: &str) -> Result<Option<AudioCacheEntry>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id, file_name, size_bytes, mime_type, last_accessed_at, created_at
                     FROM audio_cache_index
                     WHERE id = ?1",
                    params![id],
                    Self::cache_entry_row,
                )
                .optional()?)
        })
    }

    /// Refreshes `last_accessed_at` for one entry; returns whether it existed.
    pub(crate) fn cache_touch(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let touched = conn.execute(
            "UPDATE audio_cache_index SET last_accessed_at = ?2 WHERE id = ?1",
            params![id, now_iso()],
        )?;
        Ok(touched > 0)
    }

    /// Removes one index row; returns whether it existed.
    pub(crate) fn cache_remove(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let removed = conn.execute("DELETE FROM audio_cache_index WHERE id = ?1", params![id])?;
        Ok(removed > 0)
    }

    /// Lists all entries, least-recently-accessed first.
    pub(crate) fn cache_entries_lru(&self) -> Result<Vec<AudioCacheEntry>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, file_name, size_bytes, mime_type, last_accessed_at, created_at
                 FROM audio_cache_index
                 ORDER BY last_accessed_at ASC, created_at ASC, id ASC",
            )?;
            let entries = stmt
                .query_map(params![], Self::cache_entry_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(entries)
        })
    }

    fn cache_entry_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AudioCacheEntry> {
        Ok(AudioCacheEntry {
            id: row.get(0)?,
            file_name: row.get(1)?,
            size_bytes: row.get::<_, i64>(2)?.max(0) as u64,
            mime_type: row.get(3)?,
            last_accessed_at: row.get(4)?,
            created_at: row.get(5)?,
        })
    }

    // ------------------------------------------------------ video progress

    /// Stores (or refreshes) the resume position of one video.
    ///
    /// * Blank or whitespace-only ids are ignored and return `Ok(None)`.
    /// * A position at or beyond 95% of a known duration counts as finished:
    ///   the stored entry is removed so the video restarts from 0 next time.
    /// * Positions below 5 s are too trivial to keep; a stored entry is
    ///   removed so the video restarts from the beginning.
    /// * Otherwise the row is written and returned.
    pub fn upsert_video_progress(
        &self,
        video_id: &str,
        position_ms: u64,
        duration_ms: u64,
    ) -> Result<Option<VideoProgress>> {
        self.save_video_progress(video_id, position_ms, duration_ms, None)
    }

    pub fn save_video_progress(
        &self,
        video_id: &str,
        position_ms: u64,
        duration_ms: u64,
        item: Option<&VideoItem>,
    ) -> Result<Option<VideoProgress>> {
        let video_id = video_id.trim();
        if video_id.is_empty() {
            return Ok(None);
        }

        let mut conn = self.conn.lock();
        if position_ms < MIN_RESUME_POSITION_MS
            || (duration_ms > 0
                && position_ms.saturating_mul(100) >= duration_ms.saturating_mul(95))
        {
            conn.execute(
                "DELETE FROM video_progress WHERE video_id = ?1",
                params![video_id],
            )?;
            return Ok(None);
        }

        let now = now_iso();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO video_progress (video_id, position_ms, duration_ms, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (video_id) DO UPDATE SET
                position_ms = excluded.position_ms,
                duration_ms = excluded.duration_ms,
                updated_at = excluded.updated_at",
            params![
                video_id,
                i64::try_from(position_ms).unwrap_or(i64::MAX),
                i64::try_from(duration_ms).unwrap_or(i64::MAX),
                now
            ],
        )?;

        if let Some(item) = item.filter(|item| item.id == video_id) {
            tx.execute(
                "INSERT OR REPLACE INTO video_resume_details (video_id, title, channel, is_short)
                 VALUES (?1, ?2, ?3, ?4)",
                params![video_id, item.title, item.channel, item.is_short],
            )?;
        }
        tx.commit()?;
        Ok(Some(VideoProgress {
            video_id: video_id.to_string(),
            position_ms,
            duration_ms,
            updated_at: now,
        }))
    }

    /// Reads the stored resume position of one video, if any.
    pub fn get_video_progress(&self, video_id: &str) -> Result<Option<VideoProgress>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT video_id, position_ms, duration_ms, updated_at
                     FROM video_progress
                     WHERE video_id = ?1",
                    params![video_id.trim()],
                    Self::video_progress_row,
                )
                .optional()?)
        })
    }

    /// Lists stored resume positions, most recently updated first.
    pub fn list_video_progress(&self, limit: usize) -> Result<Vec<VideoProgress>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT video_id, position_ms, duration_ms, updated_at
                 FROM video_progress
                 ORDER BY updated_at DESC, video_id ASC
                 LIMIT ?1",
            )?;
            let entries = stmt
                .query_map(
                    params![i64::try_from(limit).unwrap_or(i64::MAX)],
                    Self::video_progress_row,
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(entries)
        })
    }

    pub fn continue_watching(&self, limit: usize) -> Result<Vec<(VideoItem, u64)>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT video_id, position_ms, duration_ms, title, channel, is_short
                 FROM video_progress LEFT JOIN video_resume_details USING (video_id)
                 ORDER BY updated_at DESC, video_id ASC LIMIT ?1",
            )?;
            let rows = stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                let id: String = row.get(0)?;
                let video = VideoItem {
                    title: row
                        .get::<_, Option<String>>(3)?
                        .unwrap_or_else(|| id.clone()),
                    channel: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    duration_ms: row.get::<_, i64>(2)?.max(0) as u64,
                    is_short: row.get::<_, Option<bool>>(5)?.unwrap_or(false),
                    thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
                    id,
                    channel_id: None,
                    channel_avatar: None,
                    view_count_text: None,
                    published_text: None,
                    description: None,
                    chapters: Vec::new(),
                };
                Ok((video, row.get::<_, i64>(1)?.max(0) as u64))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Removes one video's resume position; returns whether it existed.
    pub fn delete_video_progress(&self, video_id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let removed = conn.execute(
            "DELETE FROM video_progress WHERE video_id = ?1",
            params![video_id.trim()],
        )?;
        Ok(removed > 0)
    }

    /// Collects what the user already knows, powering unheard-music discovery:
    /// every liked track id plus the track ids and lowercased artist names of
    /// the most recent `history_limit` plays. Liked artists are always part of
    /// the result regardless of the limit.
    pub fn known_track_ids_and_artists(
        &self,
        history_limit: usize,
    ) -> Result<(HashSet<String>, HashSet<String>)> {
        self.with_reader(|conn| {
            let mut track_ids = HashSet::new();
            let mut artists = HashSet::new();

            let mut liked_stmt = conn.prepare("SELECT id, artist FROM liked_tracks")?;
            let liked = liked_stmt
                .query_map(params![], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (id, artist) in liked {
                track_ids.insert(id);
                if !artist.is_empty() {
                    artists.insert(artist.to_lowercase());
                }
            }

            let mut history_stmt =
                conn.prepare("SELECT track_json FROM play_history ORDER BY seq DESC LIMIT ?1")?;
            let rows = history_stmt
                .query_map(
                    params![i64::try_from(history_limit).unwrap_or(i64::MAX)],
                    |row| row.get::<_, String>(0),
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for json in rows {
                let played: Track = serde_json::from_str(&json)?;
                track_ids.insert(played.id);
                if !played.artist.is_empty() {
                    artists.insert(played.artist.to_lowercase());
                }
            }

            Ok((track_ids, artists))
        })
    }

    fn video_progress_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<VideoProgress> {
        Ok(VideoProgress {
            video_id: row.get(0)?,
            position_ms: row.get::<_, i64>(1)?.max(0) as u64,
            duration_ms: row.get::<_, i64>(2)?.max(0) as u64,
            updated_at: row.get(3)?,
        })
    }

    // ------------------------------------------------- waveform cache (LRU)

    /// Reads one cached waveform row by `track_id` and refreshes its
    /// `updated_at` timestamp on hit so LRU eviction reflects reads.
    pub fn get_waveform(&self, track_id: &str) -> Result<Option<CachedWaveformRow>> {
        let conn = self.conn.lock();
        let mut row = conn
            .query_row(
                "SELECT track_id, version, map_json, vocal_json, updated_at
                 FROM waveform_cache
                 WHERE track_id = ?1",
                params![track_id],
                Self::waveform_row,
            )
            .optional()?;
        if let Some(ref mut cached) = row {
            let touched_at = now_iso();
            conn.execute(
                "UPDATE waveform_cache SET updated_at = ?2 WHERE track_id = ?1",
                params![track_id, touched_at],
            )?;
            cached.updated_at = touched_at;
        }
        Ok(row)
    }

    /// Inserts or replaces a cached waveform row and prunes the table to at
    /// most [`WAVEFORM_CACHE_MAX_ROWS`] most recently used entries.
    pub fn upsert_waveform(
        &self,
        track_id: &str,
        version: u8,
        map_json: &str,
        vocal_json: Option<&str>,
    ) -> Result<()> {
        self.upsert_waveform_at(track_id, version, map_json, vocal_json, &now_iso())
    }

    /// Inserts or replaces a cached waveform row with an explicit `updated_at`
    /// timestamp, then enforces [`WAVEFORM_CACHE_MAX_ROWS`].
    pub(crate) fn upsert_waveform_at(
        &self,
        track_id: &str,
        version: u8,
        map_json: &str,
        vocal_json: Option<&str>,
        updated_at: &str,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO waveform_cache (track_id, version, map_json, vocal_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (track_id) DO UPDATE SET
                version = excluded.version,
                map_json = excluded.map_json,
                vocal_json = excluded.vocal_json,
                updated_at = excluded.updated_at",
            params![
                track_id,
                i64::from(version),
                map_json,
                vocal_json,
                updated_at
            ],
        )?;
        prune_waveform_cache_conn(&tx, WAVEFORM_CACHE_MAX_ROWS)?;
        tx.commit()?;
        Ok(())
    }

    /// Retains at most `max_rows` newest waveform cache entries ordered by
    /// `(updated_at DESC, rowid DESC)` and returns how many rows were evicted.
    pub fn prune_waveform_cache(&self, max_rows: usize) -> Result<usize> {
        let conn = self.conn.lock();
        prune_waveform_cache_conn(&conn, max_rows)
    }

    /// Removes one cached waveform row; returns whether it existed.
    pub fn delete_waveform(&self, track_id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let removed = conn.execute(
            "DELETE FROM waveform_cache WHERE track_id = ?1",
            params![track_id],
        )?;
        Ok(removed > 0)
    }

    /// Returns the number of rows currently stored in `waveform_cache`.
    pub fn count_waveform_cache(&self) -> Result<usize> {
        self.with_reader(|conn| {
            let count: i64 =
                conn.query_row("SELECT COUNT(*) FROM waveform_cache", params![], |row| {
                    row.get(0)
                })?;
            Ok(usize::try_from(count).unwrap_or(0))
        })
    }

    fn waveform_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CachedWaveformRow> {
        Ok(CachedWaveformRow {
            track_id: row.get(0)?,
            version: row.get(1)?,
            map_json: row.get(2)?,
            vocal_json: row.get(3)?,
            updated_at: row.get(4)?,
        })
    }
}

fn prune_waveform_cache_conn(conn: &Connection, max_rows: usize) -> Result<usize> {
    let limit = i64::try_from(max_rows).unwrap_or(i64::MAX);
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM waveform_cache", params![], |row| {
        row.get(0)
    })?;
    if total <= limit {
        return Ok(0);
    }
    let deleted = conn.execute(
        "DELETE FROM waveform_cache
         WHERE rowid NOT IN (
             SELECT rowid
             FROM waveform_cache
             ORDER BY updated_at DESC, rowid DESC
             LIMIT ?1
         )",
        params![limit],
    )?;
    Ok(deleted)
}

/// Reads one `playlists` row (without its tracks).
fn playlist_row(conn: &Connection, id: &str) -> Result<Option<Playlist>> {
    Ok(conn
        .query_row(
            "SELECT id, name, description, cover_url, created_at, updated_at
             FROM playlists
             WHERE id = ?1",
            params![id],
            playlist_row_mapper,
        )
        .optional()?)
}

/// Row mapper shared by `playlist_row` and `list_playlists`.
fn playlist_row_mapper(row: &rusqlite::Row<'_>) -> rusqlite::Result<Playlist> {
    Ok(Playlist {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        cover_url: row.get(3)?,
        tracks: Vec::new(),
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

/// Loads the ordered track payloads of one playlist.
fn playlist_tracks(conn: &Connection, playlist_id: &str) -> Result<Vec<Track>> {
    let mut stmt = conn.prepare(
        "SELECT track_json FROM playlist_tracks
         WHERE playlist_id = ?1
         ORDER BY position ASC",
    )?;
    let rows = stmt
        .query_map(params![playlist_id], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut tracks = Vec::with_capacity(rows.len());
    for json in rows {
        tracks.push(serde_json::from_str(&json)?);
    }
    Ok(tracks)
}

/// Recomputes `is_liked` / `is_cached` for tracks read back from the database,
/// so every returned track carries truthful flags.
fn hydrate_flags(conn: &Connection, tracks: &mut [Track]) -> Result<()> {
    visit_track_flags(conn, tracks, |_, _| {})
}

fn visit_track_flags(
    conn: &Connection,
    tracks: &mut [Track],
    mut on_cache_hit: impl FnMut(usize, String),
) -> Result<()> {
    if tracks.is_empty() {
        return Ok(());
    }
    // Array indices keep duplicate queue entries distinct and avoid SQLite's parameter limit.
    let ids = serde_json::to_string(&tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>())?;
    let mut query = conn.prepare_cached(
        "SELECT q.key, l.id IS NOT NULL, c.file_name
         FROM json_each(?1) AS q
         LEFT JOIN liked_tracks AS l ON l.id = q.value
         LEFT JOIN audio_cache_index AS c ON c.id = q.value",
    )?;
    let mut rows = query.query([ids])?;
    while let Some(row) = rows.next()? {
        let index = row.get::<_, u32>(0)? as usize;
        let track = &mut tracks[index];
        track.is_liked = row.get(1)?;
        let file: Option<String> = row.get(2)?;
        track.is_cached = file.is_some();
        if let Some(file) = file {
            on_cache_hit(index, file);
        }
    }
    Ok(())
}

/// Maps one `liked_tracks` row to a track with a placeholder source, paired
/// with the raw source string for a fallible conversion outside the mapper.
fn liked_row_tuple(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Track, String)> {
    Ok((
        Track {
            id: row.get(0)?,
            title: row.get(1)?,
            artist: row.get(2)?,
            artist_id: row.get(3)?,
            artists: Vec::new(),
            album: row.get(4)?,
            album_id: row.get(5)?,
            duration_ms: row.get::<_, i64>(6)?.max(0) as u64,
            thumbnail_url: row.get(7)?,
            is_explicit: row.get(8)?,
            is_liked: true,
            is_cached: false,
            source: MediaSource::default(),
            local_path: row.get(10)?,
        },
        row.get(9)?,
    ))
}

/// The URI an M3U8 export points at for one track.
fn track_uri(track: &Track) -> String {
    match track.source {
        MediaSource::YouTubeMusic => format!("https://music.youtube.com/watch?v={}", track.id),
        MediaSource::YouTube => format!("https://www.youtube.com/watch?v={}", track.id),
        MediaSource::Local => track.id.clone(), // local ids are already paths or file URIs
    }
}

/// The current instant as an RFC 3339 UTC string.
fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

fn source_to_str(source: MediaSource) -> &'static str {
    match source {
        MediaSource::YouTubeMusic => "youtube_music",
        MediaSource::YouTube => "youtube",
        MediaSource::Local => "local",
    }
}

fn source_from_str(raw: &str) -> Result<MediaSource> {
    match raw {
        "youtube_music" => Ok(MediaSource::YouTubeMusic),
        "youtube" => Ok(MediaSource::YouTube),
        "local" => Ok(MediaSource::Local),
        other => Err(DbError::UnknownSource(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::{LyricLine, RepeatMode};
    use tempfile::tempdir;

    use super::*;

    /// A fully populated track with stable fields for assertions.
    fn track(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: Some(format!("UC_{artist}")),
            artists: Vec::new(),
            album: Some("Album".to_string()),
            album_id: Some(format!("AL_{artist}")),
            duration_ms: 180_000,
            thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hq.jpg"),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: MediaSource::YouTubeMusic,
            local_path: None,
        }
    }

    #[test]
    fn like_and_unlike_round_trip() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let t = track("abc", "Neon Skyline", "The Aurora");

        assert!(db.toggle_like(&t)?);
        assert!(db.is_liked("abc")?);

        let liked = db.list_liked()?;
        assert_eq!(liked.len(), 1);
        let stored = &liked[0];
        assert_eq!(stored.id, "abc");
        assert_eq!(stored.title, "Neon Skyline");
        assert_eq!(stored.artist, "The Aurora");
        assert_eq!(stored.artist_id.as_deref(), Some("UC_The Aurora"));
        assert_eq!(stored.album.as_deref(), Some("Album"));
        assert_eq!(stored.album_id.as_deref(), Some("AL_The Aurora"));
        assert_eq!(stored.duration_ms, 180_000);
        assert_eq!(stored.thumbnail_url, "https://i.ytimg.com/vi/abc/hq.jpg");
        assert!(stored.is_liked);
        assert_eq!(stored.source, MediaSource::YouTubeMusic);

        assert!(!db.toggle_like(&t)?);
        assert!(!db.is_liked("abc")?);
        assert!(db.list_liked()?.is_empty());
        Ok(())
    }

    #[test]
    fn liked_local_track_round_trips_local_path() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let mut t = track("local:song.flac", "Local Song", "Local Artist");
        t.source = MediaSource::Local;
        t.local_path = Some("M:\\Music\\song.flac".to_string());

        assert!(db.toggle_like(&t)?);
        let liked = db.list_liked()?;
        assert_eq!(liked.len(), 1);
        assert_eq!(liked[0].source, MediaSource::Local);
        assert_eq!(liked[0].local_path.as_deref(), Some("M:\\Music\\song.flac"));
        Ok(())
    }

    #[test]
    fn relike_replaces_stale_metadata() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let mut t = track("abc", "Old Title", "The Aurora");

        assert!(db.toggle_like(&t)?);
        assert!(!db.toggle_like(&t)?); // un-likes
        t.title = "Remastered".to_string();
        t.duration_ms = 240_000;
        t.is_explicit = true;
        assert!(db.toggle_like(&t)?); // re-likes with fresh metadata

        let liked = db.list_liked()?;
        assert_eq!(liked.len(), 1);
        assert_eq!(liked[0].title, "Remastered");
        assert_eq!(liked[0].duration_ms, 240_000);
        assert!(liked[0].is_explicit);
        Ok(())
    }

    #[test]
    fn is_liked_unknown_track_is_false() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert!(!db.is_liked("missing")?);
        Ok(())
    }

    #[test]
    fn liked_order_newest_first() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.toggle_like(&track("a", "One", "A"))?;
        db.toggle_like(&track("b", "Two", "B"))?;
        db.toggle_like(&track("c", "Three", "C"))?;

        let ids: Vec<String> = db.list_liked()?.into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["c", "b", "a"]);
        Ok(())
    }

    #[test]
    fn create_and_read_playlist() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let tracks = vec![track("t1", "One", "A"), track("t2", "Two", "B")];

        let created = db.create_playlist("Evening Drive", Some("Calm"), tracks)?;
        assert!(!created.id.is_empty());
        assert_eq!(created.name, "Evening Drive");
        assert_eq!(created.description.as_deref(), Some("Calm"));
        assert_eq!(created.cover_url, None);
        assert_eq!(created.created_at, created.updated_at);
        assert_eq!(
            created
                .tracks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t1", "t2"]
        );

        let loaded = db.get_playlist(&created.id)?.expect("playlist exists");
        assert_eq!(loaded, created);

        let listed = db.list_playlists()?;
        assert_eq!(listed, vec![created]);

        assert!(db.get_playlist("missing")?.is_none());
        Ok(())
    }

    #[test]
    fn add_track_appends_and_bumps_updated_at() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let created = db.create_playlist("Mix", None, vec![track("t1", "One", "A")])?;

        let updated = db.add_track_to_playlist(&created.id, &track("t2", "Two", "B"))?;
        assert_eq!(
            updated
                .tracks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t1", "t2"]
        );
        assert!(updated.updated_at >= updated.created_at);

        let loaded = db.get_playlist(&created.id)?.expect("playlist exists");
        assert_eq!(loaded.tracks.len(), 2);
        assert_eq!(loaded.tracks[1].id, "t2");
        Ok(())
    }

    #[test]
    fn add_track_to_missing_playlist_errors() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let err = db
            .add_track_to_playlist("ghost", &track("t1", "One", "A"))
            .unwrap_err();
        assert!(matches!(err, DbError::PlaylistNotFound(_)));
        assert!(err.to_string().contains("ghost"));
        Ok(())
    }

    #[test]
    fn remove_playlist_track_deletes_single_match_bumps_updated_at_and_hydrates() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let t1 = track("t1", "One", "A");
        let t2 = track("t2", "Two", "B");
        let t3 = track("t3", "Three", "C");
        db.toggle_like(&t3)?;

        let created = db.create_playlist("Mix", None, vec![t1.clone(), t2, t1, t3])?;
        std::thread::sleep(std::time::Duration::from_millis(5));

        let updated = db.remove_playlist_track(&created.id, "t1")?;
        assert_eq!(
            updated
                .tracks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t2", "t1", "t3"]
        );
        assert!(updated.tracks[2].is_liked);
        assert!(!updated.tracks[0].is_liked);
        assert!(updated.updated_at > created.updated_at);

        let loaded = db.get_playlist(&created.id)?.expect("playlist exists");
        assert_eq!(loaded, updated);

        let err = db.remove_playlist_track("missing", "t2").unwrap_err();
        assert!(matches!(err, DbError::PlaylistNotFound(_)));
        Ok(())
    }

    #[test]
    fn remove_playlist_track_removes_only_one_duplicate_and_normalizes_positions() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let dup = track("dup", "Duplicate", "Artist");
        let created = db.create_playlist("Dups", None, Vec::new())?;
        db.add_track_to_playlist(&created.id, &dup)?;
        db.add_track_to_playlist(&created.id, &dup)?;

        let after_first = db.remove_playlist_track(&created.id, "dup")?;
        assert_eq!(after_first.tracks.len(), 1);
        assert_eq!(after_first.tracks[0].id, "dup");

        // Remaining row position must be normalized back to 0 so appending works cleanly.
        {
            let conn = db.conn.lock();
            let positions: Vec<i64> = conn
                .prepare("SELECT position FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC")?
                .query_map(params![created.id], |row| row.get(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            assert_eq!(positions, vec![0]);
        }

        let after_second = db.remove_playlist_track(&created.id, "dup")?;
        assert!(after_second.tracks.is_empty());
        Ok(())
    }

    #[test]
    fn delete_playlist_reports_existence() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let created = db.create_playlist("Mix", None, vec![track("t1", "One", "A")])?;

        assert!(db.delete_playlist(&created.id)?);
        assert!(!db.delete_playlist(&created.id)?);
        assert!(db.get_playlist(&created.id)?.is_none());
        assert!(db.list_playlists()?.is_empty());
        Ok(())
    }

    #[test]
    fn m3u8_export_uses_watch_urls() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        let mut music = track("m1", "Song One", "Artist One");
        music.duration_ms = 95_400;
        let mut video = track("v1", "Video One", "Channel One");
        video.source = MediaSource::YouTube;
        let mut local = track(r"C:\Music\song.flac", "Local Song", "Local Artist");
        local.source = MediaSource::Local;

        let created = db.create_playlist("Mix", None, vec![music, video, local])?;
        let m3u8 = db.export_playlist_m3u8(&created.id)?;

        let expected = [
            "#EXTM3U",
            "#PLAYLIST:Mix",
            "#EXTINF:96,Artist One - Song One",
            "https://music.youtube.com/watch?v=m1",
            "#EXTINF:180,Channel One - Video One",
            "https://www.youtube.com/watch?v=v1",
            "#EXTINF:180,Local Artist - Local Song",
            r"C:\Music\song.flac",
        ]
        .join("\n")
            + "\n";
        assert_eq!(m3u8, expected);
        Ok(())
    }

    #[test]
    fn m3u8_export_missing_playlist_errors() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let err = db.export_playlist_m3u8("ghost").unwrap_err();
        assert!(matches!(err, DbError::PlaylistNotFound(_)));
        Ok(())
    }

    #[test]
    fn json_export_round_trips() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let created = db.create_playlist("Mix", Some("note"), vec![track("t1", "One", "A")])?;

        let json = db.export_playlist_json(&created.id)?;
        let parsed: Playlist = serde_json::from_str(&json)?;
        assert_eq!(parsed, created);
        Ok(())
    }

    #[test]
    fn record_play_and_list_history() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let a = track("a", "Alpha", "Artist A");
        let b = track("b", "Beta", "Artist B");

        db.record_play(&a, 1_000)?;
        db.record_play(&a, 2_000)?;
        db.record_play(&b, 3_000)?;

        let history = db.list_history(10)?;
        assert_eq!(
            history.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a", "a"]
        );
        assert_eq!(history[0], b); // full payload survives the JSON round trip

        let limited = db.list_history(2)?;
        assert_eq!(
            limited.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a"]
        );

        assert!(db.list_history(0)?.is_empty());
        Ok(())
    }

    #[test]
    fn update_latest_play_listen_ms_only_updates_zero_latest_matching_track() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let a = track("a", "Alpha", "Artist A");
        let b = track("b", "Beta", "Artist B");

        // Empty history -> false.
        assert!(!db.update_latest_play_listen_ms("a", 45_000)?);

        // Latest row matches `a` with listen_ms == 0 -> updates in place.
        db.record_play(&a, 0)?;
        assert!(db.update_latest_play_listen_ms("a", 45_000)?);
        assert_eq!(db.listening_stats()?.total_listen_ms, 45_000);

        // Latest row now has non-zero listen_ms -> subsequent update returns false.
        assert!(!db.update_latest_play_listen_ms("a", 90_000)?);
        assert_eq!(db.listening_stats()?.total_listen_ms, 45_000);

        // Different latest track leaves older zero-ms row untouched.
        db.record_play(&a, 0)?;
        db.record_play(&b, 0)?;
        assert!(!db.update_latest_play_listen_ms("a", 12_000)?);
        assert!(db.update_latest_play_listen_ms("b", 15_000)?);
        assert_eq!(db.listening_stats()?.total_listen_ms, 60_000);
        Ok(())
    }

    #[test]
    fn listening_stats_aggregates_everything() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let a = track("a", "Alpha", "Artist A");
        let b = track("b", "Beta", "Artist B");

        db.record_play(&a, 180_000)?;
        db.record_play(&a, 60_000)?;
        db.record_play(&b, 120_000)?;

        let stats = db.listening_stats()?;
        assert_eq!(stats.total_plays, 3);
        assert_eq!(stats.total_listen_ms, 360_000);

        assert_eq!(stats.top_artists.len(), 2);
        assert_eq!(stats.top_artists[0].artist, "Artist A");
        assert_eq!(stats.top_artists[0].play_count, 2);
        assert_eq!(stats.top_artists[0].total_ms, 240_000);
        assert_eq!(stats.top_artists[1].artist, "Artist B");

        assert_eq!(stats.top_tracks.len(), 2);
        assert_eq!(stats.top_tracks[0].track.id, "a");
        assert_eq!(stats.top_tracks[0].play_count, 2);
        assert_eq!(stats.top_tracks[1].play_count, 1);

        assert!(!stats.daily_counts.is_empty());
        assert_eq!(
            stats.daily_counts.iter().map(|d| d.play_count).sum::<u64>(),
            3
        );
        Ok(())
    }

    #[test]
    fn listening_stats_empty_history_is_zeroed() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let stats = db.listening_stats()?;
        assert_eq!(stats.total_plays, 0);
        assert_eq!(stats.total_listen_ms, 0);
        assert!(stats.top_artists.is_empty());
        assert!(stats.top_tracks.is_empty());
        assert!(stats.daily_counts.is_empty());
        Ok(())
    }

    #[test]
    fn lyrics_cache_round_trip() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let bundle = LyricsBundle {
            track_id: "t1".to_string(),
            synced: true,
            instrumental: false,
            source: "lrclib".to_string(),
            lines: vec![LyricLine {
                time_ms: 0,
                end_ms: Some(4_000),
                text: "First line".to_string(),
                translation: None,
                words: Vec::new(),
                vocal_curve_ms: Vec::new(),
            }],
            plain: Some("First line".to_string()),
        };

        assert_eq!(db.get_cached_lyrics("t1")?, None);
        db.put_cached_lyrics(&bundle)?;
        assert_eq!(db.get_cached_lyrics("t1")?, Some(bundle.clone()));
        assert_eq!(db.get_cached_lyrics("other")?, None);

        let mut updated = bundle.clone();
        updated.synced = false;
        updated.plain = None;
        db.put_cached_lyrics(&updated)?;
        assert_eq!(db.get_cached_lyrics("t1")?, Some(updated));
        Ok(())
    }

    #[test]
    fn lyrics_cache_expires_by_sync_status_and_removes_stale_rows() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let now = Utc::now();
        for (id, synced, cached_at, fresh) in [
            (
                "old synced",
                true,
                (now - TimeDelta::days(31)).to_rfc3339(),
                false,
            ),
            (
                "recent synced",
                true,
                (now - TimeDelta::days(8)).to_rfc3339(),
                true,
            ),
            (
                "old plain",
                false,
                (now - TimeDelta::days(8)).format("%F %T%.f").to_string(),
                false,
            ),
            (
                "recent plain",
                false,
                (now - TimeDelta::days(6)).format("%F %T").to_string(),
                true,
            ),
        ] {
            let bundle = LyricsBundle {
                track_id: id.into(),
                synced,
                instrumental: false,
                source: "lrclib".into(),
                lines: Vec::new(),
                plain: Some("lyrics".into()),
            };
            db.conn.lock().execute(
                "INSERT INTO lyrics_cache (track_id, bundle_json, cached_at) VALUES (?1, ?2, ?3)",
                params![id, serde_json::to_string(&bundle)?, cached_at],
            )?;
            assert_eq!(db.get_cached_lyrics(id)?, fresh.then_some(bundle));
        }
        let count: u32 =
            db.conn
                .lock()
                .query_row("SELECT COUNT(*) FROM lyrics_cache", [], |row| row.get(0))?;
        assert_eq!(count, 2);
        Ok(())
    }

    #[test]
    fn sponsorblock_cache_round_trip() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let segments = vec![SponsorSegment {
            uuid: "u1".to_string(),
            category: "sponsor".to_string(),
            start_ms: 1_000,
            end_ms: 30_000,
            action_type: "skip".to_string(),
        }];

        assert_eq!(db.get_cached_sponsorblock("k")?, None);
        db.put_cached_sponsorblock("k", &segments)?;
        assert_eq!(db.get_cached_sponsorblock("k")?, Some(segments));

        db.put_cached_sponsorblock("k", &[])?;
        assert_eq!(db.get_cached_sponsorblock("k")?, Some(Vec::new()));
        assert_eq!(db.get_cached_sponsorblock("missing")?, None);
        Ok(())
    }

    #[test]
    fn subscriptions_upsert_and_remove() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.upsert_subscription(&ChannelSubscription {
            channel_id: "UC1".to_string(),
            name: "Ambient Works".to_string(),
            avatar_url: Some("https://example.com/1.png".to_string()),
            subscribed_at: "2026-01-01T00:00:00+00:00".to_string(),
        })?;
        db.upsert_subscription(&ChannelSubscription {
            channel_id: "UC2".to_string(),
            name: "Bass Theory".to_string(),
            avatar_url: None,
            subscribed_at: "2026-01-02T00:00:00+00:00".to_string(),
        })?;

        let subs = db.list_subscriptions()?;
        assert_eq!(
            subs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["Ambient Works", "Bass Theory"]
        );

        db.upsert_subscription(&ChannelSubscription {
            channel_id: "UC1".to_string(),
            name: "Ambient Works HQ".to_string(),
            avatar_url: None,
            subscribed_at: "2026-01-03T00:00:00+00:00".to_string(),
        })?;
        let subs = db.list_subscriptions()?;
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].name, "Ambient Works HQ");

        assert!(db.remove_subscription("UC2")?);
        assert!(!db.remove_subscription("UC2")?);
        assert_eq!(db.list_subscriptions()?.len(), 1);
        Ok(())
    }

    #[test]
    fn watch_later_orders_newest_first() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let video = |id: &str| VideoItem {
            id: id.to_string(),
            title: format!("Video {id}"),
            channel: "Channel".to_string(),
            channel_id: Some("UC1".to_string()),
            channel_avatar: None,
            duration_ms: 1_000,
            view_count_text: Some("1 view".to_string()),
            published_text: None,
            thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hq.jpg"),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        };

        db.add_watch_later(&video("v1"))?;
        db.add_watch_later(&video("v2"))?;
        db.add_watch_later(&video("v3"))?;

        let items = db.list_watch_later()?;
        assert_eq!(
            items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["v3", "v2", "v1"]
        );
        assert_eq!(items[0].title, "Video v3");

        assert!(db.remove_watch_later("v2")?);
        assert!(!db.remove_watch_later("v2")?);
        let remaining: Vec<String> = db.list_watch_later()?.into_iter().map(|i| i.id).collect();
        assert_eq!(remaining, vec!["v3", "v1"]);

        // re-adding an existing id moves it back to the top
        db.add_watch_later(&video("v1"))?;
        assert_eq!(
            db.list_watch_later()?.first().map(|i| i.id.as_str()),
            Some("v1")
        );
        Ok(())
    }

    #[test]
    fn playback_level_survives_queue_replacement_and_invalid_values() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert_eq!(db.load_playback_level()?, None);
        db.save_playback_level(1.0, false)?;
        db.save_playback_level(0.27, true)?;
        db.save_queue(&QueueState::default())?;
        for bad in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(db.save_playback_level(bad, false).is_err());
        }
        assert_eq!(db.load_playback_level()?, Some((0.27, true)));
        db.save_playback_level(0.0, false)?;
        assert_eq!(db.load_playback_level()?, Some((0.0, false)));
        Ok(())
    }

    #[test]
    fn queue_snapshot_round_trip() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert_eq!(db.load_queue()?, None);

        let queue = QueueState {
            revision: 7,
            items: vec![
                track("a", "Alpha", "Artist A"),
                track("b", "Beta", "Artist B"),
            ],
            current_index: Some(1),
            shuffle: true,
            repeat: RepeatMode::One,
            autoplay_radio: true,
            radio_from: Some(1),
        };
        db.save_queue(&queue)?;
        assert_eq!(db.load_queue()?, Some(queue));

        let emptied = QueueState::default();
        db.save_queue(&emptied)?;
        assert_eq!(db.load_queue()?, Some(emptied));
        Ok(())
    }

    #[test]
    fn queue_resume_follows_edits_and_a_legacy_writer_invalidates_it() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let song = track("same", "Song", "Artist");
        let mut queue = QueueState {
            items: vec![song.clone(), song, track("other", "Other", "Artist")],
            current_index: Some(1),
            ..Default::default()
        };
        db.save_queue_with_position(&queue, Some(16_000))?;
        db.update_queue_position(0, "same", 3_000)?;
        queue.items.swap(1, 2);
        queue.current_index = Some(2);
        db.save_queue_with_position(&queue, None)?;
        assert_eq!(
            db.load_queue_with_position()?,
            Some((queue.clone(), 16_000))
        );
        db.conn.lock().execute(
            "UPDATE queue_snapshot SET queue_json = ?1 WHERE id = 'active'",
            [serde_json::to_string(&queue)?],
        )?;
        assert_eq!(db.load_queue_with_position()?, Some((queue.clone(), 0)));
        db.update_queue_position(1, "same", 5_000)?;
        assert_eq!(db.load_queue_with_position()?, Some((queue.clone(), 0)));
        db.update_queue_position(2, "same", 5_000)?;
        assert_eq!(db.load_queue_with_position()?, Some((queue, 5_000)));
        Ok(())
    }

    #[test]
    fn tracks_read_back_carry_like_and_cache_flags() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let t = track("t1", "One", "A");
        db.toggle_like(&t)?;
        db.cache_record("t1", "t1.m4a", 5, "audio/mp4")?;

        let liked = db.list_liked()?;
        assert!(liked[0].is_liked);
        assert!(liked[0].is_cached);

        let created = db.create_playlist("Mix", None, vec![t])?;
        let loaded = db.get_playlist(&created.id)?.expect("playlist exists");
        assert!(loaded.tracks[0].is_liked);
        assert!(loaded.tracks[0].is_cached);
        Ok(())
    }

    #[test]
    fn library_persists_across_reopen() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("library.db");

        {
            let db = LibraryDb::open(&db_path)?;
            db.toggle_like(&track("t1", "One", "A"))?;
            db.create_playlist("Mix", None, vec![track("t2", "Two", "B")])?;
            db.record_play(&track("t2", "Two", "B"), 5_000)?;
            db.put_cached_lyrics(&LyricsBundle {
                track_id: "t1".to_string(),
                synced: false,
                instrumental: false,
                source: "plain".to_string(),
                lines: Vec::new(),
                plain: Some("text".to_string()),
            })?;
            db.save_queue(&QueueState {
                items: vec![track("t1", "One", "A")],
                ..QueueState::default()
            })?;
        }

        let db = LibraryDb::open(&db_path)?;
        assert!(db.is_liked("t1")?);
        assert_eq!(db.list_playlists()?.len(), 1);
        assert_eq!(db.list_history(5)?.len(), 1);
        assert!(db.get_cached_lyrics("t1")?.is_some());
        assert!(db.load_queue()?.is_some());
        Ok(())
    }

    #[test]
    fn concurrent_clones_share_one_connection() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let db = db.clone();
                std::thread::spawn(move || -> Result<()> {
                    for n in 0..25 {
                        let t = track(&format!("t{i}-{n}"), "Title", "Artist");
                        db.toggle_like(&t)?;
                    }
                    Ok(())
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("worker thread panicked")?;
        }
        assert_eq!(db.list_liked()?.len(), 200);
        Ok(())
    }

    // -------------------------------------------------- video progress tests

    #[test]
    fn video_progress_upsert_get_list_round_trip() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        assert_eq!(db.get_video_progress("v1")?, None);
        assert!(db.list_video_progress(10)?.is_empty());

        let first = db.upsert_video_progress("v1", 30_000, 180_000)?;
        assert_eq!(first.as_ref().map(|p| p.video_id.as_str()), Some("v1"));
        assert_eq!(first.as_ref().map(|p| p.position_ms), Some(30_000));
        assert_eq!(first.as_ref().map(|p| p.duration_ms), Some(180_000));

        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(db.upsert_video_progress("v2", 60_000, 240_000)?.is_some());

        let got = db.get_video_progress("v1")?.expect("v1 stored");
        assert_eq!(got, first.unwrap());

        let listed = db.list_video_progress(10)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].video_id, "v2"); // newest update first
        assert_eq!(listed[1].video_id, "v1");

        let limited = db.list_video_progress(1)?;
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].video_id, "v2");
        assert!(db.list_video_progress(0)?.is_empty());

        // Updating an existing row overwrites position and bumps updated_at.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let updated = db
            .upsert_video_progress("v1", 90_000, 180_000)?
            .expect("stored");
        assert_eq!(updated.position_ms, 90_000);

        let listed = db.list_video_progress(10)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].video_id, "v1"); // v1 is now the most recent update
        assert_eq!(listed[0].position_ms, 90_000);
        assert_eq!(db.get_video_progress("v1")?, Some(updated));
        Ok(())
    }

    #[test]
    fn video_progress_ignores_blank_ids_and_trims_lookups() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        assert_eq!(db.upsert_video_progress("", 60_000, 180_000)?, None);
        assert_eq!(db.upsert_video_progress("   ", 60_000, 180_000)?, None);
        assert!(db.list_video_progress(10)?.is_empty());

        let stored = db
            .upsert_video_progress("  v7  ", 60_000, 180_000)?
            .expect("stored");
        assert_eq!(stored.video_id, "v7");
        assert_eq!(db.get_video_progress(" v7 ")?.expect("found"), stored);
        Ok(())
    }

    #[test]
    fn video_progress_clears_when_95_percent_watched() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        assert!(db.upsert_video_progress("v1", 100_000, 180_000)?.is_some());
        assert!(db.get_video_progress("v1")?.is_some());

        // just below the threshold keeps the row
        assert!(db.upsert_video_progress("v1", 170_999, 180_000)?.is_some());
        assert!(db.get_video_progress("v1")?.is_some());

        // at exactly 95% the entry is dropped: the video restarts from 0
        assert_eq!(db.upsert_video_progress("v1", 171_000, 180_000)?, None);
        assert_eq!(db.get_video_progress("v1")?, None);
        assert!(db.list_video_progress(10)?.is_empty());

        // an unknown duration never triggers the finish rule
        assert!(db.upsert_video_progress("v2", 500_000, 0)?.is_some());
        assert_eq!(db.get_video_progress("v2")?.map(|p| p.duration_ms), Some(0));
        Ok(())
    }

    #[test]
    fn video_progress_skips_positions_below_five_seconds() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        assert_eq!(db.upsert_video_progress("v1", 4_999, 180_000)?, None);
        assert_eq!(db.get_video_progress("v1")?, None);

        // rewinding into the first 5 s also clears the old resume point
        assert!(db.upsert_video_progress("v1", 60_000, 180_000)?.is_some());
        assert_eq!(db.upsert_video_progress("v1", 2_000, 180_000)?, None);
        assert_eq!(db.get_video_progress("v1")?, None);

        // the 5 s boundary itself is kept
        assert!(db.upsert_video_progress("v1", 5_000, 180_000)?.is_some());
        assert_eq!(
            db.get_video_progress("v1")?.map(|p| p.position_ms),
            Some(5_000)
        );
        Ok(())
    }

    #[test]
    fn video_progress_delete_reports_existence() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        assert!(!db.delete_video_progress("v1")?);
        assert!(db.upsert_video_progress("v1", 30_000, 180_000)?.is_some());
        assert!(db.delete_video_progress("v1")?);
        assert!(!db.delete_video_progress("v1")?);
        assert_eq!(db.get_video_progress("v1")?, None);
        Ok(())
    }

    #[test]
    fn video_progress_persists_across_reopen() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("progress.db");

        {
            let db = LibraryDb::open(&db_path)?;
            db.upsert_video_progress("v1", 42_000, 180_000)?;
        }

        let db = LibraryDb::open(&db_path)?;
        let progress = db.get_video_progress("v1")?.expect("survives reopen");
        assert_eq!(progress.position_ms, 42_000);
        assert_eq!(progress.duration_ms, 180_000);
        Ok(())
    }

    #[test]
    fn video_progress_serializes_to_json() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let progress = db
            .upsert_video_progress("v1", 30_000, 180_000)?
            .expect("stored");

        let json = serde_json::to_string(&progress)?;
        let parsed: VideoProgress = serde_json::from_str(&json)?;
        assert_eq!(parsed, progress);
        Ok(())
    }

    #[test]
    fn known_track_ids_and_artists_collect_likes_and_history() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;

        // liked tracks are known even with zero history
        db.toggle_like(&track("L1", "Liked One", "Mixed Case Artist"))?;
        db.toggle_like(&track("L2", "Liked Two", "other artist"))?;

        let (ids, artists) = db.known_track_ids_and_artists(0)?;
        assert!(ids.contains("L1") && ids.contains("L2"));
        assert!(artists.contains("mixed case artist"));
        assert!(artists.contains("other artist"));
        assert_eq!(ids.len(), 2);
        assert_eq!(artists.len(), 2);

        // history plays add to both sets
        db.record_play(&track("H1", "Played One", "History Artist"), 1_000)?;
        db.record_play(&track("H2", "Played Two", "history artist"), 1_000)?;
        db.record_play(&track("H3", "Played Three", "Third Artist"), 1_000)?;

        let (ids, artists) = db.known_track_ids_and_artists(10)?;
        assert!(ids.contains("H1") && ids.contains("H2") && ids.contains("H3"));
        assert_eq!(ids.len(), 5);
        assert!(artists.contains("history artist")); // case-folded across sources
        assert!(artists.contains("third artist"));
        assert_eq!(artists.len(), 4);

        // the limit keeps only the newest plays
        let (ids, artists) = db.known_track_ids_and_artists(2)?;
        assert!(ids.contains("H2") && ids.contains("H3"));
        assert!(!ids.contains("H1"));
        assert_eq!(ids.len(), 4);
        assert_eq!(artists.len(), 4);
        Ok(())
    }

    #[test]
    fn lyrics_offset_defaults_none_and_upserts_positive_and_negative() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert_eq!(db.get_lyrics_offset("t1")?, None);

        db.set_lyrics_offset("t1", 350)?;
        assert_eq!(db.get_lyrics_offset("t1")?, Some(350));
        assert_eq!(db.get_lyrics_offset("other")?, None);

        db.set_lyrics_offset("t1", -1_250)?;
        assert_eq!(db.get_lyrics_offset("t1")?, Some(-1_250));
        Ok(())
    }

    #[test]
    fn lyrics_offset_deletes_row_when_set_to_zero() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.set_lyrics_offset("t1", 0)?;
        assert_eq!(db.get_lyrics_offset("t1")?, None);

        db.set_lyrics_offset("t1", 500)?;
        assert_eq!(db.get_lyrics_offset("t1")?, Some(500));

        db.set_lyrics_offset("t1", 0)?;
        assert_eq!(db.get_lyrics_offset("t1")?, None);
        Ok(())
    }

    #[test]
    fn wal_reader_pool_reads_without_waiting_on_writer_mutex() -> Result<()> {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = LibraryDb::open(&dir.path().join("library.db"))?;
        db.toggle_like(&track("W1", "WAL Song", "WAL Artist"))?;
        db.record_play(&track("W1", "WAL Song", "WAL Artist"), 12_000)?;

        let writer_guard = db.conn.lock();
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let db = db.clone();
                std::thread::spawn(move || -> Result<()> {
                    assert!(db.is_liked("W1")?);
                    assert_eq!(db.list_liked()?.len(), 1);
                    assert_eq!(db.list_history(5)?.len(), 1);
                    Ok(())
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("reader thread joined")?;
        }
        drop(writer_guard);

        // Read-only pool connections reject write statements at SQLite level.
        let pool = db.readers.as_ref().expect("file-backed reader pool");
        let reader_conn = pool.readers[0].lock();
        let write_attempt =
            reader_conn.execute("DELETE FROM liked_tracks WHERE id = 'W1'", params![]);
        assert!(write_attempt.is_err());
        Ok(())
    }

    #[test]
    fn open_memory_path_uses_single_connection_and_sees_writes() -> Result<()> {
        for mem_path in [":memory:", "", "file:probe?mode=me%6Dory"] {
            let db = LibraryDb::open(Path::new(mem_path))?;
            assert!(
                db.readers.is_none(),
                "expected no reader pool for in-memory path {mem_path:?}"
            );
            db.toggle_like(&track("M1", "Mem Song", "Mem Artist"))?;
            assert!(db.is_liked("M1")?);
            assert_eq!(db.list_liked()?.len(), 1);
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let file_db = LibraryDb::open(&dir.path().join("file_backed.db"))?;
        assert!(file_db.readers.is_some());
        Ok(())
    }

    #[test]
    fn chord_chart_cache_touches_prunes_and_deletes() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert_eq!(db.get_chord_chart("missing")?, None);
        {
            let conn = db.conn.lock();
            for index in 0..WAVEFORM_CACHE_MAX_ROWS {
                conn.execute(
                    "INSERT INTO chord_chart_cache VALUES (?1, 1, '{}', '2000-01-01T00:00:00Z')",
                    params![format!("track-{index}")],
                )?;
            }
        }
        assert_eq!(db.get_chord_chart("track-0")?, Some((1, "{}".into())));
        db.upsert_chord_chart("new", 2, r#"{"bpm":75}"#)?;
        assert_eq!(db.get_chord_chart("track-1")?, None);
        assert!(db.get_chord_chart("track-0")?.is_some());
        assert_eq!(
            db.get_chord_chart("new")?,
            Some((2, r#"{"bpm":75}"#.into()))
        );
        db.upsert_chord_chart("new", 3, "{}")?;
        assert_eq!(db.get_chord_chart("new")?, Some((3, "{}".into())));
        assert!(db.delete_chord_chart("new")?);
        assert!(!db.delete_chord_chart("new")?);
        Ok(())
    }

    #[test]
    fn lyrics_cache_deletes_all_supported_variants() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        for id in ["song", "v4:song", "v5:song", "v6:song", "v6:other"] {
            db.put_cached_lyrics(&LyricsBundle::empty(id, "test"))?;
        }
        assert_eq!(db.delete_cached_lyrics_variants("song")?, 4);
        assert_eq!(db.delete_cached_lyrics_variants("song")?, 0);
        assert!(db.get_cached_lyrics("v6:other")?.is_some());
        Ok(())
    }

    #[test]
    fn legacy_lyrics_purge_preserves_overrides_and_current_rows() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.put_cached_lyrics(&LyricsBundle::empty("legacy", "lrclib"))?;
        db.put_cached_lyrics(&LyricsBundle::empty("v6:current", "lrclib"))?;
        db.put_cached_lyrics(&LyricsBundle::instrumental(
            "v5:manual",
            "user:instrumental",
        ))?;
        assert_eq!(db.purge_legacy_lyrics_cache()?, 1);
        assert!(db.get_cached_lyrics("v6:current")?.is_some());
        assert!(db.get_cached_lyrics("v5:manual")?.unwrap().instrumental);
        Ok(())
    }

    #[test]
    fn user_instrumental_lyrics_do_not_expire() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.put_cached_lyrics(&LyricsBundle::instrumental(
            "v6:manual",
            "user:instrumental",
        ))?;
        db.put_cached_lyrics(&LyricsBundle::instrumental("v6:automatic", "lrclib:get"))?;
        db.conn.lock().execute(
            "UPDATE lyrics_cache SET cached_at = '2000-01-01T00:00:00Z'",
            [],
        )?;
        assert!(db.get_cached_lyrics("v6:automatic")?.is_none());
        assert!(db.get_cached_lyrics("v6:manual")?.unwrap().instrumental);
        Ok(())
    }

    #[test]
    fn waveform_cache_round_trip_overwrite_and_delete() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        assert_eq!(db.count_waveform_cache()?, 0);
        assert_eq!(db.get_waveform("missing")?, None);
        assert!(!db.delete_waveform("missing")?);

        db.upsert_waveform("t1", 1, r#"{"peaks":[0.1,0.5]}"#, None)?;
        assert_eq!(db.count_waveform_cache()?, 1);
        let row1 = db.get_waveform("t1")?.expect("t1 should be cached");
        assert_eq!(row1.track_id, "t1");
        assert_eq!(row1.version, 1);
        assert_eq!(row1.map_json, r#"{"peaks":[0.1,0.5]}"#);
        assert_eq!(row1.vocal_json, None);
        assert!(!row1.updated_at.is_empty());

        db.upsert_waveform(
            "t2",
            2,
            r#"{"peaks":[0.2,0.8]}"#,
            Some(r#"{"spans":[[10,20]]}"#),
        )?;
        assert_eq!(db.count_waveform_cache()?, 2);
        let row2 = db.get_waveform("t2")?.expect("t2 should be cached");
        assert_eq!(row2.track_id, "t2");
        assert_eq!(row2.version, 2);
        assert_eq!(row2.map_json, r#"{"peaks":[0.2,0.8]}"#);
        assert_eq!(row2.vocal_json.as_deref(), Some(r#"{"spans":[[10,20]]}"#));

        // Overwrite existing row: update version, map_json, and toggle vocal_json.
        db.upsert_waveform("t1", 3, r#"{"peaks":[0.9]}"#, Some(r#"{"spans":[[1,2]]}"#))?;
        assert_eq!(db.count_waveform_cache()?, 2);
        let updated1 = db.get_waveform("t1")?.expect("overwritten t1 should exist");
        assert_eq!(updated1.version, 3);
        assert_eq!(updated1.map_json, r#"{"peaks":[0.9]}"#);
        assert_eq!(updated1.vocal_json.as_deref(), Some(r#"{"spans":[[1,2]]}"#));

        db.upsert_waveform("t1", 3, r#"{"peaks":[0.4]}"#, None)?;
        let cleared_vocal = db.get_waveform("t1")?.expect("t1 with cleared vocal");
        assert_eq!(cleared_vocal.vocal_json, None);
        assert_eq!(cleared_vocal.map_json, r#"{"peaks":[0.4]}"#);

        assert!(db.delete_waveform("t1")?);
        assert!(!db.delete_waveform("t1")?);
        assert_eq!(db.get_waveform("t1")?, None);
        assert_eq!(db.count_waveform_cache()?, 1);
        Ok(())
    }

    #[test]
    fn waveform_cache_persists_across_reopen() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("waveform.db");
        {
            let db = LibraryDb::open(&db_path)?;
            db.upsert_waveform(
                "persist-1",
                2,
                r#"{"bins":[1,2,3]}"#,
                Some(r#"{"v":[0.5]}"#),
            )?;
        }
        let reopened = LibraryDb::open(&db_path)?;
        assert_eq!(reopened.count_waveform_cache()?, 1);
        let row = reopened
            .get_waveform("persist-1")?
            .expect("persisted waveform row");
        assert_eq!(row.version, 2);
        assert_eq!(row.map_json, r#"{"bins":[1,2,3]}"#);
        assert_eq!(row.vocal_json.as_deref(), Some(r#"{"v":[0.5]}"#));
        Ok(())
    }

    #[test]
    fn waveform_cache_prune_evicts_oldest_deterministically() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        for (idx, id) in ["t1", "t2", "t3", "t4", "t5"].iter().enumerate() {
            let ts = format!("2025-01-01T00:00:0{}+00:00", idx + 1);
            db.upsert_waveform_at(id, 1, r#"{"p":[]}"#, None, &ts)?;
        }
        assert_eq!(db.count_waveform_cache()?, 5);

        assert_eq!(db.prune_waveform_cache(3)?, 2);
        assert_eq!(db.count_waveform_cache()?, 3);
        assert_eq!(db.prune_waveform_cache(3)?, 0);

        assert_eq!(db.get_waveform("t1")?, None);
        assert_eq!(db.get_waveform("t2")?, None);
        assert!(db.get_waveform("t3")?.is_some());
        assert!(db.get_waveform("t4")?.is_some());
        assert!(db.get_waveform("t5")?.is_some());

        assert_eq!(db.prune_waveform_cache(0)?, 3);
        assert_eq!(db.count_waveform_cache()?, 0);
        Ok(())
    }

    #[test]
    fn waveform_cache_prune_breaks_timestamp_ties_by_rowid_desc() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let same_ts = "2025-01-01T00:00:00+00:00";
        for id in ["a", "b", "c", "d"] {
            db.upsert_waveform_at(id, 1, r#"{"p":[]}"#, None, same_ts)?;
        }

        assert_eq!(db.prune_waveform_cache(2)?, 2);
        assert_eq!(db.count_waveform_cache()?, 2);
        assert_eq!(db.get_waveform("a")?, None);
        assert_eq!(db.get_waveform("b")?, None);
        assert!(db.get_waveform("c")?.is_some());
        assert!(db.get_waveform("d")?.is_some());
        Ok(())
    }

    #[test]
    fn waveform_cache_get_touches_lru_timestamp() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.upsert_waveform_at(
            "oldest",
            1,
            r#"{"p":[1]}"#,
            None,
            "2025-01-01T00:00:01+00:00",
        )?;
        db.upsert_waveform_at(
            "middle",
            1,
            r#"{"p":[2]}"#,
            None,
            "2025-01-01T00:00:02+00:00",
        )?;
        db.upsert_waveform_at(
            "newest",
            1,
            r#"{"p":[3]}"#,
            None,
            "2025-01-01T00:00:03+00:00",
        )?;

        let touched = db.get_waveform("oldest")?.expect("oldest should hit");
        assert!(
            touched.updated_at.as_str() > "2025-01-01T00:00:03+00:00",
            "get_waveform should refresh updated_at on cache hit"
        );

        assert_eq!(db.prune_waveform_cache(2)?, 1);
        assert_eq!(db.get_waveform("middle")?, None);
        assert!(db.get_waveform("oldest")?.is_some());
        assert!(db.get_waveform("newest")?.is_some());
        Ok(())
    }
}
