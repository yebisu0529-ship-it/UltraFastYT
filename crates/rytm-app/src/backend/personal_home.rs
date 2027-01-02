//! Home shelves made from what was heard on this device.
//!
//! They are put together once per local day. YouTube is asked only for songs similar to what
//! the listener plays most, so without a history there is no request at all.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use rytm_core::i18n::Locale;
use rytm_core::recording::{RecordingKey, lead_artist};
use rytm_core::{MediaSource, MusicChartsData, MusicHomeData, MusicHomeSection, Track};
use rytm_db::HeardPlay;
use rytm_innertube::InnerTubeError;
use rytm_server::BackendResult;

use super::{LiveBackend, map_db_err};

/// Far more plays than a year of music, and still read within milliseconds.
const PLAYS_READ: usize = 5_000;
const AGAIN_LEN: usize = 12;
const SIMILAR_LEN: usize = 20;
/// Fewer songs than this do not make a shelf worth scrolling to.
const SIMILAR_MIN: usize = 4;
const QUICK_PICKS: usize = 12;
const POPULAR_LEN: usize = 40;
const FAVOURITE_DAYS: i64 = 14;
/// After this many days a play weighs half as much.
const HALF_LIFE_DAYS: f64 = 14.0;

#[derive(Default)]
pub(super) struct PersonalHome(Option<DayShelves>);

struct DayShelves {
    day: NaiveDate,
    locale: Locale,
    again: Vec<Track>,
    similar: Vec<MusicHomeSection>,
}

/// An artist the listener keeps coming back to, and the song they play most.
struct Favourite {
    artist: String,
    song: Track,
}

/// Gives a Home that came without a single song the songs of the charts, under their own name.
pub(super) fn fill_with_charts(home: &mut MusicHomeData, charts: MusicChartsData, locale: Locale) {
    let mut popular = charts.top_tracks;
    popular.extend(charts.trending_videos);
    let mut seen = HashSet::new();
    popular.retain(|track| seen.insert(RecordingKey::of(track)));
    popular.truncate(POPULAR_LEN);
    if popular.is_empty() {
        return;
    }
    let title = match locale {
        Locale::En => "Popular songs",
        Locale::Ja => "人気の曲",
    };
    home.quick_picks = popular.iter().take(QUICK_PICKS).cloned().collect();
    home.sections = vec![MusicHomeSection {
        title: title.to_owned(),
        items: popular,
    }];
}

impl LiveBackend {
    pub(super) async fn personal_shelves(&self) -> BackendResult<Vec<MusicHomeSection>> {
        let day = Local::now().date_naive();
        let locale = self.resolved_locale();
        // Held while the shelves are made, so two openings of Home share one answer.
        let mut home = self.inner.personal_home.lock().await;
        let fresh = |shelves: &DayShelves| shelves.day == day && shelves.locale == locale;
        let kept = home.0.take().filter(fresh);
        // A new listener's shelf is still growing, so it is read again until it is full.
        let shelves = match kept {
            Some(shelves) if shelves.again.len() == AGAIN_LEN => shelves,
            kept => {
                let plays = self.inner.db.recent_plays(PLAYS_READ).map_err(map_db_err)?;
                if plays.is_empty() {
                    return Ok(Vec::new());
                }
                let now = Utc::now();
                let similar = match kept {
                    Some(shelves) => Some(shelves.similar),
                    None => self.similar_shelves(&plays, now, locale).await,
                };
                let shelves = DayShelves {
                    day,
                    locale,
                    again: listen_again(&plays, now),
                    similar: similar.clone().unwrap_or_default(),
                };
                if similar.is_none() {
                    // YouTube did not answer. Show what is here and ask again next time.
                    return self.ready_shelves(&shelves);
                }
                shelves
            }
        };
        let ready = self.ready_shelves(&shelves);
        home.0 = Some(shelves);
        ready
    }

    /// The shelves as they are now: hidden songs are gone, likes are up to date.
    fn ready_shelves(&self, shelves: &DayShelves) -> BackendResult<Vec<MusicHomeSection>> {
        let hidden = self
            .inner
            .db
            .hidden_recommendation_ids()
            .map_err(map_db_err)?;
        let title = match shelves.locale {
            Locale::En => "Listen again",
            Locale::Ja => "もう一度聴く",
        };
        let again = MusicHomeSection {
            title: title.to_owned(),
            items: shelves.again.clone(),
        };
        let mut sections: Vec<_> = std::iter::once(again)
            .chain(shelves.similar.iter().cloned())
            .collect();
        for section in &mut sections {
            section.items.retain(|track| !hidden.contains(&track.id));
            self.filter_unplayable_tracks(&mut section.items);
            self.hydrate_tracks(&mut section.items);
        }
        sections.retain(|section| !section.items.is_empty());
        Ok(sections)
    }

    /// One shelf per favourite artist, without anything heard before. `None` when YouTube did
    /// not answer.
    async fn similar_shelves(
        &self,
        plays: &[HeardPlay],
        now: DateTime<Utc>,
        locale: Locale,
    ) -> Option<Vec<MusicHomeSection>> {
        let favourites = favourites(plays, now);
        let (first, second) = tokio::join!(
            self.radio_of(favourites.first()),
            self.radio_of(favourites.get(1)),
        );
        let mut known: HashSet<_> = plays.iter().map(|p| RecordingKey::of(&p.track)).collect();
        let mut shelves = Vec::new();
        for (favourite, songs) in favourites.iter().zip([first, second]) {
            let mut songs = match songs {
                Ok(songs) => songs,
                Err(error) => {
                    tracing::warn!(%error, "similar songs for Home did not load");
                    return None;
                }
            };
            songs.retain(|song| known.insert(RecordingKey::of(song)));
            songs.truncate(SIMILAR_LEN);
            if songs.len() >= SIMILAR_MIN {
                let artist = &favourite.artist;
                shelves.push(MusicHomeSection {
                    title: match locale {
                        Locale::En => format!("If you like {artist}"),
                        Locale::Ja => format!("{artist} が好きなら"),
                    },
                    items: songs,
                });
            }
        }
        Some(shelves)
    }

    async fn radio_of(&self, favourite: Option<&Favourite>) -> Result<Vec<Track>, InnerTubeError> {
        match favourite {
            Some(favourite) => self.ask_radio(&favourite.song.id).await,
            None => Ok(Vec::new()),
        }
    }
}

/// The songs heard most, where recent plays weigh more. Each recording once, as the upload
/// that played last.
fn listen_again(plays: &[HeardPlay], now: DateTime<Utc>) -> Vec<Track> {
    let mut songs: HashMap<RecordingKey, (f64, usize)> = HashMap::new();
    for (index, play) in plays.iter().enumerate() {
        let days = (now - play.played_at).num_seconds().max(0) as f64 / 86_400.0;
        let weight = 0.5_f64.powf(days / HALF_LIFE_DAYS);
        // `plays` is newest first, so the first upload seen is the latest.
        songs
            .entry(RecordingKey::of(&play.track))
            .or_insert((0.0, index))
            .0 += weight;
    }
    let mut songs: Vec<_> = songs.into_values().collect();
    songs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    songs
        .into_iter()
        .take(AGAIN_LEN)
        .map(|(_, index)| plays[index].track.clone())
        .collect()
}

/// The two artists heard most in the last two weeks.
fn favourites(plays: &[HeardPlay], now: DateTime<Utc>) -> Vec<Favourite> {
    #[derive(Default)]
    struct Tally<'a> {
        recent_plays: u32,
        recent_ms: u64,
        /// Plays per recording, with the latest upload of it.
        songs: HashMap<RecordingKey, (u32, &'a Track)>,
        latest: usize,
    }
    let since = now - TimeDelta::days(FAVOURITE_DAYS);
    let mut artists: HashMap<String, Tally> = HashMap::new();
    for (index, play) in plays.iter().enumerate() {
        let track = &play.track;
        let artist = lead_artist(track);
        // "YouTube Music" is what an upload without credits is called.
        if track.source == MediaSource::Local || artist.is_empty() || artist == "YouTube Music" {
            continue;
        }
        let tally = artists
            .entry(artist.to_lowercase())
            .or_insert_with(|| Tally {
                latest: index,
                ..Tally::default()
            });
        if play.played_at >= since {
            tally.recent_plays += 1;
            tally.recent_ms += play.heard_ms;
        }
        let song = tally.songs.entry(RecordingKey::of(track));
        song.or_insert((0, track)).0 += 1;
    }
    let mut artists: Vec<_> = artists
        .into_values()
        .filter(|tally| tally.recent_plays > 0)
        .collect();
    artists.sort_by_key(|tally| {
        let heard = (tally.recent_plays, tally.recent_ms);
        (std::cmp::Reverse(heard), tally.latest)
    });
    artists
        .into_iter()
        .take(2)
        .filter_map(|tally| {
            let songs = tally.songs.into_values();
            let (_, song) = songs.max_by(|a, b| a.0.cmp(&b.0).then(b.1.id.cmp(&a.1.id)))?;
            Some(Favourite {
                artist: lead_artist(&plays[tally.latest].track),
                song: song.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rytm_core::HiddenRecommendation;
    use rytm_server::RytmBackend;

    use super::super::youtube::bench::{Bench, song};
    use super::*;

    fn play(title: &str, artist: &str, days_ago: i64, now: DateTime<Utc>) -> HeardPlay {
        HeardPlay {
            track: song(&format!("{title}-{days_ago}"), title, artist, 180),
            played_at: now - TimeDelta::days(days_ago),
            heard_ms: 180_000,
        }
    }

    fn titles(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|track| track.title.as_str()).collect()
    }

    #[test]
    fn a_home_without_songs_shows_the_charts() {
        let charts = |songs: usize| MusicChartsData {
            top_tracks: (0..songs)
                .map(|n| song(&format!("t{n}"), &format!("Song {n}"), "A", 180))
                .collect(),
            // The music video of the first chart song is no second song.
            trending_videos: vec![song("v0", "Song 0 【MV】", "A", 180)],
            ..Default::default()
        };
        let mut home = MusicHomeData::default();
        fill_with_charts(&mut home, charts(60), Locale::Ja);
        assert_eq!(home.quick_picks.len(), QUICK_PICKS);
        assert_eq!(home.sections[0].title, "人気の曲");
        assert_eq!(home.sections[0].items.len(), POPULAR_LEN);

        let mut home = MusicHomeData::default();
        fill_with_charts(&mut home, charts(3), Locale::En);
        assert_eq!(titles(&home.quick_picks), ["Song 0", "Song 1", "Song 2"]);
        fill_with_charts(&mut home, MusicChartsData::default(), Locale::En);
        assert_eq!(home.quick_picks.len(), 3, "empty charts change nothing");
    }

    #[test]
    fn listen_again_prefers_what_is_played_often_and_lately() {
        let now = Utc::now();
        let mut plays = vec![
            play("Today", "A", 0, now),
            play("Favourite", "B", 1, now),
            play("Favourite", "B", 2, now),
            play("Favourite", "B", 3, now),
        ];
        // Played on repeat, but half a year ago.
        plays.extend((180..200).map(|day| play("Forgotten", "C", day, now)));
        let again = listen_again(&plays, now);
        assert_eq!(titles(&again), ["Favourite", "Today", "Forgotten"]);
        assert_eq!(again[0].id, "Favourite-1", "the upload that played last");

        let many: Vec<_> = (0..30)
            .map(|n| play(&format!("Song {n}"), "A", n, now))
            .collect();
        assert_eq!(listen_again(&many, now).len(), AGAIN_LEN);
    }

    #[test]
    fn favourites_are_the_artists_of_the_last_two_weeks() {
        let now = Utc::now();
        let mut plays = vec![
            play("One", "berlioz、Ted Jasper", 1, now),
            play("Two", "berlioz", 2, now),
            play("Two", "berlioz", 40, now),
            play("Largo", "Hara Noda", 3, now),
            play("Swallows", "Hara Noda", 4, now),
            play("Swallows", "Hara Noda", 5, now),
            play("Once", "Someone", 1, now),
        ];
        plays.extend((20..40).map(|day| play("Old Love", "Earlier", day, now)));
        let found = favourites(&plays, now);
        let found: Vec<_> = found
            .iter()
            .map(|f| (f.artist.as_str(), f.song.title.as_str()))
            .collect();
        assert_eq!(found, [("Hara Noda", "Swallows"), ("berlioz", "Two")]);
    }

    #[tokio::test]
    async fn without_a_history_there_are_no_shelves_and_no_requests() {
        let bench = Bench::new(1);
        let db = &bench.backend.inner.db;
        db.record_listen(&song("skip", "Skipped", "A", 180), 6_000)
            .unwrap();
        assert!(
            bench
                .backend
                .music_home_personal()
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(bench.youtube.asked_for(""), 0);
    }

    #[tokio::test]
    async fn shelves_are_made_once_a_day_and_follow_what_the_listener_hides() {
        let bench = Bench::new(1);
        let backend = &bench.backend;
        for n in 0..14 {
            let track = song(&format!("h{n}"), &format!("Heard {n}"), "Hara Noda", 180);
            backend.inner.db.record_listen(&track, 90_000).unwrap();
        }
        let mut radio = vec![
            song("h3-again", "Heard 3", "Hara Noda", 180),
            song("new-0", "New 0", "Kupla", 180),
            song("new-0-video", "New 0 (MV)", "Kupla", 180),
        ];
        radio.extend((1..8).map(|n| song(&format!("new-{n}"), &format!("New {n}"), "Kupla", 180)));
        let favourite = favourites(&backend.inner.db.recent_plays(100).unwrap(), Utc::now());
        bench
            .youtube
            .radios
            .lock()
            .insert(favourite[0].song.id.clone(), radio);

        let shelves = backend.music_home_personal().await.unwrap();
        assert_eq!(shelves.len(), 2);
        assert_eq!(shelves[0].title, "もう一度聴く");
        assert_eq!(shelves[0].items.len(), 12);
        assert_eq!(shelves[1].title, "Hara Noda が好きなら");
        let ids: Vec<_> = shelves[1].items.iter().map(|t| t.id.as_str()).collect();
        let new = [
            "new-0", "new-1", "new-2", "new-3", "new-4", "new-5", "new-6", "new-7",
        ];
        assert_eq!(ids, new);

        let hidden = |track: &Track| HiddenRecommendation {
            id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
        };
        let picked = hidden(&shelves[1].items[0]);
        backend
            .set_recommendation_hidden(picked, true)
            .await
            .unwrap();
        let again = backend.music_home_personal().await.unwrap();
        assert_eq!(again[0], shelves[0]);
        assert_eq!(again[1].items, shelves[1].items[1..]);
        assert_eq!(bench.youtube.asked_for("radio"), 1);
    }

    #[tokio::test]
    async fn an_outage_shows_the_local_shelf_and_is_asked_again() {
        let bench = Bench::new(1);
        let track = song("h", "Heard", "Hara Noda", 180);
        let radio = (0..6).map(|n| song(&format!("n{n}"), &format!("New {n}"), "K", 180));
        bench
            .youtube
            .radios
            .lock()
            .insert("h".into(), radio.collect());
        bench
            .backend
            .inner
            .db
            .record_listen(&track, 90_000)
            .unwrap();
        *bench.youtube.offline.lock() = true;
        let shelves = bench.backend.music_home_personal().await.unwrap();
        assert_eq!(shelves.len(), 1);
        *bench.youtube.offline.lock() = false;
        assert_eq!(bench.backend.music_home_personal().await.unwrap().len(), 2);
        assert_eq!(bench.backend.music_home_personal().await.unwrap().len(), 2);
        assert_eq!(bench.youtube.asked_for("radio"), 2);
    }
}
