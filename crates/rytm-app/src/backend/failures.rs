//! What happens when a song cannot be played.
//!
//! * The connection is down: the song and its position are held, and it goes on by itself.
//! * This upload cannot be played: the same recording under another ID plays in its place, or
//!   the song is skipped. Another song never takes its place unasked.
//! * YouTube asks for a bot check: the music pauses and the listener learns why.
//! * Something else broke: the song starts once more where it stopped, then it is skipped.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use rytm_core::recording::can_stand_in;
use rytm_core::state::Advance;
use rytm_core::{MediaSource, PlaybackSnapshot, PlaybackStatus, Track, WsEvent};
use rytm_innertube::{InnerTubeError, ResolvedStream};
use rytm_server::{BackendError, BoxedFut};

use super::{
    Checkpoint, LiveBackend, Locale, MAX_CONSECUTIVE_SKIP_FAILURES, MidtrackRetry, Turn,
    map_innertube_err,
};

/// How long a stream may take to resolve before the connection itself comes under suspicion.
const SLOW_START: Duration = Duration::from_secs(4);
/// The longest pause between two looks at the connection. A look costs next to nothing, and
/// this is how long the listener waits for music after the network is back.
const LONGEST_WAIT_SECS: u64 = 5;
/// After this long nobody is waiting for the song any more, so it stays paused.
const HOLD_LIMIT: Duration = Duration::from_secs(30 * 60);
/// A gap this long between two ticks means that the computer was asleep.
const SLEPT_FOR: Duration = Duration::from_secs(60);
/// How long a song found unplayable while preparing it needs no second look.
const GONE_FOR: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlayFailure {
    /// YouTube did not answer. The song itself may be fine.
    Offline,
    /// This upload cannot be played here: removed, blocked, or for members only.
    Unplayable,
    /// YouTube wants this connection to show that it is no bot.
    BotCheck,
    /// A local file is not where it was.
    FileMissing,
    /// The stream or file failed in some other way.
    Broken,
}

impl PlayFailure {
    fn of(error: &InnerTubeError) -> Self {
        if matches!(error, InnerTubeError::BotCheck) {
            return Self::BotCheck;
        }
        if error.is_unreachable() {
            return Self::Offline;
        }
        let text = error.to_string().to_ascii_lowercase();
        let says_no = [
            "music premium",
            "members",
            "unplayable",
            "no playable stream",
            "login_required",
            "requires payment",
            "sign in",
        ];
        if says_no.iter().any(|reason| text.contains(reason)) {
            Self::Unplayable
        } else {
            Self::Broken
        }
    }
}

/// Passes on what says nothing about the song: with no connection, or a bot check, another
/// upload might still play later.
fn about_the_connection(error: &InnerTubeError) -> Result<(), PlayFailure> {
    match PlayFailure::of(error) {
        failure @ (PlayFailure::Offline | PlayFailure::BotCheck) => Err(failure),
        _ => Ok(()),
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    held: Option<Held>,
    stand_ins: HashMap<String, StandIn>,
    gone: HashMap<String, Instant>,
}

struct Held {
    track_id: String,
    position_ms: u64,
    tries: u32,
    since: SystemTime,
}

/// Another upload of a song whose own upload cannot be played.
struct StandIn {
    audio_id: String,
    told: bool,
}

impl LiveBackend {
    /// A message for the listener, in their language.
    pub(super) fn tell(&self, level: &str, en: impl Into<String>, ja: impl Into<String>) {
        self.emit_ws(WsEvent::Toast {
            level: level.to_owned(),
            message: match self.resolved_locale() {
                Locale::En => en.into(),
                Locale::Ja => ja.into(),
            },
        });
    }

    /// The upload whose audio plays for this track: nearly always its own.
    pub(super) fn audio_id(&self, track_id: &str) -> String {
        let recovery = self.inner.recovery.lock();
        let stand_in = recovery.stand_ins.get(track_id);
        stand_in
            .map_or(track_id, |stand_in| &stand_in.audio_id)
            .to_owned()
    }

    /// Says once that another upload is playing. Called when the song starts, because it may
    /// have been prepared long before.
    pub(super) fn announce_stand_in(&self, track: &Track) {
        let mut recovery = self.inner.recovery.lock();
        let Some(stand_in) = recovery.stand_ins.get_mut(&track.id) else {
            return;
        };
        if std::mem::replace(&mut stand_in.told, true) {
            return;
        }
        drop(recovery);
        self.tell(
            "info",
            format!(
                "“{}” is unavailable, so another upload of the same song is playing.",
                track.title
            ),
            format!(
                "「{}」は再生できないため、同じ曲の別の音源を再生しています。",
                track.title
            ),
        );
    }

    /// Finds the audio for a song: its own upload, or the same recording under another ID.
    /// Returns the ID the audio came from.
    pub(super) async fn resolve_song(
        &self,
        track: &Track,
    ) -> Result<(String, ResolvedStream), PlayFailure> {
        let audio_id = self.audio_id(&track.id);
        let known_gone = {
            let recovery = self.inner.recovery.lock();
            let found_at = recovery.gone.get(&track.id);
            found_at.is_some_and(|at| at.elapsed() < GONE_FOR)
        };
        if known_gone && audio_id == track.id {
            return Err(PlayFailure::Unplayable);
        }
        let failure = match self.ask_audio(&audio_id).await {
            Ok(stream) => return Ok((audio_id, stream)),
            Err(error) => {
                let failure = PlayFailure::of(&error);
                tracing::warn!(track_id = %track.id, %audio_id, %error, ?failure, "song did not resolve");
                failure
            }
        };
        if failure != PlayFailure::Unplayable {
            return Err(failure);
        }
        self.mark_unplayable(&audio_id);
        self.inner.recovery.lock().stand_ins.remove(&track.id);
        if let Some(stand_in) = self.find_stand_in(track).await? {
            match self.ask_audio(&stand_in.id).await {
                Ok(stream) => {
                    tracing::info!(track_id = %track.id, audio_id = %stand_in.id, "another upload stands in");
                    self.inner.recovery.lock().stand_ins.insert(
                        track.id.clone(),
                        StandIn {
                            audio_id: stand_in.id.clone(),
                            told: false,
                        },
                    );
                    return Ok((stand_in.id, stream));
                }
                Err(error) => about_the_connection(&error)?,
            }
        }
        let mut recovery = self.inner.recovery.lock();
        recovery.gone.insert(track.id.clone(), Instant::now());
        Err(PlayFailure::Unplayable)
    }

    /// Like [`Self::resolve_song`], but notices a dead connection within seconds instead of
    /// waiting for every request to time out.
    pub(super) async fn resolve_song_now(
        &self,
        track: &Track,
    ) -> Result<(String, ResolvedStream), PlayFailure> {
        self.innertube().forget_bot_check(Duration::ZERO);
        let resolve = self.resolve_song(track);
        tokio::pin!(resolve);
        let outcome = tokio::select! {
            outcome = &mut resolve => outcome,
            () = tokio::time::sleep(SLOW_START) => {
                if !self.youtube_answers().await {
                    return Err(PlayFailure::Offline);
                }
                resolve.await
            }
        };
        match outcome {
            // The host of this one stream is down, and waiting for the connection would never
            // end. Other songs come from other hosts.
            Err(PlayFailure::Offline) if self.youtube_answers().await => Err(PlayFailure::Broken),
            outcome => outcome,
        }
    }

    async fn find_stand_in(&self, track: &Track) -> Result<Option<Track>, PlayFailure> {
        let title = track.title.trim();
        let artist = track.artist.trim();
        if title.is_empty() || artist.is_empty() {
            return Ok(None);
        }
        let results = match self.ask_songs(&format!("{title} {artist}")).await {
            Ok(results) => results,
            Err(error) => return about_the_connection(&error).map(|()| None),
        };
        let mut wanted = track.clone();
        if wanted.duration_ms == 0 {
            // Some shelves give no length. The search often lists the upload itself with one.
            let listed = results.iter().find(|result| result.id == track.id);
            wanted.duration_ms = listed.map_or(0, |listed| listed.duration_ms);
        }
        let unplayable = self.inner.unplayable_ids.read();
        Ok(results.into_iter().find(|candidate| {
            can_stand_in(&wanted, candidate) && !unplayable.contains(&candidate.id)
        }))
    }

    fn mark_unplayable(&self, id: &str) {
        if !self.innertube().is_premium() {
            self.inner.unplayable_ids.write().insert(id.to_owned());
        }
    }

    /// Decides what follows after the song of the playback `play_gen` failed where the player
    /// shows it.
    pub(super) fn song_failed(
        &self,
        track: Track,
        failure: PlayFailure,
        play_gen: u64,
    ) -> BoxedFut<'_, ()> {
        Box::pin(async move {
            if failure == PlayFailure::BotCheck {
                self.pause_for_bot_check(&track, play_gen);
                return;
            }
            let position_ms = {
                let player = self.inner.player.read();
                if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                    return;
                }
                player.snapshot.position_ms
            };
            let streamed = track.source != MediaSource::Local;
            if streamed
                && failure == PlayFailure::Broken
                && self.first_break(&track.id, position_ms)
            {
                self.evict_broken_cache(&track.id);
                self.reload_song(play_gen).await;
                return;
            }
            let offline = failure == PlayFailure::Offline
                || (streamed && failure == PlayFailure::Broken && !self.youtube_answers().await);
            if offline {
                self.hold_song(&track.id, play_gen).await;
            } else {
                self.skip_song(&track, failure, play_gen).await;
            }
        })
    }

    /// Every other song would get the same answer, and every question makes YouTube more
    /// suspicious. So the song waits, with its position, until the listener presses Play.
    fn pause_for_bot_check(&self, track: &Track, play_gen: u64) {
        let position_ms = {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return;
            }
            // The engine would go on reporting the error it stopped with.
            self.inner.audio.stop();
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            player.set_status(PlaybackStatus::Paused);
            player.snapshot.position_ms
        };
        tracing::warn!(track_id = %track.id, "YouTube asks for a bot check; the music waits");
        self.checkpoint_playback(Checkpoint::Seek {
            position_ms,
            generation: play_gen,
        });
        self.publish_state();
        let (en, ja) = self.bot_check_message();
        self.tell("warn", en, ja);
    }

    fn bot_check_message(&self) -> (&'static str, &'static str) {
        if self.innertube().is_authenticated() {
            (
                "YouTube has stopped playback on this connection for now. Please try again in a while.",
                "YouTube が、この回線からの再生を一時的に止めています。しばらく待ってから再生してください。",
            )
        } else {
            (
                "YouTube has stopped playback on this connection for now. Sign in, or try again in a while.",
                "YouTube が、この回線からの再生を一時的に止めています。ログインするか、しばらく待ってから再生してください。",
            )
        }
    }

    /// What a page says when YouTube gave it no stream.
    pub(super) fn stream_error(&self, error: InnerTubeError) -> BackendError {
        if !matches!(error, InnerTubeError::BotCheck) {
            return map_innertube_err(error);
        }
        let (en, ja) = self.bot_check_message();
        let message = match self.resolved_locale() {
            Locale::En => en,
            Locale::Ja => ja,
        };
        BackendError::Upstream(message.to_owned())
    }

    /// Whether this is the first time the song broke since it last played for a while.
    fn first_break(&self, track_id: &str, position_ms: u64) -> bool {
        let mut retry = self.inner.midtrack_retry.lock();
        let first = retry.as_ref().is_none_or(|last| last.media_id != track_id);
        if first {
            *retry = Some(MidtrackRetry {
                media_id: track_id.to_owned(),
                position_ms,
            });
        }
        first
    }

    /// A cached file that just failed would fail again, so the next try streams the song.
    pub(super) fn evict_broken_cache(&self, track_id: &str) {
        if !self.inner.player.read().snapshot.cache_hit {
            return;
        }
        let audio_id = self.audio_id(track_id);
        if let Err(error) = self.inner.cache.read().evict(&audio_id) {
            tracing::warn!(%audio_id, %error, "could not drop a broken cached file");
        }
    }

    /// Keeps the song and its position on screen and starts it again once YouTube answers.
    /// Any other action of the listener ends the wait. A pause keeps the position for Play.
    async fn hold_song(&self, track_id: &str, play_gen: u64) {
        let position_ms = {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return;
            }
            // The engine would go on reporting the error it stopped with.
            self.inner.audio.stop();
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            if player.snapshot.status != PlaybackStatus::Paused {
                player.set_status(PlaybackStatus::Loading);
            }
            player.snapshot.position_ms
        };
        let (tries, since) = {
            let mut recovery = self.inner.recovery.lock();
            let held = recovery
                .held
                .take()
                .filter(|held| held.track_id == track_id);
            let held = recovery.held.insert(held.unwrap_or_else(|| Held {
                track_id: track_id.to_owned(),
                position_ms,
                tries: 0,
                since: SystemTime::now(),
            }));
            held.position_ms = position_ms;
            held.tries += 1;
            (held.tries, held.since)
        };
        self.checkpoint_playback(Checkpoint::Seek {
            position_ms,
            generation: play_gen,
        });
        self.publish_state();
        if tries == 1 {
            tracing::warn!(%track_id, position_ms, "connection lost; holding the song");
            self.tell(
                "warn",
                "No connection. The music goes on by itself once it is back.",
                "接続できません。つながると、続きから自動で再生します。",
            );
        }
        for wait in (tries - 1..).map(|n| (1 << n.min(4)).min(LONGEST_WAIT_SECS)) {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen
                || self.inner.player.read().snapshot.status != PlaybackStatus::Loading
            {
                return;
            }
            if since.elapsed().is_ok_and(|held_for| held_for > HOLD_LIMIT) {
                self.pause_playback(None);
                return;
            }
            if self.youtube_answers().await {
                break;
            }
        }
        self.reload_song(play_gen).await;
    }

    /// Nobody expects sound from a computer that just woke up, so music from before stays
    /// paused where it was. `gap` is the time since the previous tick.
    pub(super) fn notice_sleep(&self, gap: Duration) {
        let status = self.inner.player.read().snapshot.status.clone();
        let active = matches!(status, PlaybackStatus::Playing | PlaybackStatus::Loading);
        if active && gap >= SLEPT_FOR {
            tracing::info!(?gap, "paused after sleep");
            self.pause_playback(None);
        }
    }

    /// Once a song has played on for a while, its next interruption is a new one.
    pub(super) fn note_progress(&self, track_id: &str, position_ms: u64) {
        const SETTLED_MS: u64 = 10_000;
        let settled = |other: &str, since_ms: u64| {
            other != track_id || position_ms.saturating_sub(since_ms) >= SETTLED_MS
        };
        let mut retry = self.inner.midtrack_retry.lock();
        *retry = retry
            .take()
            .filter(|last| !settled(&last.media_id, last.position_ms));
        drop(retry);
        let mut recovery = self.inner.recovery.lock();
        recovery.held = recovery
            .held
            .take()
            .filter(|held| !settled(&held.track_id, held.position_ms));
    }

    /// The listener started something: earlier interruptions no longer count.
    pub(super) fn forget_interruptions(&self) {
        *self.inner.midtrack_retry.lock() = None;
        self.inner.recovery.lock().held = None;
    }

    async fn skip_song(&self, track: &Track, failure: PlayFailure, play_gen: u64) {
        let failures = &self.inner.consecutive_skip_failures;
        let mut gives_up = false;
        let turn = self.take_turn(Some(play_gen), |player| {
            gives_up = failures.fetch_add(1, Ordering::AcqRel) + 1 >= MAX_CONSECUTIVE_SKIP_FAILURES;
            if gives_up {
                return Some(Turn::End);
            }
            // To repeat a song that cannot be played leads nowhere.
            Some(match player.next() {
                Advance::Restarted => Turn::End,
                advance => Turn::after(advance, player),
            })
        });
        let Some(turn) = turn else { return };
        if matches!(turn.0, Turn::End) {
            failures.store(0, Ordering::Release);
            self.inner
                .pending_pause_while_loading
                .store(false, Ordering::Release);
        }
        if gives_up {
            self.reset_music_recovery();
            self.announce(turn.1, || self.stop_waveform_pipeline());
            self.publish_state();
            self.tell(
                "warn",
                "Playback stopped: five songs in a row could not be played.",
                "再生できない曲が5曲続いたため、停止しました。",
            );
            return;
        }
        let title = &track.title;
        let (en, ja) = match failure {
            PlayFailure::FileMissing => (
                format!("The file of “{title}” is missing."),
                format!("「{title}」のファイルが見つかりません。"),
            ),
            PlayFailure::Unplayable => (
                format!("“{title}” is not available here."),
                format!("「{title}」は現在再生できません。"),
            ),
            PlayFailure::Offline | PlayFailure::Broken | PlayFailure::BotCheck => (
                format!("“{title}” could not be played."),
                format!("「{title}」を再生できませんでした。"),
            ),
        };
        if matches!(turn.0, Turn::End) {
            self.tell("warn", en, ja);
        } else {
            self.tell(
                "warn",
                format!("{en} Playing the next song."),
                format!("{ja}次の曲を再生します。"),
            );
        }
        self.persist_queue_best_effort();
        self.publish_state();
        self.follow(turn).await;
    }

    /// Sends the current state to every client and to Windows.
    pub(super) fn publish_state(&self) -> PlaybackSnapshot {
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.maybe_update_discord(&snap);
        self.emit_ws(WsEvent::State(snap.clone()));
        snap
    }
}

#[cfg(test)]
mod tests {
    use rytm_server::{EnqueueRequest, PlayRequest, RytmBackend};

    use super::super::youtube::bench::{Bench, silent_wav, song};
    use super::*;

    async fn play_list(bench: &Bench, tracks: Vec<Track>) {
        let request = EnqueueRequest {
            tracks,
            play_now: Some(true),
            ..Default::default()
        };
        bench.backend.enqueue(request).await.unwrap();
    }

    fn queue_ids(bench: &Bench) -> Vec<String> {
        let queue = bench.backend.current_snapshot().queue;
        queue.items.into_iter().map(|track| track.id).collect()
    }

    #[tokio::test]
    async fn an_outage_holds_the_song_and_its_position_until_the_network_is_back() {
        let mut bench = Bench::new(6);
        *bench.youtube.offline.lock() = true;
        play_list(
            &bench,
            vec![song("one", "One", "A", 6), song("two", "Two", "B", 6)],
        )
        .await;
        bench.backend.seek(2_000).await.unwrap();
        bench.backend.resume().await.unwrap();
        bench
            .until("the song is held", |_| {
                bench.youtube.asked_for("audio one") >= 2
            })
            .await;
        tokio::time::sleep(Duration::from_millis(1_300)).await;
        bench.backend.ticker_step(1).await;

        let held = bench.backend.current_snapshot();
        assert_eq!(held.status, PlaybackStatus::Loading);
        assert_eq!(held.position_ms, 2_000);
        assert_eq!(held.queue.current_index, Some(0));
        assert!(bench.backend.inner.unplayable_ids.read().is_empty());
        assert_eq!(
            bench.youtube.asked_for("audio two"),
            0,
            "the queue waits too"
        );
        let (_, saved_position) = bench
            .backend
            .inner
            .db
            .load_queue_with_position()
            .unwrap()
            .unwrap();
        assert_eq!(saved_position, 2_000);

        *bench.youtube.offline.lock() = false;
        bench
            .until("the song goes on", |snap| {
                snap.status == PlaybackStatus::Playing && snap.position_ms > 2_100
            })
            .await;
        assert_eq!(
            bench.backend.current_snapshot().queue.current_index,
            Some(0)
        );
        let toasts = bench.toasts();
        assert!(
            toasts.iter().all(|toast| toast.contains("自動で再生")),
            "{toasts:?}"
        );
        assert!((1..=2).contains(&toasts.len()), "{toasts:?}");
    }

    #[tokio::test]
    async fn a_dead_stream_host_costs_one_song_and_not_the_evening() {
        let mut bench = Bench::new(6);
        bench.youtube.dead_hosts.lock().insert("one".into());
        play_list(
            &bench,
            vec![song("one", "One", "A", 6), song("two", "Two", "B", 6)],
        )
        .await;
        bench
            .until("the next song plays", |snap| {
                snap.queue.current_index == Some(1) && snap.status == PlaybackStatus::Playing
            })
            .await;
        assert_eq!(
            bench.youtube.asked_for("audio one"),
            2,
            "it gets a second chance"
        );
        assert!(
            bench.backend.inner.unplayable_ids.read().is_empty(),
            "nothing was said about the song itself"
        );
        assert_eq!(
            bench.toasts(),
            ["「One」を再生できませんでした。次の曲を再生します。"]
        );
    }

    #[tokio::test]
    async fn a_bot_check_pauses_the_music_and_asks_youtube_only_once() {
        let mut bench = Bench::new(6);
        let ids = ["one", "two", "three"];
        bench.youtube.bot_check.lock().extend(ids.map(String::from));
        let songs = ids.map(|id| song(id, id, "A", 6));
        play_list(&bench, songs.to_vec()).await;
        bench
            .until("the music waits", |snap| {
                snap.status == PlaybackStatus::Paused
            })
            .await;
        for tick in 1..=40 {
            bench.backend.ticker_step(tick).await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let snap = bench.backend.current_snapshot();
        assert_eq!(snap.status, PlaybackStatus::Paused);
        assert_eq!(snap.queue.current_index, Some(0), "no song is given up");
        assert_eq!(bench.youtube.asked_for("audio"), 1);
        assert!(bench.backend.inner.unplayable_ids.read().is_empty());
        assert_eq!(
            bench.toasts(),
            ["YouTube が、この回線からの再生を一時的に止めています。ログインするか、しばらく待ってから再生してください。"]
        );

        bench.youtube.bot_check.lock().clear();
        bench.backend.resume().await.unwrap();
        bench
            .until("Play goes on with the same song", |snap| {
                snap.queue.current_index == Some(0)
                    && snap.status == PlaybackStatus::Playing
                    && snap.position_ms > 100
            })
            .await;
    }

    #[tokio::test]
    async fn a_bot_check_for_the_stand_in_is_about_the_connection_too() {
        let bench = Bench::new(6);
        bench.youtube.gone.lock().insert("gone".into());
        bench.youtube.bot_check.lock().insert("same".into());
        *bench.youtube.songs.lock() = vec![song("same", "斜陽", "ヨルシカ", 201)];
        play_list(
            &bench,
            vec![
                song("gone", "斜陽", "ヨルシカ", 201),
                song("two", "Two", "B", 6),
            ],
        )
        .await;
        bench
            .until("the music waits", |snap| {
                snap.status == PlaybackStatus::Paused
            })
            .await;
        let snap = bench.backend.current_snapshot();
        assert_eq!(snap.queue.current_index, Some(0));
        assert_eq!(bench.youtube.asked_for("audio two"), 0);
    }

    #[tokio::test]
    async fn a_seek_while_the_song_loads_decides_where_it_starts() {
        for outage in [false, true] {
            let bench = Bench::new(6);
            *bench.youtube.streams_hang.lock() = !outage;
            *bench.youtube.offline.lock() = outage;
            play_list(&bench, vec![song("one", "One", "A", 6)]).await;
            if outage {
                bench
                    .until("the song is held", |_| {
                        bench.backend.inner.recovery.lock().held.is_some()
                    })
                    .await;
            }
            bench.backend.seek(3_000).await.unwrap();
            *bench.youtube.streams_hang.lock() = false;
            *bench.youtube.offline.lock() = false;
            bench
                .until("the song plays", |snap| {
                    snap.status == PlaybackStatus::Playing && snap.position_ms > 0
                })
                .await;
            let position_ms = bench.backend.current_snapshot().position_ms;
            assert!(position_ms >= 3_000, "outage={outage}: {position_ms}");
        }
    }

    #[tokio::test]
    async fn a_pause_during_an_outage_stays_a_pause() {
        let bench = Bench::new(6);
        *bench.youtube.offline.lock() = true;
        play_list(&bench, vec![song("one", "One", "A", 6)]).await;
        bench
            .until("the song is held", |_| {
                bench.youtube.asked_for("audio one") > 0
            })
            .await;
        bench.backend.pause().await.unwrap();
        *bench.youtube.offline.lock() = false;
        let asked = bench.youtube.asked_for("audio");
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert_eq!(
            bench.backend.current_snapshot().status,
            PlaybackStatus::Paused
        );
        assert_eq!(bench.youtube.asked_for("audio"), asked);
        bench.backend.resume().await.unwrap();
        bench
            .until("Play works again", |snap| {
                snap.status == PlaybackStatus::Playing && snap.position_ms > 100
            })
            .await;
    }

    #[tokio::test]
    async fn an_unavailable_song_plays_from_another_upload_of_the_same_recording() {
        let mut bench = Bench::new(6);
        let wanted = song("gone", "斜陽", "ヨルシカ", 201);
        bench.youtube.gone.lock().insert("gone".into());
        *bench.youtube.songs.lock() = vec![
            song("live", "斜陽 (Live)", "ヨルシカ", 201),
            song("cover", "斜陽", "歌ってみた太郎", 201),
            song("long", "斜陽", "ヨルシカ", 260),
            song("same", "斜陽", "ヨルシカ - Topic", 203),
        ];
        play_list(&bench, vec![wanted.clone(), song("two", "Two", "B", 6)]).await;
        bench
            .until("the song plays", |snap| {
                snap.status == PlaybackStatus::Playing && snap.position_ms > 100
            })
            .await;
        let snap = bench.backend.current_snapshot();
        assert_eq!(snap.current_track.as_ref().unwrap().id, "gone");
        assert_eq!(
            snap.queue.items[0].title, wanted.title,
            "the queue keeps the pick"
        );
        assert_eq!(queue_ids(&bench), ["gone", "two"]);
        assert_eq!(bench.youtube.asked_for("audio same"), 1);
        for wrong in ["live", "cover", "long"] {
            assert_eq!(bench.youtube.asked_for(&format!("audio {wrong}")), 0);
        }
        assert_eq!(bench.toasts().len(), 1);
        assert!(bench.toasts()[0].contains("「斜陽」"));

        // The answer is remembered, so the next play does not search again.
        bench.backend.play_queue_index(0).await.unwrap();
        bench
            .until("it plays again", |snap| {
                snap.status == PlaybackStatus::Playing && snap.position_ms > 100
            })
            .await;
        assert_eq!(bench.youtube.asked_for("songs"), 1);
        assert_eq!(bench.toasts().len(), 1);
    }

    #[tokio::test]
    async fn an_unavailable_song_is_skipped_by_name_when_only_other_versions_exist() {
        let mut bench = Bench::new(6);
        bench.youtube.gone.lock().insert("gone".into());
        *bench.youtube.songs.lock() = vec![song("live", "踊り子 (Live)", "Vaundy", 232)];
        play_list(
            &bench,
            vec![
                song("gone", "踊り子", "Vaundy", 232),
                song("two", "Two", "B", 6),
            ],
        )
        .await;
        bench
            .until("the next song plays", |snap| {
                snap.queue.current_index == Some(1) && snap.status == PlaybackStatus::Playing
            })
            .await;
        assert_eq!(
            queue_ids(&bench),
            ["gone", "two"],
            "the skipped song stays in the queue"
        );
        assert_eq!(bench.youtube.asked_for("audio live"), 0);
        assert_eq!(
            bench.toasts(),
            ["「踊り子」は現在再生できません。次の曲を再生します。"]
        );
        assert!(bench.backend.inner.unplayable_ids.read().contains("gone"));
    }

    #[tokio::test]
    async fn a_broken_cached_file_is_dropped_and_the_song_streams() {
        let bench = Bench::new(6);
        let cache = |id: &str, bytes: &[u8]| {
            let cache = bench.backend.inner.cache.read();
            cache
                .write_cached_bytes(id, "wav", "audio/wav", bytes)
                .unwrap();
        };
        cache("one", b"not audio at all");
        cache("two", &silent_wav(6));
        play_list(
            &bench,
            vec![song("one", "One", "A", 6), song("two", "Two", "B", 6)],
        )
        .await;
        bench
            .until("the song plays from the stream", |snap| {
                snap.status == PlaybackStatus::Playing && snap.position_ms > 100
            })
            .await;
        assert_eq!(
            bench.backend.current_snapshot().queue.current_index,
            Some(0)
        );
        assert_eq!(bench.youtube.asked_for("audio one"), 1);

        // A stall is the fault of the output, so a good cached file is used again.
        bench.backend.play_queue_index(1).await.unwrap();
        let playing = |snap: &rytm_core::PlaybackSnapshot| {
            snap.status == PlaybackStatus::Playing && snap.position_ms > 100
        };
        bench.until("the cached song plays", playing).await;
        bench.backend.seek(1_000).await.unwrap();
        let play_gen = bench.backend.inner.play_generation.load(Ordering::Acquire);
        bench.backend.reload_song(play_gen).await;
        bench
            .until("it goes on from the cache", |snap| {
                snap.cache_hit && snap.status == PlaybackStatus::Playing && snap.position_ms > 1_000
            })
            .await;
        assert_eq!(bench.youtube.asked_for("audio two"), 0);
    }

    #[tokio::test]
    async fn one_pick_that_cannot_play_ends_quietly() {
        let mut bench = Bench::new(6);
        bench.backend.inner.player.write().set_autoplay_radio(false);
        bench.youtube.gone.lock().insert("gone".into());
        let request = PlayRequest {
            track: Some(song("gone", "踊り子", "Vaundy", 232)),
            ..Default::default()
        };
        bench.backend.play(request).await.unwrap();
        bench
            .until("it stops", |snap| snap.status == PlaybackStatus::Stopped)
            .await;
        assert_eq!(bench.toasts(), ["「踊り子」は現在再生できません。"]);
    }

    #[tokio::test]
    async fn music_stays_paused_when_the_computer_wakes_up() {
        let bench = Bench::new(6);
        play_list(&bench, vec![song("one", "One", "A", 6)]).await;
        bench
            .until("the song plays", |snap| snap.position_ms > 100)
            .await;
        bench.backend.notice_sleep(Duration::from_millis(900));
        assert_eq!(
            bench.backend.current_snapshot().status,
            PlaybackStatus::Playing
        );
        bench.backend.notice_sleep(Duration::from_secs(3_600));
        let paused = bench.backend.current_snapshot();
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert!(paused.position_ms > 0);
    }

    #[test]
    fn only_a_clear_no_marks_a_song_unplayable() {
        let no_stream = |detail: &str| InnerTubeError::NoStream(detail.into());
        for (error, expected) in [
            (
                no_stream("a (UNPLAYABLE: Video unavailable)"),
                PlayFailure::Unplayable,
            ),
            (
                no_stream("a (LOGIN_REQUIRED: This video is private)"),
                PlayFailure::Unplayable,
            ),
            (
                no_stream("a (ERROR: Available to Music Premium members)"),
                PlayFailure::Unplayable,
            ),
            (InnerTubeError::BotCheck, PlayFailure::BotCheck),
            (InnerTubeError::HttpStatus(403), PlayFailure::Broken),
            (InnerTubeError::HttpStatus(503), PlayFailure::Offline),
            (
                InnerTubeError::Unreachable("dns".into()),
                PlayFailure::Offline,
            ),
        ] {
            assert_eq!(PlayFailure::of(&error), expected, "{error}");
        }
    }
}
