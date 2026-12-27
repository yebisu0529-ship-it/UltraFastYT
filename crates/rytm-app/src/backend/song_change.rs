//! Changes what plays.
//!
//! What the player shows and the playback it belongs to (`play_generation`) change in one step,
//! under the player lock. Whatever takes longer, such as asking for the stream or opening it,
//! carries the generation along and stops mattering once another song has the player. So two
//! clicks in the same instant, or a song that ends just as another is picked, leave one song on
//! screen, and that song is the one that sounds.
//!
//! Locks are taken in this order: `gapless_state`, then `player`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rytm_audio::{AudioError, AudioInput};
use rytm_core::state::{Advance, NextOutcome, PlayerEngineState};
use rytm_core::{AppAxis, MediaSource, PlaybackStatus, Track, WsEvent};
use rytm_server::BoxedFut;

use super::{
    GaplessState, LiveBackend, PlayFailure, WaveformCaptureMode, drop_silent_loop,
    format_codec_info,
};

/// Who asks for a song change.
#[derive(Clone, Copy)]
pub(super) enum By {
    /// The listener, whatever plays at that moment.
    Listener,
    /// The listener, who wants this playback to go on.
    ListenerOn(u64),
    /// This playback itself: its song ended, broke off or was held up.
    Playback(u64),
}

/// What a step in the queue leads to.
pub(super) enum Turn {
    /// This song starts, so many milliseconds into it.
    Start(Track, u64),
    /// Like `Start`, but the song waits there for Play.
    Cue(Track, u64),
    /// The song that is on starts over.
    Rewind(Track),
    /// Nothing is left to play.
    End,
}

impl Turn {
    /// The turn that `advance` led to in `player`.
    pub(super) fn after(advance: Advance, player: &PlayerEngineState) -> Self {
        match (advance, player.snapshot.current_track.clone()) {
            (Advance::Advanced, Some(track)) => Self::Start(track, 0),
            (Advance::Restarted, Some(track)) => Self::Rewind(track),
            _ => Self::End,
        }
    }
}

/// A song that is ready to play.
pub(super) struct LoadedSong {
    pub input: AudioInput,
    pub codec: String,
    pub loudness: Option<f32>,
    pub cached: bool,
}

impl LiveBackend {
    /// Changes what plays, if `step` finds something to change. Returns the turn and the
    /// generation it goes by, for [`Self::follow`].
    ///
    /// Once something else has the player, a step for an earlier playback is out of date and
    /// does nothing. A pause of the listener outlasts every change that they did not ask for.
    pub(super) fn take_turn(
        &self,
        by: By,
        step: impl FnOnce(&mut PlayerEngineState) -> Option<Turn>,
    ) -> Option<(Turn, u64)> {
        let native = self.should_use_native_audio();
        let mut gapless = self.inner.gapless_state.lock();
        let mut player = self.inner.player.write();
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        let paused = match by {
            By::Listener => false,
            By::ListenerOn(seen) if seen == play_gen => false,
            By::Playback(before) if before == play_gen => {
                player.snapshot.status == PlaybackStatus::Paused
                    || self
                        .inner
                        .pending_pause_while_loading
                        .load(Ordering::Acquire)
            }
            By::ListenerOn(_) | By::Playback(_) => return None,
        };
        let turn = step(&mut player)?;
        if !matches!(by, By::Playback(_)) {
            self.inner
                .consecutive_skip_failures
                .store(0, Ordering::Release);
        }
        self.drop_standby(&mut gapless);
        Some(self.give_player(&mut player, turn, native, paused))
    }

    /// Forgets the song that was ready to follow without a gap. If the engine has gone over to
    /// it and nobody has seen that yet, the change belongs to the queue as it was before.
    pub(super) fn drop_standby(&self, gapless: &mut GaplessState) {
        self.inner.audio.cancel_next();
        self.inner.audio.drain_promotions();
        self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
        gapless.reset();
    }

    /// Gives the player to `turn` and stops what had it before. Belongs under the same player
    /// lock as the change of the queue that led to it. With `paused` nothing sounds before the
    /// listener presses Play.
    pub(super) fn give_player(
        &self,
        player: &mut PlayerEngineState,
        turn: Turn,
        native: bool,
        paused: bool,
    ) -> (Turn, u64) {
        let pending_pause = &self.inner.pending_pause_while_loading;
        let (turn, paused) = match turn {
            Turn::Rewind(track) if !native || self.rewind_engine(&track.id) => {
                pending_pause.store(false, Ordering::Release);
                self.bump_sync_epoch();
                player.set_status(PlaybackStatus::Playing);
                let play_gen = self.inner.play_generation.load(Ordering::Acquire);
                return (Turn::Rewind(track), play_gen);
            }
            Turn::Rewind(track) => (Turn::Start(track, 0), paused),
            Turn::Cue(track, position_ms) => (Turn::Start(track, position_ms), true),
            turn => (turn, paused),
        };
        let play_gen = self.inner.play_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel);
        *self.inner.video_mode.write() = None;
        let media_id = match &turn {
            Turn::Start(track, _) if native => Some(track.id.clone()),
            _ => None,
        };
        if native {
            let audio = &self.inner.audio;
            audio.set_sleep_fade_gain(1.0);
            audio.stop();
            audio.set_active_media_id(media_id.clone());
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
        }
        *self.inner.audio_media_id.write() = media_id;
        self.bump_sync_epoch();
        let starts = if let Turn::Start(_, position_ms) = &turn {
            player.snapshot.position_ms = *position_ms;
            true
        } else {
            false
        };
        pending_pause.store(starts && paused, Ordering::Release);
        player.set_status(match (starts, paused) {
            (_, true) => PlaybackStatus::Paused,
            (true, false) => PlaybackStatus::Loading,
            (false, false) => PlaybackStatus::Stopped,
        });
        (turn, play_gen)
    }

    /// Sends the song back to its start, if the engine still has it.
    fn rewind_engine(&self, id: &str) -> bool {
        let audio = &self.inner.audio;
        let gone = matches!(
            audio.snapshot_metrics().status,
            PlaybackStatus::Stopped | PlaybackStatus::Error(_)
        );
        if gone || !audio.is_carrying(id) {
            return false;
        }
        *self.inner.audio_media_id.write() = Some(id.to_owned());
        audio.seek_ms(0);
        audio.resume();
        true
    }

    /// Does what a turn asks for. The player lock is free again by now.
    pub(super) fn follow(&self, turn: (Turn, u64)) -> BoxedFut<'_, ()> {
        Box::pin(async move {
            self.run_turn(turn).await;
        })
    }

    async fn run_turn(&self, (turn, play_gen): (Turn, u64)) -> bool {
        self.reset_music_recovery();
        match turn {
            Turn::Start(mut track, position_ms) | Turn::Cue(mut track, position_ms) => {
                self.hydrate_track(&mut track);
                tracing::info!(track_id = %track.id, position_ms, "song starts");
                let announced = self.announce(play_gen, || {
                    self.song_is_on(&track, position_ms, WaveformCaptureMode::Fresh);
                });
                if announced {
                    self.load_song(track, play_gen).await
                } else {
                    false
                }
            }
            Turn::Rewind(track) => {
                self.announce(play_gen, || {
                    self.start_song_waveform(&track, WaveformCaptureMode::Same);
                    self.begin_listen(&track, 0);
                });
                false
            }
            Turn::End => {
                self.announce(play_gen, || self.stop_waveform_pipeline());
                self.continue_after_queue(play_gen).await;
                self.inner.play_generation.load(Ordering::Acquire) != play_gen
            }
        }
    }

    /// Takes a turn, follows it, and tells every client. Returns whether anything changed.
    pub(super) async fn change_song(
        &self,
        by: By,
        step: impl FnOnce(&mut PlayerEngineState) -> Option<Turn>,
    ) -> bool {
        let Some(turn) = self.take_turn(by, step) else {
            return false;
        };
        let published = self.run_turn(turn).await;
        self.persist_queue_best_effort();
        if !published {
            self.publish_state();
        }
        true
    }

    /// Runs `tell`, unless something else has the player by now. One song change at a time, so
    /// that nothing of an older song can land on a newer one.
    pub(super) fn announce(&self, play_gen: u64, tell: impl FnOnce()) -> bool {
        let _one_at_a_time = self.inner.gapless_state.lock();
        let current = self.inner.play_generation.load(Ordering::Acquire) == play_gen;
        if current {
            tell();
        }
        current
    }

    /// Everything that goes with a song that just got the player: history, colours, lyrics,
    /// chords, waveform. Runs under the `gapless_state` lock, see [`Self::announce`].
    pub(super) fn song_is_on(&self, track: &Track, position_ms: u64, capture: WaveformCaptureMode) {
        self.expect_sponsors_of(&track.id);
        self.begin_listen(track, position_ms);
        self.note_heard(track);
        let thumb = (!track.thumbnail_url.is_empty()).then(|| track.thumbnail_url.clone());
        self.spawn_palette_update(track.id.clone(), thumb);
        if track.source != MediaSource::Local && self.inner.config.read().sponsorblock_music_skip {
            self.spawn_sponsor_prefetch(track.id.clone(), AppAxis::Music);
        }
        self.start_song_waveform(track, capture);
        self.check_current_chart(
            track.id.clone(),
            track.title.clone(),
            track.artist.clone(),
            track.duration_ms,
        );
        self.clear_next_track_prefetch_if(&track.id);
        self.schedule_next_analysis();
        self.maybe_prefetch_next_track_stream();
    }

    fn start_song_waveform(&self, track: &Track, capture: WaveformCaptureMode) {
        let file = track.local_path.as_deref().map(PathBuf::from);
        let file = file.filter(|_| track.source == MediaSource::Local);
        self.start_waveform_pipeline(&track.id, track.duration_ms, file, capture);
    }

    /// Gets the audio of the song that has the player, and plays it.
    async fn load_song(&self, track: Track, play_gen: u64) -> bool {
        let file = track.local_path.as_deref().map(PathBuf::from);
        if track.source == MediaSource::Local && file.is_none() {
            tracing::warn!(track_id = %track.id, "local track has no file path");
            self.song_failed(track, PlayFailure::FileMissing, play_gen)
                .await;
            return true;
        }
        if !self.should_use_native_audio() {
            return self.leave_to_browser(&track, play_gen);
        }
        if let Some(path) = file.filter(|_| track.source == MediaSource::Local) {
            if !path.is_file() {
                tracing::warn!(track_id = %track.id, "local audio file is missing");
                self.song_failed(track, PlayFailure::FileMissing, play_gen)
                    .await;
                return true;
            }
            let extension = path.extension().and_then(|extension| extension.to_str());
            let format = extension.filter(|extension| !extension.is_empty());
            let song = LoadedSong {
                codec: format!("Local · {}", format.unwrap_or("file").to_ascii_uppercase()),
                input: AudioInput::File(path),
                loudness: None,
                cached: false,
            };
            return self.play_loaded(track, song, play_gen).await;
        }

        // A cached file that broke was dropped before a reload gets here.
        let audio_id = self.audio_id(&track.id);
        let cached = self.inner.cache.read().get_cached_file(&audio_id);
        if let Some((path, mime)) = cached {
            let song = LoadedSong {
                input: AudioInput::File(path),
                codec: format!("Cached · {mime}"),
                loudness: None,
                cached: true,
            };
            return self.play_loaded(track, song, play_gen).await;
        }

        {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return false;
            }
            player.snapshot.cache_hit = false;
            player.snapshot.codec_info = "Resolving...".to_string();
        }
        self.publish_state();
        // The answer to the listener does not wait for YouTube.
        let bg = self.clone();
        tokio::spawn(async move {
            let (audio_id, stream) = match bg.resolve_song_now(&track).await {
                Ok(found) => found,
                Err(failure) => {
                    bg.song_failed(track, failure, play_gen).await;
                    return;
                }
            };
            if bg.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return;
            }
            bg.spawn_offline_cache_population(audio_id.clone(), &stream, track.duration_ms);
            let song = LoadedSong {
                codec: format_codec_info(&stream),
                loudness: stream.loudness_lkfs,
                input: bg.url_input_with_refresh(&audio_id, stream.url, stream.user_agent),
                cached: false,
            };
            bg.play_loaded(track, song, play_gen).await;
        });
        true
    }

    async fn play_loaded(&self, track: Track, song: LoadedSong, play_gen: u64) -> bool {
        match self.install_song(play_gen, song, track.duration_ms) {
            Ok(false) => false,
            Ok(true) => {
                self.announce_stand_in(&track);
                self.publish_state();
                true
            }
            Err(error) => {
                tracing::warn!(track_id = %track.id, %error, "song did not open");
                self.inner
                    .last_error_handled_gen
                    .store(play_gen, Ordering::Release);
                self.song_failed(track, PlayFailure::Broken, play_gen).await;
                true
            }
        }
    }

    /// Puts a loaded song on the engine at the position that the player shows, because the
    /// listener may have moved it while the song was loading. Returns whether the song is on:
    /// one that finished loading after something else got the player never plays.
    pub(super) fn install_song(
        &self,
        play_gen: u64,
        song: LoadedSong,
        duration_ms: u64,
    ) -> Result<bool, AudioError> {
        let mut player = self.inner.player.write();
        if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
            return Ok(false);
        }
        player.snapshot.cache_hit = song.cached;
        let audio = &self.inner.audio;
        audio.set_track_loudness_lkfs(song.loudness);
        audio.play_source(song.input, duration_ms, song.codec.clone())?;
        // The next look at the engine may come after the end of a very short rest.
        *self.inner.last_audio_status.lock() = PlaybackStatus::Loading;
        if player.snapshot.position_ms > 0 {
            audio.seek_ms(player.snapshot.position_ms);
        }
        let paused = self
            .inner
            .pending_pause_while_loading
            .swap(false, Ordering::AcqRel);
        if paused {
            audio.pause();
        }
        player.snapshot.codec_info = song.codec;
        player.set_status(if paused {
            PlaybackStatus::Paused
        } else {
            PlaybackStatus::Loading
        });
        Ok(true)
    }

    /// The browser plays the song itself and only has to know which one.
    fn leave_to_browser(&self, track: &Track, play_gen: u64) -> bool {
        self.innertube().forget_bot_check(Duration::ZERO);
        if track.source != MediaSource::Local && !track.is_cached {
            self.spawn_audio_cache_lookup(track.id.clone());
        }
        {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return false;
            }
            self.inner
                .consecutive_skip_failures
                .store(0, Ordering::Release);
            player.snapshot.cache_hit = track.is_cached;
            player.snapshot.codec_info = "Browser Stream".to_string();
            self.bump_sync_epoch();
            let paused = self
                .inner
                .pending_pause_while_loading
                .swap(false, Ordering::AcqRel);
            player.set_status(if paused {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Playing
            });
        }
        self.publish_state();
        true
    }

    /// Loads the song that has the player once more, because its audio broke off. It goes on at
    /// the position that the player shows, unless the listener paused it or picked something
    /// else in the meantime.
    pub(super) fn reload_song(&self, play_gen: u64) -> BoxedFut<'_, ()> {
        Box::pin(async move {
            let turn = self.take_turn(By::Playback(play_gen), |player| {
                let snap = &player.snapshot;
                let wanted = matches!(
                    snap.status,
                    PlaybackStatus::Loading | PlaybackStatus::Playing
                );
                let track = snap.current_track.clone().filter(|_| wanted)?;
                Some(Turn::Start(track, snap.position_ms))
            });
            let Some(turn) = turn else { return };
            if let Turn::Start(track, _) = &turn.0
                && track.source != MediaSource::Local
            {
                self.innertube()
                    .invalidate_stream(&self.audio_id(&track.id));
            }
            self.go_on(turn).await;
        })
    }

    /// Like [`Self::follow`], for a song that got the player once more: the same listen goes on.
    pub(super) async fn go_on(&self, (turn, play_gen): (Turn, u64)) {
        let Turn::Start(mut track, position_ms) = turn else {
            return;
        };
        self.inner.stall_watchdog.lock().last_progress_at = Instant::now();
        self.hydrate_track(&mut track);
        tracing::info!(track_id = %track.id, position_ms, "song goes on");
        let announced = self.announce(play_gen, || {
            self.start_song_waveform(&track, WaveformCaptureMode::Fresh);
        });
        if announced {
            self.load_song(track, play_gen).await;
        }
    }

    /// The song of the playback `ended` is over. `silent_from` says from where on it had no
    /// audio, if it never got to sound there.
    pub(super) async fn handle_track_eof(&self, ended: u64, silent_from: Option<u64>) {
        let asleep = {
            let mut player = self.inner.player.write();
            let asleep = self.inner.play_generation.load(Ordering::Acquire) == ended
                && self.take_end_of_track_sleep_timer();
            if asleep {
                player.snapshot.position_ms = 0;
                player.set_status(PlaybackStatus::Paused);
            }
            asleep
        };
        if asleep {
            self.inner.audio.set_sleep_fade_gain(1.0);
            self.emit_sleep_timer_fired();
            self.persist_queue_best_effort();
            self.publish_state();
            self.emit_ws(WsEvent::Toast {
                level: "info".to_string(),
                message: self.sleep_timer_message(true).to_owned(),
            });
            return;
        }
        self.change_song(By::Playback(ended), |player| {
            drop_silent_loop(player, silent_from);
            let snap = &player.snapshot;
            let loop_start = snap
                .ab_loop
                .filter(|&(start, end)| start < end && start < snap.duration_ms)
                .map(|(start, _)| start);
            if let (Some(start), Some(track)) = (loop_start, snap.current_track.clone()) {
                return Some(Turn::Start(track, start));
            }
            let advance = player.next();
            Some(Turn::after(advance, player))
        })
        .await;
    }

    pub(super) async fn next_song(&self) {
        self.change_song(By::Listener, |player| {
            if plays_only_a_video(player) {
                return None;
            }
            Some(match player.advance_next_user() {
                NextOutcome::Advanced(track) => Turn::Start(track, 0),
                NextOutcome::Restarted(track) => Turn::Rewind(track),
                NextOutcome::Stopped => Turn::End,
            })
        })
        .await;
    }

    pub(super) async fn previous_song(&self) {
        self.change_song(By::Listener, |player| {
            if plays_only_a_video(player) {
                return None;
            }
            let advance = player.prev();
            Some(Turn::after(advance, player))
        })
        .await;
    }

    /// Puts `track` on without a click, for tests that set the player up by hand.
    #[cfg(test)]
    pub(crate) async fn start_now(&self, track: Track, position_ms: u64) {
        let turn = self.take_turn(By::Listener, |_| Some(Turn::Start(track, position_ms)));
        self.follow(turn.expect("the listener's turn")).await;
    }

    /// The song that has the player ends.
    #[cfg(test)]
    pub(crate) async fn song_ends(&self) {
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        self.handle_track_eof(play_gen, None).await;
    }
}

/// A video has the player and no song waits behind it. The queue has nothing to say then, and
/// a step in it must not end the video.
fn plays_only_a_video(player: &PlayerEngineState) -> bool {
    player.snapshot.current_track.is_none() && player.snapshot.current_video.is_some()
}

#[cfg(test)]
mod tests {
    use rytm_core::{PlaybackSnapshot, SponsorSegment};
    use rytm_server::{EnqueueRequest, PlayRequest, RytmBackend};

    use super::super::youtube::{bench, bench::song, fake::FakeYouTube};
    use super::super::{CinemaStart, CinemaVideoMode, fallback_video};
    use super::*;

    /// Three seconds in the format of YouTube. Like YouTube's files, it states a length that
    /// reaches 7 ms beyond its last packet.
    const SILENCE: &[u8] = include_bytes!("../../../rytm-audio/tests/data/silence.webm");

    /// Without the cache every song comes from the fake YouTube, which marks it.
    fn open_bench() -> bench::Bench {
        let bench = bench::Bench::new(6);
        bench.backend.inner.config.write().cache_max_mb = 0;
        bench
    }

    /// Songs that play the same silent file of this PC.
    fn files(bench: &bench::Bench, ids: &[&str], seconds: usize) -> EnqueueRequest {
        let path = bench.dir.join(format!("{seconds}.wav"));
        std::fs::write(&path, bench::silent_wav(seconds)).unwrap();
        let mut request = list(ids);
        for track in &mut request.tracks {
            track.source = MediaSource::Local;
            track.local_path = Some(path.to_string_lossy().into_owned());
            track.duration_ms = seconds as u64 * 1_000;
        }
        request
    }

    /// The engine goes over to `next` by itself, and nobody has looked since.
    async fn change_without_a_gap(backend: &LiveBackend, next: &Track) {
        let file = AudioInput::File(PathBuf::from(next.local_path.clone().unwrap()));
        let audio = &backend.inner.audio;
        audio
            .prepare_next_with_id(
                file,
                next.duration_ms,
                "WAV".into(),
                None,
                Some(next.id.clone()),
            )
            .unwrap();
        let changed = async {
            while audio.standby_health().present {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(4), changed)
            .await
            .unwrap();
    }

    fn quiet_video(id: &str) -> rytm_core::VideoItem {
        rytm_core::VideoItem {
            thumbnail_url: "about:blank".into(),
            ..fallback_video(id)
        }
    }

    fn click(id: &str) -> PlayRequest {
        PlayRequest {
            track: Some(song(id, id, "A", 6)),
            ..Default::default()
        }
    }

    fn list(ids: &[&str]) -> EnqueueRequest {
        EnqueueRequest {
            tracks: ids.iter().map(|id| song(id, id, "A", 6)).collect(),
            play_now: Some(true),
            ..Default::default()
        }
    }

    fn plays(snap: &PlaybackSnapshot) -> bool {
        snap.status == PlaybackStatus::Playing && snap.position_ms > 0
    }

    fn on_screen(backend: &LiveBackend) -> String {
        backend.current_snapshot().current_track.unwrap().id
    }

    /// The song on screen is the one that sounds, and nothing around it is about another one.
    fn assert_all_about_one_song(backend: &LiveBackend) {
        let id = on_screen(backend);
        let audio = &backend.inner.audio;
        assert_eq!(
            audio.loudness().track_lkfs,
            Some(FakeYouTube::loudness(&id))
        );
        assert!(audio.is_carrying(&id), "{id}");
        assert_eq!(backend.inner.active_sponsors.read().media_id, id);
        let waveform = backend.inner.waveform.lock();
        assert_eq!(waveform.active_track_id.as_deref(), Some(id.as_str()));
    }

    #[tokio::test]
    async fn the_later_of_two_clicks_has_the_player_to_itself() {
        let bench = open_bench();
        let backend = &bench.backend;
        // The first click got as far as choosing its song.
        let first = song("first", "first", "A", 6);
        let turn = backend.take_turn(By::Listener, |player| {
            player.play_track(first.clone());
            Some(Turn::Start(first, 0))
        });
        backend.play(click("second")).await.unwrap();
        backend.follow(turn.unwrap()).await;
        bench.until("a song plays", plays).await;
        assert_eq!(on_screen(backend), "second");
        assert_all_about_one_song(backend);
        assert_eq!(bench.youtube.asked_for("audio first"), 0);
    }

    #[tokio::test]
    async fn the_end_of_a_song_is_no_news_once_another_one_is_picked() {
        let bench = open_bench();
        let backend = &bench.backend;
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the list plays", plays).await;
        let ended = backend.inner.play_generation.load(Ordering::Acquire);
        backend.play(click("picked")).await.unwrap();
        backend
            .set_sleep_timer("end_of_track".into(), None)
            .await
            .unwrap();

        backend.handle_track_eof(ended, None).await;
        let failed = song("one", "one", "A", 6);
        backend
            .song_failed(failed, PlayFailure::Unplayable, ended)
            .await;
        backend.reload_song(ended).await;
        backend.continue_after_queue(ended).await;
        assert_eq!(on_screen(backend), "picked");
        assert!(backend.compute_sleep_status().active);
        bench.until("the picked song plays", plays).await;
        assert_all_about_one_song(backend);

        backend.song_ends().await;
        assert_eq!(on_screen(backend), "picked");
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
        assert!(!backend.compute_sleep_status().active);
    }

    #[tokio::test]
    async fn a_jump_to_the_end_makes_way_for_what_comes_next() {
        let mut bench = open_bench();
        let backend = bench.backend.clone();
        bench.stream(SILENCE.to_vec());
        let file = bench.dir.join("silence.webm");
        std::fs::write(&file, SILENCE).unwrap();
        let mut songs = list(&["streamed", "skipped", "last"]);
        for track in &mut songs.tracks[1..] {
            track.source = MediaSource::Local;
            track.local_path = Some(file.to_string_lossy().into_owned());
        }
        let is_on = |id: &'static str| {
            move |snap: &PlaybackSnapshot| {
                plays(snap)
                    && snap
                        .current_track
                        .as_ref()
                        .is_some_and(|track| track.id == id)
            }
        };
        let is_over = |snap: &PlaybackSnapshot| snap.status == PlaybackStatus::Stopped;

        backend.enqueue(songs).await.unwrap();
        bench.until("the first song plays", is_on("streamed")).await;
        backend.seek(u64::MAX).await.unwrap();
        bench.until("the second song plays", is_on("skipped")).await;

        // The app skips by itself what is no music, and that can be all the rest.
        backend.inner.active_sponsors.write().segments = vec![SponsorSegment {
            uuid: "rest".into(),
            category: "music_offtopic".into(),
            start_ms: 100,
            end_ms: 9_000,
            action_type: "skip".into(),
        }];
        backend.inner.config.write().sponsorblock_music_skip = true;
        bench.until("the last song plays", is_on("last")).await;
        assert!(
            matches!(bench.skips(), [2_000..=2_921]),
            "{:?}",
            bench.skips()
        );

        // Behind the last song nothing comes, and Play starts it over.
        backend.inner.player.write().snapshot.queue.autoplay_radio = false;
        backend.pause().await.unwrap();
        backend.seek(u64::MAX).await.unwrap();
        backend.resume().await.unwrap();
        bench.until("the music is over", is_over).await;
        backend.resume().await.unwrap();
        bench
            .until("the last song starts over", is_on("last"))
            .await;
        assert!(backend.current_snapshot().position_ms < 2_000);

        let video = quiet_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        bench.until("the video is over", is_over).await;
        let snap = backend.current_snapshot();
        assert_eq!(snap.position_ms, snap.duration_ms);
        assert_eq!(bench.toasts(), [] as [String; 0]);
    }

    /// The engine comes to the end, and nobody looks at it in between.
    async fn end(backend: &LiveBackend) {
        let audio = &backend.inner.audio;
        while audio.snapshot_metrics().raw_position_ms < 2_900
            || audio.snapshot_metrics().status != PlaybackStatus::Stopped
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    fn goes_on(snap: &PlaybackSnapshot) -> bool {
        plays(snap) && snap.position_ms > 500
    }

    #[tokio::test]
    async fn a_step_back_in_the_instant_after_the_end_still_counts() {
        let bench = open_bench();
        let backend = &bench.backend;
        bench.stream(SILENCE.to_vec());
        backend
            .enqueue(list(&["one", "two", "three"]))
            .await
            .unwrap();
        bench.until("the song plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        backend.seek(500).await.unwrap();
        bench.until("the song goes on", goes_on).await;
        assert_eq!(on_screen(backend), "one");
        assert!(backend.current_snapshot().position_ms < 2_000);

        // The rest of the song was over before anybody saw it play.
        let one = backend.current_snapshot().current_track.unwrap();
        backend.start_now(one, 2_950).await;
        end(backend).await;
        backend.seek(500).await.unwrap();
        bench.until("the song goes on again", goes_on).await;
        assert_eq!(on_screen(backend), "one");

        // Another step forward changes nothing about the end.
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        let before = bench.youtube.asked_for("audio one");
        backend.seek(u64::MAX).await.unwrap();
        bench
            .until("the next song plays", |snap| {
                plays(snap) && on_screen(backend) == "two"
            })
            .await;
        assert_eq!(bench.youtube.asked_for("audio one"), before);
        backend
            .set_sleep_timer("end_of_track".into(), None)
            .await
            .unwrap();
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        backend.seek(u64::MAX).await.unwrap();
        let sleeps = |snap: &PlaybackSnapshot| snap.status == PlaybackStatus::Paused;
        bench.until("the music sleeps", sleeps).await;
        assert!(!backend.compute_sleep_status().active);

        let video = quiet_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        backend.seek(500).await.unwrap();
        bench.until("the video goes on", goes_on).await;
        assert!(backend.current_snapshot().position_ms < 2_000);
    }

    /// The listener goes back to 500 ms after the end. That step is held up right after it has
    /// let go of the player, and `meanwhile` happens there.
    async fn step_back<T>(backend: &LiveBackend, meanwhile: impl FnOnce() -> T) -> T {
        let held_up = backend.inner.stall_watchdog.lock();
        let bg = backend.clone();
        let step = tokio::spawn(async move { bg.seek(500).await });
        wait_for(|| backend.current_snapshot().position_ms == 500);
        let result = meanwhile();
        drop(held_up);
        step.await.unwrap().unwrap();
        result
    }

    /// Waits on this thread, because the lock that holds the step up belongs to it.
    fn wait_for(done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "never happened"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn nothing_gets_in_between_the_end_and_a_step_back() {
        let bench = open_bench();
        let backend = &bench.backend;
        bench.stream(SILENCE.to_vec());
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the song plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        let ended = backend.inner.play_generation.load(Ordering::Acquire);
        let next = step_back(backend, || {
            backend.take_turn(By::Playback(ended), |player| {
                let advance = player.next();
                Some(Turn::after(advance, player))
            })
        })
        .await;
        assert!(next.is_none(), "the next song has the player");
        bench.until("the song goes on", goes_on).await;
        assert_eq!(on_screen(backend), "one");

        let video = quiet_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        let session = backend.inner.active_video_seq.load(Ordering::Acquire);
        let over = step_back(backend, || {
            backend.finish_native_video("video", session, backend.current_sync_epoch())
        })
        .await;
        assert!(!over, "the video is over");
        bench.until("the video goes on", goes_on).await;

        // Pause, right after the step.
        backend.seek(u64::MAX).await.unwrap();
        end(backend).await;
        let pause = step_back(backend, || {
            let bg = backend.clone();
            let pause = tokio::spawn(async move { bg.pause().await });
            wait_for(|| backend.current_snapshot().status == PlaybackStatus::Paused);
            pause
        })
        .await;
        pause.await.unwrap().unwrap();
        let waits = |snap: &PlaybackSnapshot| {
            snap.status == PlaybackStatus::Paused
                && backend.inner.audio.snapshot_metrics().status == PlaybackStatus::Paused
        };
        bench.until("the video waits", waits).await;
        assert_eq!(backend.current_snapshot().position_ms, 500);
    }

    #[tokio::test]
    async fn a_jump_to_the_end_after_the_end_plays_nothing_again() {
        let bench = open_bench();
        let backend = &bench.backend;
        // This file holds three seconds and says two and a half.
        let mut song = SILENCE.to_vec();
        let length = song
            .windows(3)
            .position(|id| id == [0x44, 0x89, 0x88])
            .unwrap()
            + 3;
        song[length..length + 8].copy_from_slice(&2_500_f64.to_be_bytes());
        bench.stream(song);
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the song plays", plays).await;
        backend.seek(u64::MAX).await.unwrap();
        assert_eq!(backend.current_snapshot().position_ms, 2_500);
        end(backend).await;
        let before = bench.youtube.asked_for("audio one");
        backend.seek(u64::MAX).await.unwrap();
        bench
            .until("the next song plays", |snap| {
                plays(snap) && on_screen(backend) == "two"
            })
            .await;
        assert_eq!(bench.youtube.asked_for("audio one"), before);
    }

    #[tokio::test]
    async fn a_loop_behind_the_last_sound_does_not_hold_the_player() {
        let bench = open_bench();
        let backend = &bench.backend;
        bench.stream(SILENCE.to_vec());
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the song plays", plays).await;
        let before = backend.inner.play_generation.load(Ordering::Acquire);
        let (a, b) = (Some(3_020), Some(3_021));
        backend.set_ab_loop(a, b, false).await.unwrap();
        backend.seek(3_021).await.unwrap();
        let second = |snap: &PlaybackSnapshot| {
            plays(snap)
                && snap
                    .current_track
                    .as_ref()
                    .is_some_and(|track| track.id == "two")
        };
        bench.until("the next song plays", second).await;
        let after = backend.inner.play_generation.load(Ordering::Acquire);
        assert!(after - before <= 2, "opened {} times", after - before);

        // YouTube says that the video is longer than its audio.
        let video = rytm_core::VideoItem {
            duration_ms: 4_000,
            ..quiet_video("video")
        };
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        for (a, b) in [(3_200, 3_800), (3_020, 3_021)] {
            bench.until("the video plays", plays).await;
            backend.set_ab_loop(Some(a), Some(b), false).await.unwrap();
            backend.seek(4_000).await.unwrap();
            let over = |snap: &PlaybackSnapshot| snap.status == PlaybackStatus::Stopped;
            bench.until("the video is over", over).await;
            assert_eq!(backend.current_snapshot().ab_loop, None);
            backend.resume().await.unwrap();
        }
        bench.until("the video plays again", plays).await;
        assert!(backend.current_snapshot().position_ms < 2_000);

        // A video whose audio is still on its way says nothing about its loop.
        *bench.youtube.streams_hang.lock() = true;
        backend.start_youtube_synced_audio(quiet_video("late"), None, false, CinemaStart::Select);
        backend
            .set_ab_loop(Some(200), Some(800), false)
            .await
            .unwrap();
        let epoch = backend.current_snapshot().sync_epoch;
        backend.video_ended("late".into(), epoch).await.unwrap();
        assert_eq!(backend.current_snapshot().ab_loop, Some((200, 800)));
    }

    #[tokio::test]
    async fn what_is_pressed_in_the_instant_of_a_gapless_change_acts_on_the_song_that_sounds() {
        let bench = open_bench();
        let backend = &bench.backend;
        let songs = files(&bench, &["one", "two", "three"], 1);
        let two = songs.tracks[1].clone();

        backend.enqueue(songs.clone()).await.unwrap();
        change_without_a_gap(backend, &two).await;
        backend.stop_playback();
        for tick in 1..=4 {
            backend.ticker_step(tick).await;
        }
        let snap = backend.current_snapshot();
        assert_eq!(snap.status, PlaybackStatus::Stopped, "stop");

        // The end of "one" was on screen, and "two" must not jump to its own end.
        backend.enqueue(songs.clone()).await.unwrap();
        change_without_a_gap(backend, &two).await;
        backend.seek(950).await.unwrap();
        assert_eq!(on_screen(backend), "two", "seek");
        assert!(backend.inner.audio.snapshot_metrics().position_ms < 900);

        backend.enqueue(songs).await.unwrap();
        change_without_a_gap(backend, &two).await;
        let request = PlayRequest {
            video: Some(quiet_video("one")),
            ..Default::default()
        };
        backend.play(request).await.unwrap();
        bench.until("the video plays", plays).await;
        let snap = backend.current_snapshot();
        assert_eq!(snap.current_video.unwrap().id, "one");
        let audio = &backend.inner.audio;
        assert_eq!(
            audio.loudness().track_lkfs,
            Some(FakeYouTube::loudness("one"))
        );
        let jumped = audio.seek_ms_for_media("one", 0);
        assert_eq!(jumped, super::super::MediaSeekResult::Applied, "video");
    }

    #[tokio::test]
    async fn a_pause_outlasts_a_change_that_comes_by_itself() {
        let bench = open_bench();
        let backend = &bench.backend;
        let settle = async || {
            tokio::time::sleep(Duration::from_millis(200)).await;
            backend.ticker_step(1).await;
        };
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the list plays", plays).await;
        backend.inner.audio.stop();
        backend.pause().await.unwrap();
        backend.song_ends().await;
        settle().await;
        assert_eq!(on_screen(backend), "two");
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);

        // The last song turns out to be unavailable while it is paused. Similar songs are for
        // somebody who listens.
        *bench.youtube.streams_hang.lock() = true;
        bench.youtube.gone.lock().insert("gone".into());
        let similar = vec![song("similar", "similar", "A", 6)];
        bench.youtube.radios.lock().insert("gone".into(), similar);
        backend.enqueue(list(&["gone"])).await.unwrap();
        backend.pause().await.unwrap();
        *bench.youtube.streams_hang.lock() = false;
        settle().await;
        assert_eq!(on_screen(backend), "gone");
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
        backend.resume().await.unwrap();
        bench.until("similar songs play", plays).await;
        assert_eq!(on_screen(backend), "similar");

        let video = quiet_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.pause().await.unwrap();
        backend.inner.audio.stop();
        backend.handoff(AppAxis::Music, None, None).await.unwrap();
        settle().await;
        assert_eq!(on_screen(backend), "video");
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);

        // The audio of a video is not to be had, and the browser gets the video instead.
        *bench.youtube.streams_hang.lock() = true;
        let video = quiet_video("gone");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        backend.pause().await.unwrap();
        *bench.youtube.streams_hang.lock() = false;
        let in_the_browser =
            |snap: &PlaybackSnapshot| snap.video_mode == Some(CinemaVideoMode::MuxedBrowser);
        bench
            .until("the browser has the video", in_the_browser)
            .await;
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
    }

    #[tokio::test]
    async fn a_song_that_is_over_before_anybody_looked_leads_to_the_next_one() {
        for seek_to in [None, Some(980)] {
            let bench = open_bench();
            let backend = &bench.backend;
            backend
                .enqueue(files(&bench, &["one", "two"], 1))
                .await
                .unwrap();
            if let Some(position_ms) = seek_to {
                backend.seek(position_ms).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(1_450)).await;
            let engine = backend.inner.audio.snapshot_metrics();
            assert_eq!(engine.status, PlaybackStatus::Stopped);
            for tick in 1..=6 {
                backend.ticker_step(tick).await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(on_screen(backend), "two", "{seek_to:?}");
        }
    }

    #[tokio::test]
    async fn play_in_the_last_instant_of_a_paused_song_leads_to_the_next_one() {
        let bench = open_bench();
        let backend = &bench.backend;
        backend
            .enqueue(files(&bench, &["one", "two"], 2))
            .await
            .unwrap();
        bench.until("the song plays", plays).await;
        backend.pause().await.unwrap();
        backend.seek(1_999).await.unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        backend.ticker_step(1).await;
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);

        backend.resume().await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        for tick in 2..=6 {
            backend.ticker_step(tick).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(on_screen(backend), "two");
    }

    #[tokio::test]
    async fn a_seek_counts_when_the_same_song_has_just_started_over() {
        let bench = open_bench();
        let backend = &bench.backend;
        let mut songs = files(&bench, &["one", "two"], 1);
        songs.repeat = Some(rytm_core::RepeatMode::One);
        let one = songs.tracks[0].clone();
        backend.enqueue(songs).await.unwrap();
        change_without_a_gap(backend, &one).await;
        let shown = backend.seek(600).await.unwrap();
        assert_eq!(on_screen(backend), "one");
        assert_eq!(shown.position_ms, 600);
    }

    #[tokio::test]
    async fn repeat_switched_on_while_similar_songs_load_starts_the_music_again() {
        let bench = open_bench();
        let backend = &bench.backend;
        *bench.youtube.radio_hangs.lock() = true;
        backend.play(click("one")).await.unwrap();
        bench.until("the song plays", plays).await;
        backend.inner.audio.stop();
        let bg = backend.clone();
        let end = tokio::spawn(async move { bg.song_ends().await });
        bench
            .until("the queue is over", |snap| {
                snap.status == PlaybackStatus::Stopped
            })
            .await;
        let repeat = EnqueueRequest {
            repeat: Some(rytm_core::RepeatMode::One),
            ..Default::default()
        };
        backend.enqueue(repeat).await.unwrap();
        *bench.youtube.radio_hangs.lock() = false;
        end.await.unwrap();
        bench.until("it plays again", plays).await;
        assert_all_about_one_song(backend);
    }

    #[tokio::test]
    async fn a_video_that_goes_on_as_music_is_the_song_that_repeats() {
        let bench = open_bench();
        let backend = &bench.backend;
        let mut songs = list(&["one", "two"]);
        songs.repeat = Some(rytm_core::RepeatMode::One);
        backend.enqueue(songs).await.unwrap();
        bench.until("the list plays", plays).await;
        let video = quiet_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.handoff(AppAxis::Music, None, None).await.unwrap();
        let queue = backend.current_snapshot().queue;
        let ids: Vec<_> = queue.items.iter().map(|track| track.id.as_str()).collect();
        assert_eq!(
            (ids, queue.current_index),
            (vec!["one", "video", "two"], Some(1))
        );
        backend.inner.audio.stop();
        backend.song_ends().await;
        bench.until("it plays again", plays).await;
        assert_eq!(on_screen(backend), "video");
    }

    #[tokio::test]
    async fn a_step_in_the_queue_leaves_a_video_alone() {
        let bench = open_bench();
        let backend = &bench.backend;
        backend.enqueue(list(&["one", "two"])).await.unwrap();
        bench.until("the list plays", plays).await;
        let video = fallback_video("video");
        backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
        bench.until("the video plays", plays).await;
        backend.switch_axis(AppAxis::Music).await.unwrap();
        let before = backend.inner.play_generation.load(Ordering::Acquire);
        backend.next().await.unwrap();
        backend.prev().await.unwrap();
        let snap = backend.current_snapshot();
        assert_eq!(snap.current_video.unwrap().id, "video");
        assert_eq!(
            backend.inner.play_generation.load(Ordering::Acquire),
            before
        );
        assert!(backend.inner.audio.is_carrying("video"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 6)]
    async fn after_a_burst_of_clicks_one_song_is_left() {
        let bench = open_bench();
        bench
            .backend
            .enqueue(EnqueueRequest {
                // The last song of a queue may end in the burst, and then silence is right.
                repeat: Some(rytm_core::RepeatMode::All),
                ..list(&["one", "two", "three", "four"])
            })
            .await
            .unwrap();
        for round in 0..12 {
            let clicks = (0..8).map(|n| {
                let backend = bench.backend.clone();
                tokio::spawn(async move {
                    match n {
                        0 | 1 => {
                            let id = format!("click-{round}-{n}");
                            backend.play(click(&id)).await.map(drop)
                        }
                        2 => backend.next().await.map(drop),
                        3 => backend.prev().await.map(drop),
                        4 => backend.play_queue_index(1).await.map(drop),
                        5 => {
                            let ids = [format!("list-{round}"), "one".into(), "two".into()];
                            let ids = ids.each_ref().map(String::as_str);
                            backend.enqueue(list(&ids)).await.map(drop)
                        }
                        6 => {
                            backend.song_ends().await;
                            Ok(())
                        }
                        _ => backend.remove_queue_item(0).await.map(drop),
                    }
                })
            });
            for click in clicks.collect::<Vec<_>>() {
                let _ = click.await.unwrap();
            }
            bench.until("a song plays", plays).await;
            assert_all_about_one_song(&bench.backend);
        }
    }

    #[tokio::test]
    async fn change_song_publishes_state_once_without_back_to_back_duplicates() {
        let bench = open_bench();
        let backend = &bench.backend;
        let hub = backend.inner.ws_hub.get().unwrap().upgrade().unwrap();
        let mut rx = hub.ws.subscribe();
        let mut drain_states = || {
            let mut count = 0;
            while let Ok(ev) = rx.try_recv() {
                if matches!(ev, WsEvent::State(_)) {
                    count += 1;
                }
            }
            count
        };

        backend
            .enqueue(files(&bench, &["local-1", "local-2"], 2))
            .await
            .unwrap();
        assert_eq!(drain_states(), 1);

        backend.next().await.unwrap();
        assert_eq!(drain_states(), 1);

        bench.until("local-2 plays", plays).await;
        let _ = drain_states();
        backend
            .inner
            .player
            .write()
            .set_repeat(rytm_core::RepeatMode::One);
        backend.song_ends().await;
        assert_eq!(drain_states(), 1);

        *bench.youtube.streams_hang.lock() = true;
        backend.play(click("remote-1")).await.unwrap();
        assert_eq!(drain_states(), 1);
        *bench.youtube.streams_hang.lock() = false;
        bench.until("remote-1 plays", plays).await;

        {
            let mut player = backend.inner.player.write();
            player.set_repeat(rytm_core::RepeatMode::Off);
            player.snapshot.queue.autoplay_radio = false;
        }
        let _ = drain_states();
        backend.next().await.unwrap();
        assert_eq!(drain_states(), 1);
    }
}
