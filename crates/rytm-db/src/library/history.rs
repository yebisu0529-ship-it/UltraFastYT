//! What the listener heard, one row per listen.
//!
//! `counted` marks the listens that count as a play. Statistics, discovery and recommendations
//! read only those. The history page also shows shorter listens.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{Connection, params};
use rytm_core::listening::{HISTORY_ROW_MS, counts_as_play};
use rytm_core::recording::{RecordingKey, lead_artist};
use rytm_core::{ArtistCount, DailyListenCount, ListeningStats, Track, TrackCount};

use super::{LibraryDb, Result, hydrate_flags, now_iso};

/// How many entries `listening_stats` keeps in its ranked lists.
const TOP_LIST_LIMIT: usize = 10;

/// One counted play.
#[derive(Debug, Clone, PartialEq)]
pub struct HeardPlay {
    pub track: Track,
    pub played_at: DateTime<Utc>,
    pub heard_ms: u64,
}

/// What the listener knows already, from likes and counted plays.
#[derive(Debug, Default)]
pub struct KnownMusic {
    track_ids: HashSet<String>,
    recordings: HashSet<RecordingKey>,
    /// Lead artists, lowercased.
    artists: HashSet<String>,
}

impl KnownMusic {
    pub fn contains(&self, track: &Track) -> bool {
        self.track_ids.contains(&track.id) || self.recordings.contains(&RecordingKey::of(track))
    }

    /// Whether the lead artist is somebody new. Guests do not make an artist new, and neither
    /// does a missing name.
    pub fn is_new_artist(&self, track: &Track) -> bool {
        let artist = lead_artist(track).to_lowercase();
        !artist.is_empty() && !self.artists.contains(&artist)
    }

    fn add(&mut self, track: Track) {
        self.recordings.insert(RecordingKey::of(&track));
        self.artists.insert(lead_artist(&track).to_lowercase());
        self.track_ids.insert(track.id);
    }
}

impl LibraryDb {
    /// Writes down a listen and returns the ID of its row, for [`Self::update_listen`].
    pub fn record_listen(&self, track: &Track, heard_ms: u64) -> Result<i64> {
        let track_json = serde_json::to_string(track)?;
        let conn = self.conn.lock();
        conn.prepare_cached(
            "INSERT INTO play_history (track_id, track_json, played_at, listen_ms, counted)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![
            track.id,
            track_json,
            now_iso(),
            i64::try_from(heard_ms).unwrap_or(i64::MAX),
            counts_as_play(heard_ms, track.duration_ms),
        ])?;
        Ok(conn.last_insert_rowid())
    }

    /// The same listen went on.
    pub fn update_listen(&self, row: i64, heard_ms: u64, duration_ms: u64) -> Result<()> {
        let conn = self.conn.lock();
        conn.prepare_cached("UPDATE play_history SET listen_ms = ?2, counted = ?3 WHERE seq = ?1")?
            .execute(params![
                row,
                i64::try_from(heard_ms).unwrap_or(i64::MAX),
                counts_as_play(heard_ms, duration_ms),
            ])?;
        Ok(())
    }

    /// The history as a listener reads it: newest first, every recording at most once per
    /// local day.
    pub fn list_history(&self, limit: usize) -> Result<Vec<Track>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_reader(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT track_id, played_at, track_json FROM play_history
                 WHERE counted != 0 OR listen_ms >= ?1 ORDER BY seq DESC",
            )?;
            let mut rows = stmt.query([HISTORY_ROW_MS as i64])?;
            let mut seen_ids: HashSet<(Option<NaiveDate>, String)> = HashSet::new();
            let mut listed: HashSet<(Option<NaiveDate>, RecordingKey)> = HashSet::new();
            let mut tracks: Vec<Track> = Vec::new();
            while tracks.len() < limit
                && let Some(row) = rows.next()?
            {
                let track_id: String = row.get(0)?;
                let played_at: String = row.get(1)?;
                let day =
                    parse_time(&played_at).map(|time| time.with_timezone(&Local).date_naive());
                if !seen_ids.insert((day, track_id)) {
                    continue;
                }
                let track_json: String = row.get(2)?;
                let track: Track = serde_json::from_str(&track_json)?;
                if listed.insert((day, RecordingKey::of(&track))) {
                    tracks.push(track);
                }
            }
            hydrate_flags(conn, &mut tracks)?;
            Ok(tracks)
        })
    }

    /// The latest counted plays, newest first.
    pub fn recent_plays(&self, limit: usize) -> Result<Vec<HeardPlay>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT track_json, played_at, listen_ms FROM play_history
                 WHERE counted != 0 ORDER BY seq DESC LIMIT ?1",
            )?;
            let mut rows = stmt.query([i64::try_from(limit).unwrap_or(i64::MAX)])?;
            let mut plays = Vec::new();
            while let Some(row) = rows.next()? {
                plays.push(HeardPlay {
                    track: serde_json::from_str(&row.get::<_, String>(0)?)?,
                    played_at: parse_time(&row.get::<_, String>(1)?).unwrap_or_default(),
                    heard_ms: row.get::<_, i64>(2)?.max(0) as u64,
                });
            }
            Ok(plays)
        })
    }

    /// Everything liked, and what the latest `play_limit` counted plays were.
    pub fn known_music(&self, play_limit: usize) -> Result<KnownMusic> {
        let mut known = KnownMusic::default();
        for track in self.list_liked()? {
            known.add(track);
        }
        for play in self.recent_plays(play_limit)? {
            known.add(play.track);
        }
        Ok(known)
    }

    /// Totals, top artists, top tracks and per-day counts over the counted plays.
    pub fn listening_stats(&self) -> Result<ListeningStats> {
        self.with_reader(|conn| {
            let (total_plays, total_listen_ms): (i64, i64) = conn
                .prepare_cached(
                    "SELECT COUNT(*), COALESCE(SUM(listen_ms), 0) FROM play_history WHERE counted != 0",
                )?
                .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            let (top_artists, top_tracks) = top_lists(conn)?;

            // All timestamps are RFC 3339 UTC, so the first ten characters are the
            // calendar date.
            let mut daily_stmt = conn.prepare_cached(
                "SELECT substr(played_at, 1, 10) AS day, COUNT(*) AS play_count,
                        COALESCE(SUM(listen_ms), 0) AS total_ms
                 FROM play_history
                 WHERE counted != 0
                 GROUP BY day
                 ORDER BY day ASC",
            )?;
            let daily_counts = daily_stmt
                .query_map([], |row| {
                    Ok(DailyListenCount {
                        date: row.get(0)?,
                        play_count: row.get::<_, i64>(1)?.max(0) as u64,
                        total_ms: row.get::<_, i64>(2)?.max(0) as u64,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            Ok(ListeningStats {
                total_plays: total_plays.max(0) as u64,
                total_listen_ms: total_listen_ms.max(0) as u64,
                top_artists,
                top_tracks,
                daily_counts,
            })
        })
    }
}

/// Artists and tracks by counted plays. Uploads of the same recording count together, and a
/// song with guests counts for its lead artist.
fn top_lists(conn: &Connection) -> Result<(Vec<ArtistCount>, Vec<TrackCount>)> {
    // SQLite takes the other columns from the row that MAX(seq) picked, so the newest one.
    let mut stmt = conn.prepare_cached(
        "SELECT track_json, COUNT(*), SUM(listen_ms), MAX(seq)
         FROM play_history WHERE counted != 0 GROUP BY track_id ORDER BY MAX(seq) DESC",
    )?;
    let mut rows = stmt.query([])?;
    let mut artists: HashMap<String, ArtistCount> = HashMap::new();
    let mut tracks: HashMap<RecordingKey, TrackCount> = HashMap::new();
    while let Some(row) = rows.next()? {
        let track: Track = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let play_count = row.get::<_, i64>(1)?.max(0) as u64;
        let total_ms = row.get::<_, i64>(2)?.max(0) as u64;
        let name = lead_artist(&track);
        let artist = artists
            .entry(name.to_lowercase())
            .or_insert_with(|| ArtistCount {
                artist: name,
                play_count: 0,
                total_ms: 0,
            });
        artist.play_count += play_count;
        artist.total_ms += total_ms;
        tracks
            .entry(RecordingKey::of(&track))
            .or_insert_with(|| TrackCount {
                track,
                play_count: 0,
            })
            .play_count += play_count;
    }

    let mut artists: Vec<_> = artists.into_values().collect();
    artists.sort_by(|a, b| {
        b.play_count
            .cmp(&a.play_count)
            .then(b.total_ms.cmp(&a.total_ms))
            .then(a.artist.cmp(&b.artist))
    });
    artists.truncate(TOP_LIST_LIMIT);
    let mut tracks: Vec<_> = tracks.into_values().collect();
    tracks.sort_by(|a, b| {
        b.play_count
            .cmp(&a.play_count)
            .then(a.track.id.cmp(&b.track.id))
    });
    tracks.truncate(TOP_LIST_LIMIT);
    Ok((artists, tracks))
}

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(text).ok()?;
    Some(time.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms: 180_000,
            ..Track::default()
        }
    }

    fn ids(tracks: Vec<Track>) -> Vec<String> {
        tracks.into_iter().map(|track| track.id).collect()
    }

    fn backdate(db: &LibraryDb, row: i64, time: &str) {
        let conn = db.conn.lock();
        conn.execute(
            "UPDATE play_history SET played_at = ?2 WHERE seq = ?1",
            params![row, time],
        )
        .unwrap();
    }

    #[test]
    fn a_growing_listen_stays_one_row_and_starts_to_count() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let song = track("a", "Alpha", "A");
        let row = db.record_listen(&song, 5_000)?;
        assert_eq!(ids(db.list_history(10)?), ["a"]);
        assert_eq!(db.listening_stats()?.total_plays, 0);
        assert!(
            !db.known_music(10)?.contains(&song),
            "a short try is not knowing it"
        );

        db.update_listen(row, 95_000, song.duration_ms)?;
        let stats = db.listening_stats()?;
        assert_eq!((stats.total_plays, stats.total_listen_ms), (1, 95_000));
        assert!(db.known_music(10)?.contains(&song));
        assert_eq!(db.recent_plays(10)?[0].heard_ms, 95_000);
        Ok(())
    }

    #[test]
    fn the_history_names_a_recording_once_per_day() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let swallows = track("FWfNydbjFqY", "Swallows", "Hara Noda");
        let again = track("EM9rpwZocSE", "Swallows", "Hara Noda");
        let largo = track("NM3GortIxcE", "Largo", "Hara Noda");
        let monday = db.record_listen(&swallows, 60_000)?;
        // Noon UTC is the same date from the Azores to New Zealand's west.
        backdate(&db, monday, "2026-12-07T12:00:00+00:00");
        for song in [&swallows, &largo, &again] {
            let row = db.record_listen(song, 60_000)?;
            backdate(&db, row, "2026-12-08T12:00:00+00:00");
        }
        db.record_listen(&track("blip", "Blip", "B"), 3_000)?;

        let listed = ids(db.list_history(10)?);
        assert_eq!(listed, ["EM9rpwZocSE", "NM3GortIxcE", "FWfNydbjFqY"]);
        assert_eq!(ids(db.list_history(2)?), listed[..2]);
        assert!(db.list_history(0)?.is_empty());
        Ok(())
    }

    #[test]
    fn statistics_count_plays_and_join_uploads_of_one_recording() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.record_listen(&track("a1", "deep in it", "berlioz、Ted Jasper"), 155_000)?;
        db.record_listen(
            &track("a2", "deep in it", "berlioz、テッド・ジャスパー"),
            100_000,
        )?;
        db.record_listen(&track("b", "Largo", "Hara Noda"), 60_000)?;
        for _ in 0..12 {
            db.record_listen(&track("skipped", "Skipped", "Nobody"), 8_000)?;
        }

        let stats = db.listening_stats()?;
        assert_eq!((stats.total_plays, stats.total_listen_ms), (3, 315_000));
        let artists: Vec<_> = stats
            .top_artists
            .iter()
            .map(|artist| (artist.artist.as_str(), artist.play_count, artist.total_ms))
            .collect();
        assert_eq!(artists, [("berlioz", 2, 255_000), ("Hara Noda", 1, 60_000)]);
        let tracks: Vec<_> = stats
            .top_tracks
            .iter()
            .map(|top| (top.track.id.as_str(), top.play_count))
            .collect();
        assert_eq!(tracks, [("a2", 2), ("b", 1)]);
        let days: u64 = stats.daily_counts.iter().map(|day| day.play_count).sum();
        assert_eq!(days, 3);
        Ok(())
    }

    #[test]
    fn known_music_joins_likes_and_the_latest_counted_plays() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        db.toggle_like(&track("liked", "Liked", "Mixed Case Artist"))?;
        db.record_listen(&track("old", "Old", "First"), 60_000)?;
        db.record_listen(&track("skipped", "Skipped", "Nobody"), 6_000)?;
        db.record_listen(&track("new", "New", "Second Artist"), 60_000)?;

        let known = db.known_music(1)?;
        assert!(known.contains(&track("liked", "", "")));
        assert!(known.contains(&track("other upload", "New (MV)", "second artist")));
        assert!(
            !known.contains(&track("old", "Old", "First")),
            "beyond the limit"
        );
        assert!(!known.is_new_artist(&track("x", "Duet", "mixed case artist, Guest")));
        assert!(!known.is_new_artist(&track("x", "Untitled", "")));
        assert!(
            db.known_music(10)?
                .is_new_artist(&track("x", "Skipped", "Nobody")),
            "a short try does not make an artist known"
        );
        Ok(())
    }

    #[test]
    fn an_empty_history_has_empty_statistics() -> Result<()> {
        let stats = LibraryDb::open_in_memory()?.listening_stats()?;
        assert_eq!(stats, ListeningStats::default());
        Ok(())
    }

    #[test]
    fn list_history_skips_json_decode_for_duplicate_track_id_on_same_day() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        {
            let conn = db.conn.lock();
            conn.execute(
                "INSERT INTO play_history (track_id, track_json, played_at, listen_ms, counted)
                 VALUES ('dup', 'not-valid-json', '2026-12-08T10:00:00+00:00', 60000, 1)",
                [],
            )?;
        }
        let newest = db.record_listen(&track("dup", "Song", "Artist"), 60_000)?;
        backdate(&db, newest, "2026-12-08T12:00:00+00:00");

        assert_eq!(ids(db.list_history(10)?), ["dup"]);
        Ok(())
    }
}
