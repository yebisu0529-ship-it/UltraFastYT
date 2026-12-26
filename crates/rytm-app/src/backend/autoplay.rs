//! Keeps the music going after what the listener chose.
//!
//! The queue ends in a radio tail: songs similar to the last one the listener chose. It is
//! fetched while there is still a song to go, so the next one is known early enough to follow
//! without a gap.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use rytm_core::recording::RecordingKey;
use rytm_core::state::{Advance, PlayerEngineState};
use rytm_core::{MediaSource, PlaybackSnapshot, PlaybackStatus, QueueState, Track, WsEvent};
use rytm_innertube::InnerTubeError;
use rytm_server::{BackendError, BackendResult, EnqueueRequest, RytmBackend};

use super::{By, LiveBackend, Turn};

const TAIL_LEN: usize = 25;
/// With fewer new songs than this, the radio of a later song helps out.
const ENOUGH: usize = 5;

#[derive(Default)]
pub(super) struct Autoplay {
    /// The playback and queue the latest request was made for. While they stay the same, a
    /// request that brought nothing is not repeated.
    asked: Option<(u64, u64)>,
    /// Everything that started in this session. The queue forgets songs, the listener does not.
    heard: HashSet<RecordingKey>,
}

impl LiveBackend {
    pub(super) fn note_heard(&self, track: &Track) {
        let mut autoplay = self.inner.autoplay.lock();
        autoplay.heard.insert(RecordingKey::of(track));
    }

    /// Lines up similar songs when the queue is about to run out. Cheap enough for the ticker.
    pub(super) fn keep_music_going(&self) {
        let (seeds, asked) = {
            let player = self.inner.player.read();
            if !player.wants_radio() || player.snapshot.status == PlaybackStatus::Stopped {
                return;
            }
            let play_gen = self.inner.play_generation.load(Ordering::Acquire);
            (
                radio_seeds(&player),
                (play_gen, player.snapshot.queue.revision),
            )
        };
        if seeds.is_empty() || self.inner.autoplay.lock().asked.replace(asked) == Some(asked) {
            return;
        }
        let bg = self.clone();
        tokio::spawn(async move {
            match bg.similar_songs(&seeds).await {
                Ok(songs) => {
                    let mut player = bg.inner.player.write();
                    if player.wants_radio() && radio_seeds(&player).first() == seeds.first() {
                        bg.append_new(&mut player, songs);
                        drop(player);
                        bg.radio_changed();
                    }
                }
                // The end of the song asks once more, and says so if that fails too.
                Err(error) => tracing::warn!(%error, "similar songs did not load"),
            }
        });
    }

    /// Goes on with similar songs after the queue ran out, or says why the music stops.
    pub(super) async fn continue_after_queue(&self, play_gen: u64) {
        let seeds = {
            let player = self.inner.player.read();
            if !player.wants_radio() || player.snapshot.status != PlaybackStatus::Stopped {
                return;
            }
            radio_seeds(&player)
        };
        if seeds.is_empty() {
            return;
        }
        self.persist_queue_best_effort();
        self.emit_ws(WsEvent::State(self.current_snapshot()));
        let songs = self.similar_songs(&seeds).await;
        let mut still_wanted = false;
        let turn = self.take_turn(By::Playback(play_gen), |player| {
            still_wanted = player.snapshot.status == PlaybackStatus::Stopped;
            if !still_wanted {
                return None;
            }
            // An earlier request may have arrived in the meantime.
            if player.wants_radio()
                && let Ok(songs) = &songs
            {
                self.append_new(player, songs.clone());
            }
            // The listener may have switched Repeat on meanwhile, and then the music goes on too.
            match player.next() {
                Advance::Stopped => None,
                advance => Some(Turn::after(advance, player)),
            }
        });
        match (turn, songs) {
            (Some(turn), _) => {
                self.persist_queue_best_effort();
                self.follow(turn).await;
            }
            _ if !still_wanted => {}
            (None, Err(error)) => {
                tracing::warn!(%error, "similar songs did not load; the music ends");
                if error.is_unreachable() {
                    self.tell(
                        "warn",
                        "The queue has ended. Similar songs could not be loaded because there is no connection.",
                        "キューの最後まで再生しました。接続できないため、似た曲を読み込めませんでした。",
                    );
                } else {
                    self.tell(
                        "warn",
                        "The queue has ended. Similar songs could not be loaded.",
                        "キューの最後まで再生しました。似た曲を読み込めませんでした。",
                    );
                }
            }
            (None, Ok(_)) => self.tell(
                "info",
                "The queue has ended. No more similar songs were found.",
                "キューの最後まで再生しました。似た曲はこれ以上見つかりませんでした。",
            ),
        }
    }

    /// Plays one song and fills the queue with its radio, whether or not autoplay is on.
    pub(super) async fn play_radio(&self, track: Track) -> BackendResult<PlaybackSnapshot> {
        if track.source == MediaSource::Local {
            return Err(BackendError::bad_request("a local file has no radio"));
        }
        let seed = track.id.clone();
        self.enqueue(EnqueueRequest {
            tracks: vec![track],
            play_now: Some(true),
            start_index: Some(0),
            ..EnqueueRequest::default()
        })
        .await?;
        let bg = self.clone();
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        // The ticker sees the same queue and leaves this request to us.
        let revision = self.inner.player.read().snapshot.queue.revision;
        self.inner.autoplay.lock().asked = Some((play_gen, revision));
        tokio::spawn(async move {
            let songs = bg.similar_songs(std::slice::from_ref(&seed)).await;
            {
                let mut player = bg.inner.player.write();
                let still_wanted = player.snapshot.queue.radio_from.is_none()
                    && player.radio_seed().is_some_and(|track| track.id == seed);
                if !still_wanted {
                    return;
                }
                if let Ok(songs) = songs
                    && bg.append_new(&mut player, songs)
                {
                    drop(player);
                    bg.radio_changed();
                    return;
                }
            }
            bg.tell(
                "warn",
                "The radio for this song could not be loaded.",
                "この曲のラジオを読み込めませんでした。",
            );
        });
        Ok(self.current_snapshot())
    }

    /// Saves whether similar music follows the queue, and applies it at once.
    pub(super) fn switch_autoplay(&self, on: bool) -> BackendResult<QueueState> {
        {
            let _change = self.inner.output_change.lock();
            let _save = self.inner.config_save_lock.lock();
            let mut next = self.inner.config.read().clone();
            if next.autoplay_radio != on {
                next.autoplay_radio = on;
                self.inner.config_manager.save(&next).map_err(|error| {
                    BackendError::internal(format!("failed to save autoplay: {error}"))
                })?;
                let mut config = self.inner.config.write();
                next.eq = config.eq.clone();
                *config = next;
            }
        }
        self.apply_autoplay(on);
        let snap = self.current_snapshot();
        let queue = snap.queue.clone();
        self.emit_ws(WsEvent::State(snap));
        Ok(queue)
    }

    pub(super) fn apply_autoplay(&self, on: bool) {
        self.edit_music_queue(|player| player.set_autoplay_radio(on));
        self.inner.autoplay.lock().asked = None;
        self.persist_queue_best_effort();
        self.keep_music_going();
    }

    /// Asks for similar songs, starting with the first seed. Later seeds are asked only when
    /// the ones before them bring nothing much that is new.
    async fn similar_songs(&self, seeds: &[String]) -> Result<Vec<Track>, InnerTubeError> {
        let mut known = self.known_recordings(&self.inner.player.read());
        let hidden = self
            .inner
            .db
            .hidden_recommendation_ids()
            .unwrap_or_default();
        let mut found = Vec::new();
        let mut failure = None;
        for seed in seeds {
            match self.ask_radio(seed).await {
                Ok(mut songs) => {
                    self.filter_unplayable_tracks(&mut songs);
                    songs.retain(|song| {
                        !hidden.contains(&song.id) && known.insert(RecordingKey::of(song))
                    });
                    found.append(&mut songs);
                }
                Err(error) => failure = failure.or(Some(error)),
            }
            if found.len() >= ENOUGH {
                break;
            }
        }
        if let Some(error) = failure.filter(|_| found.is_empty()) {
            return Err(error);
        }
        found.truncate(TAIL_LEN);
        self.hydrate_tracks(&mut found);
        Ok(found)
    }

    fn known_recordings(&self, player: &PlayerEngineState) -> HashSet<RecordingKey> {
        let queue = player.snapshot.queue.items.iter();
        let mut known: HashSet<_> = queue.map(RecordingKey::of).collect();
        known.extend(self.inner.autoplay.lock().heard.iter().cloned());
        known
    }

    /// Appends what is still new to the queue as it is now. `false` when nothing was.
    fn append_new(&self, player: &mut PlayerEngineState, mut songs: Vec<Track>) -> bool {
        let mut known = self.known_recordings(player);
        songs.retain(|song| known.insert(RecordingKey::of(song)));
        let added = !songs.is_empty();
        player.append_radio(songs);
        added
    }

    fn radio_changed(&self) {
        self.persist_queue_best_effort();
        self.schedule_next_analysis();
        self.emit_ws(WsEvent::State(self.current_snapshot()));
    }
}

/// Songs whose radio may follow this queue, best first: the last one the listener chose, then
/// the last one lined up, then the one playing.
fn radio_seeds(player: &PlayerEngineState) -> Vec<String> {
    let mut seeds: Vec<String> = Vec::new();
    for track in [
        player.radio_seed(),
        player.snapshot.queue.items.last(),
        player.snapshot.current_track.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if track.source != MediaSource::Local && !seeds.contains(&track.id) {
            seeds.push(track.id.clone());
        }
    }
    seeds
}

#[cfg(test)]
mod tests {
    use rytm_core::{AppAxis, RepeatMode};
    use rytm_server::PlayRequest;

    use super::super::youtube::bench::{Bench, song};
    use super::*;

    async fn play(bench: &Bench, track: Track) {
        let request = PlayRequest {
            track: Some(track),
            ..Default::default()
        };
        bench.backend.play(request).await.unwrap();
    }

    fn radio_of(bench: &Bench, seed: &str, songs: Vec<Track>) {
        bench.youtube.radios.lock().insert(seed.into(), songs);
    }

    /// `prefix-0`, `prefix-1`, …: songs that are all different recordings.
    fn songs(prefix: &str, count: usize) -> Vec<Track> {
        (0..count)
            .map(|n| {
                let id = format!("{prefix}-{n}");
                song(&id, &format!("Song {id}"), "Someone", 2)
            })
            .collect()
    }

    fn queue(bench: &Bench) -> (Vec<String>, Option<usize>) {
        let queue = bench.backend.current_snapshot().queue;
        let ids = queue.items.into_iter().map(|track| track.id).collect();
        (ids, queue.radio_from)
    }

    fn playing(id: &'static str) -> impl Fn(&PlaybackSnapshot) -> bool {
        move |snap| {
            snap.status == PlaybackStatus::Playing
                && snap.position_ms > 0
                && snap
                    .current_track
                    .as_ref()
                    .is_some_and(|track| track.id == id)
        }
    }

    #[tokio::test]
    async fn music_goes_on_after_a_single_song() {
        let bench = Bench::new(2);
        let mut radio = vec![song("x", "Pick", "Me", 2)];
        // Another upload of the pick, as YouTube lists it for signed-in listeners.
        radio.push(song("x-video", "Pick 【MV】", "Me - Topic", 2));
        radio.extend(songs("r", 30));
        radio_of(&bench, "x", radio);

        play(&bench, song("x", "Pick", "Me", 2)).await;
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() > 1)
            .await;
        let (ids, radio_from) = queue(&bench);
        assert_eq!(radio_from, Some(1));
        assert_eq!(ids.len(), 1 + TAIL_LEN);
        assert_eq!(
            &ids[..3],
            ["x", "r-0", "r-1"],
            "the same recording is left out"
        );

        bench.until("the next song plays", playing("r-0")).await;
        assert_eq!(bench.youtube.asked_for("radio"), 1);
    }

    #[tokio::test]
    async fn what_was_queued_plays_first_and_its_last_song_leads_the_radio() {
        let bench = Bench::new(6);
        radio_of(&bench, "x", songs("from-x", 10));
        radio_of(&bench, "m", songs("from-m", 10));
        play(&bench, song("x", "X", "Me", 6)).await;
        bench
            .backend
            .play_next(song("m", "M", "Me", 6))
            .await
            .unwrap();
        bench
            .until("the radio follows", |snap| snap.queue.items.len() > 2)
            .await;
        let (ids, radio_from) = queue(&bench);
        assert_eq!(&ids[..3], ["x", "m", "from-m-0"]);
        assert_eq!(radio_from, Some(2));

        // A new pick brings its own radio and keeps what was queued.
        radio_of(&bench, "y", songs("from-y", 10));
        play(&bench, song("y", "Y", "Me", 6)).await;
        bench
            .until("a new radio follows", |snap| snap.queue.items.len() > 3)
            .await;
        assert_eq!(&queue(&bench).0[..3], ["x", "y", "m"]);
    }

    #[tokio::test]
    async fn songs_heard_earlier_in_the_session_do_not_come_back() {
        let bench = Bench::new(6);
        play(&bench, song("a", "Swallows", "Hara Noda", 6)).await;
        bench.backend.clear_queue().await.unwrap();
        let mut radio = vec![song("a-again", "Swallows", "Hara Noda", 6)];
        radio.extend(songs("r", 6));
        radio_of(&bench, "b", radio);
        play(&bench, song("b", "Largo", "Hara Noda", 6)).await;
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() > 1)
            .await;
        let (ids, _) = queue(&bench);
        assert_eq!(ids[1], "r-0");
        assert!(!ids.contains(&"a-again".to_owned()));
    }

    #[tokio::test]
    async fn a_radio_that_repeats_itself_moves_on_to_a_later_song() {
        let bench = Bench::new(6);
        radio_of(&bench, "x", songs("r", 3));
        radio_of(&bench, "r-2", songs("later", 10));
        play(&bench, song("x", "X", "Me", 6)).await;
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() == 4)
            .await;
        bench.backend.play_queue_index(2).await.unwrap();
        bench
            .until("the radio grows", |snap| snap.queue.items.len() > 4)
            .await;
        let (ids, radio_from) = queue(&bench);
        assert_eq!(&ids[..5], ["x", "r-0", "r-1", "r-2", "later-0"]);
        assert_eq!(radio_from, Some(1));
    }

    #[tokio::test]
    async fn a_radio_that_will_not_load_is_asked_twice_and_then_named() {
        let mut bench = Bench::new(2);
        *bench.youtube.no_radio.lock() = true;
        play(&bench, song("x", "X", "Me", 2)).await;
        bench.until("the song plays", playing("x")).await;
        bench
            .until("the music ends", |snap| {
                snap.status == PlaybackStatus::Stopped
            })
            .await;
        for tick in 1..=30 {
            bench.backend.ticker_step(tick).await;
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(bench.youtube.asked_for("radio"), 2);
        assert_eq!(
            bench.toasts(),
            ["キューの最後まで再生しました。接続できないため、似た曲を読み込めませんでした。"]
        );
    }

    #[tokio::test]
    async fn a_radio_that_hangs_does_not_hold_up_the_next_pick() {
        let bench = Bench::new(1);
        *bench.youtube.radio_hangs.lock() = true;
        play(&bench, song("x", "X", "Me", 1)).await;
        bench.until("the song plays", playing("x")).await;
        bench
            .until("the queue ran out", |snap| {
                snap.status == PlaybackStatus::Stopped
            })
            .await;
        let list = EnqueueRequest {
            tracks: songs("s", 3),
            play_now: Some(true),
            ..Default::default()
        };
        bench.backend.enqueue(list).await.unwrap();
        bench
            .until("the second song of the list plays", playing("s-1"))
            .await;
    }

    #[tokio::test]
    async fn a_restart_keeps_the_radio_that_was_asked_for_and_the_shuffled_order() {
        let bench = Bench::new(6);
        bench.backend.set_autoplay(false).await.unwrap();
        radio_of(&bench, "x", songs("r", 10));
        let asked_for = song("x", "X", "Me", 6);
        bench.backend.start_radio(asked_for).await.unwrap();
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() > 1)
            .await;
        let reopened = Bench::open(bench.dir.clone(), 1);
        assert_eq!(queue(&reopened), queue(&bench));
        assert!(!reopened.backend.current_snapshot().queue.autoplay_radio);
        drop(reopened);

        let list = EnqueueRequest {
            tracks: songs("s", 12),
            play_now: Some(true),
            shuffle: Some(true),
            ..Default::default()
        };
        bench.backend.enqueue(list).await.unwrap();
        bench.backend.next().await.unwrap();
        let around = |bench: &Bench| {
            let snap = bench.backend.current_snapshot();
            (snap.prev_track_id, snap.next_track_id)
        };
        let reopened = Bench::open(bench.dir.clone(), 1);
        assert_eq!(around(&reopened), around(&bench));
    }

    #[tokio::test]
    async fn a_radio_that_loads_on_the_second_try_keeps_the_music_going() {
        let mut bench = Bench::new(2);
        *bench.youtube.no_radio.lock() = true;
        radio_of(&bench, "x", songs("r", 6));
        play(&bench, song("x", "X", "Me", 2)).await;
        bench
            .until("the early try failed", |_| {
                bench.youtube.asked_for("radio") == 1
            })
            .await;
        *bench.youtube.no_radio.lock() = false;
        bench.until("the next song plays", playing("r-0")).await;
        assert!(bench.toasts().is_empty());
    }

    #[tokio::test]
    async fn autoplay_is_one_choice_for_the_whole_app_and_survives_a_restart() {
        let bench = Bench::new(6);
        radio_of(&bench, "x", songs("r", 10));
        play(&bench, song("x", "X", "Me", 6)).await;
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() > 1)
            .await;
        let off = bench.backend.set_autoplay(false).await.unwrap();
        assert!(!off.autoplay_radio);
        assert_eq!(off.items.len(), 1, "the songs still to come are gone");
        bench.backend.set_autoplay(false).await.unwrap();
        let asked = bench.youtube.asked_for("radio");
        for tick in 1..=30 {
            bench.backend.ticker_step(tick).await;
        }
        assert_eq!(bench.youtube.asked_for("radio"), asked);

        let reopened = Bench::open(bench.dir.clone(), 1);
        assert!(!reopened.backend.config_snapshot().autoplay_radio);
        assert!(!reopened.backend.current_snapshot().queue.autoplay_radio);
        reopened.backend.set_autoplay(true).await.unwrap();

        // A queue saved by an older version says "off" although nobody ever chose that.
        let mut old = reopened.backend.current_snapshot().queue;
        old.autoplay_radio = false;
        drop(reopened);
        bench.backend.inner.db.save_queue(&old).unwrap();
        let upgraded = Bench::open(bench.dir.clone(), 1);
        assert!(upgraded.backend.current_snapshot().queue.autoplay_radio);
    }

    #[tokio::test]
    async fn a_radio_that_was_asked_for_plays_even_with_autoplay_off() {
        let mut bench = Bench::new(6);
        bench.backend.set_autoplay(false).await.unwrap();
        radio_of(&bench, "x", songs("r", 10));
        play(&bench, song("before", "Before", "Me", 6)).await;
        let snap = bench
            .backend
            .start_radio(song("x", "X", "Me", 6))
            .await
            .unwrap();
        assert_eq!(snap.current_track.unwrap().id, "x");
        bench
            .until("the radio is lined up", |snap| snap.queue.items.len() > 1)
            .await;
        assert_eq!(&queue(&bench).0[..2], ["x", "r-0"]);
        assert_eq!(queue(&bench).1, Some(1));
        assert!(bench.toasts().is_empty());

        *bench.youtube.no_radio.lock() = true;
        bench
            .backend
            .start_radio(song("z", "Z", "Me", 6))
            .await
            .unwrap();
        let mut told = Vec::new();
        for _ in 0..100 {
            told = bench.toasts().to_vec();
            if !told.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(told, ["この曲のラジオを読み込めませんでした。"]);
    }

    #[tokio::test]
    async fn a_slow_answer_never_replaces_a_later_pick() {
        let bench = Bench::new(6);
        let late = |pick| EnqueueRequest {
            tracks: songs("late", 3),
            play_now: Some(true),
            shuffle: Some(true),
            pick: Some(pick),
            ..Default::default()
        };
        let current = || {
            let snap = bench.backend.current_snapshot();
            (snap.current_track.unwrap().id, snap.queue.shuffle)
        };
        let radio_click = bench.backend.begin_pick();
        play(&bench, song("x", "X", "Me", 6)).await;
        bench.backend.enqueue(late(radio_click)).await.unwrap();
        assert_eq!(current(), ("x".to_owned(), false));

        let first_click = bench.backend.begin_pick();
        let second_click = bench.backend.begin_pick();
        bench.backend.enqueue(late(first_click)).await.unwrap();
        assert_eq!(
            current().0,
            "x",
            "the listener clicked something else since"
        );
        // A song that only joins the queue is no new pick.
        bench
            .backend
            .play_next(song("m", "M", "Me", 6))
            .await
            .unwrap();
        bench.backend.enqueue(late(second_click)).await.unwrap();
        assert!(current().0.starts_with("late-"));
    }

    #[tokio::test]
    async fn a_list_that_loads_does_not_play_after_stop_or_a_change_to_the_video() {
        let bench = Bench::new(6);
        let backend = &bench.backend;
        let load_slowly = || {
            let click = backend.begin_pick();
            EnqueueRequest {
                tracks: songs("late", 3),
                play_now: Some(true),
                pick: Some(click),
                ..Default::default()
            }
        };
        play(&bench, song("x", "X", "Me", 6)).await;
        bench
            .until("the song plays", |snap| {
                snap.status == PlaybackStatus::Playing
            })
            .await;
        let late = load_slowly();
        backend.handoff(AppAxis::YouTube, None, None).await.unwrap();
        backend.enqueue(late).await.unwrap();
        assert_eq!(backend.current_snapshot().current_video.unwrap().id, "x");

        play(&bench, song("x", "X", "Me", 6)).await;
        let late = load_slowly();
        backend.stop_playback();
        backend.enqueue(late).await.unwrap();
        let snap = backend.current_snapshot();
        assert_eq!(snap.status, PlaybackStatus::Stopped);
        assert_eq!(snap.current_track.unwrap().id, "x");
    }

    #[tokio::test]
    async fn a_list_starts_where_it_was_clicked_and_anywhere_when_shuffled() {
        let bench = Bench::new(6);
        let list = |start_index, shuffle| EnqueueRequest {
            tracks: songs("s", 12),
            play_now: Some(true),
            start_index,
            shuffle,
            ..Default::default()
        };
        let clicked = bench.backend.enqueue(list(Some(6), None)).await.unwrap();
        assert_eq!((clicked.current_index, clicked.items.len()), (Some(6), 12));
        let plain = bench.backend.enqueue(list(None, None)).await.unwrap();
        assert_eq!(plain.current_index, Some(0));
        let mut starts = HashSet::new();
        for _ in 0..30 {
            let shuffled = bench.backend.enqueue(list(None, Some(true))).await.unwrap();
            starts.insert(shuffled.current_index);
        }
        assert!(starts.len() > 4, "{starts:?}");
        let clicked = bench
            .backend
            .enqueue(list(Some(3), Some(true)))
            .await
            .unwrap();
        assert_eq!(clicked.current_index, Some(3));
    }

    #[tokio::test]
    async fn repeating_the_queue_never_asks_for_a_radio() {
        let bench = Bench::new(6);
        bench
            .backend
            .enqueue(EnqueueRequest {
                tracks: songs("s", 1),
                play_now: Some(true),
                repeat: Some(RepeatMode::All),
                ..Default::default()
            })
            .await
            .unwrap();
        bench
            .until("the song plays", |snap| snap.position_ms > 300)
            .await;
        assert_eq!(bench.youtube.asked_for("radio"), 0);
    }

    #[tokio::test]
    async fn autoplay_save_failure_leaves_config_uncommitted_and_readers_unblocked() {
        let bench = Bench::new(6);
        {
            let _save = bench.backend.inner.config_save_lock.lock();
            assert!(bench.backend.inner.config.try_read().is_some());
        }
        let path = bench.dir.join("config.toml");
        if path.is_file() {
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::create_dir(&path).unwrap();
        assert!(bench.backend.set_autoplay(false).await.is_err());
        assert!(bench.backend.config_snapshot().autoplay_radio);
        assert!(bench.backend.current_snapshot().queue.autoplay_radio);
    }
}
