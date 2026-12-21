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
use std::time::Instant;

use rytm_audio::{AudioError, AudioInput};
use rytm_core::state::{Advance, NextOutcome, PlayerEngineState};
use rytm_core::{AppAxis, MediaSource, PlaybackStatus, Track, WsEvent};
use rytm_server::BoxedFut;

use super::{LiveBackend, PlayFailure, WaveformCaptureMode, format_codec_info};

/// What a step in the queue leads to.
pub(super) enum Turn {
    /// This song starts, so many milliseconds into it.
    Start(Track, u64),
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
    /// `after` is the playback that this step follows from by itself, for example because its
    /// song ended. Once something else has the player, the step is out of date and does nothing.
    /// Without it the listener asked, and earlier failures or a pause that still waited for a
    /// song to load no longer count.
    pub(super) fn take_turn(
        &self,
        after: Option<u64>,
        step: impl FnOnce(&mut PlayerEngineState) -> Option<Turn>,
    ) -> Option<(Turn, u64)> {
        let native = self.should_use_native_audio();
        let mut gapless = self.inner.gapless_state.lock();
        let mut player = self.inner.player.write();
        if after.is_some_and(|after| after != self.inner.play_generation.load(Ordering::Acquire)) {
            return None;
        }
        let turn = step(&mut player)?;
        if after.is_none() {
            let inner = &self.inner;
            inner.consecutive_skip_failures.store(0, Ordering::Release);
            inner
                .pending_pause_while_loading
                .store(false, Ordering::Release);
        }
        // A song change that the engine made by itself and that nobody has seen yet belongs to
        // the queue as it was before, so it goes together with the standby.
        self.inner.audio.cancel_next();
        self.inner.audio.drain_promotions();
        self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
        gapless.reset();
        Some(self.give_player(&mut player, turn, native))
    }

    /// Gives the player to `turn` and stops what had it before. Belongs under the same player
    /// lock as the change of the queue that led to it.
    pub(super) fn give_player(
        &self,
        player: &mut PlayerEngineState,
        turn: Turn,
        native: bool,
    ) -> (Turn, u64) {
        let turn = match turn {
            Turn::Rewind(track) if !native || self.rewind_engine(&track.id) => {
                self.bump_sync_epoch();
                player.set_status(PlaybackStatus::Playing);
                let play_gen = self.inner.play_generation.load(Ordering::Acquire);
                return (Turn::Rewind(track), play_gen);
            }
            Turn::Rewind(track) => Turn::Start(track, 0),
            turn => turn,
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
        if let Turn::Start(_, position_ms) = &turn {
            player.snapshot.position_ms = *position_ms;
            player.set_status(PlaybackStatus::Loading);
        } else {
            player.set_status(PlaybackStatus::Stopped);
        }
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
    pub(super) fn follow(&self, (turn, play_gen): (Turn, u64)) -> BoxedFut<'_, ()> {
        Box::pin(async move {
            self.reset_music_recovery();
            match turn {
                Turn::Start(mut track, position_ms) => {
                    self.hydrate_track(&mut track);
                    tracing::info!(track_id = %track.id, position_ms, "song starts");
                    let announced = self.announce(play_gen, || {
                        self.song_is_on(&track, position_ms, WaveformCaptureMode::Fresh);
                    });
                    if announced {
                        self.load_song(track, play_gen).await;
                    }
                }
                Turn::Rewind(track) => {
                    self.announce(play_gen, || {
                        self.start_song_waveform(&track, WaveformCaptureMode::Same);
                        self.begin_listen(&track, 0);
                    });
                }
                Turn::End => {
                    self.announce(play_gen, || self.stop_waveform_pipeline());
                    self.continue_after_queue(play_gen).await;
                }
            }
        })
    }

    /// Takes a turn, follows it, and tells every client. Returns whether anything changed.
    pub(super) async fn change_song(
        &self,
        after: Option<u64>,
        step: impl FnOnce(&mut PlayerEngineState) -> Option<Turn>,
    ) -> bool {
        let Some(turn) = self.take_turn(after, step) else {
            return false;
        };
        self.follow(turn).await;
        self.persist_queue_best_effort();
        self.publish_state();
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
    pub(super) fn song_is_on(
        &self,
        track: &Track,
        position_ms: u64,
        capture: WaveformCaptureMode,
    ) {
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
        self.schedule_next_analysis();
    }

    fn start_song_waveform(&self, track: &Track, capture: WaveformCaptureMode) {
        let file = track.local_path.as_deref().map(PathBuf::from);
        let file = file.filter(|_| track.source == MediaSource::Local);
        self.start_waveform_pipeline(&track.id, track.duration_ms, file, capture);
    }

    /// Gets the audio of the song that has the player, and plays it.
    async fn load_song(&self, track: Track, play_gen: u64) {
        let file = track.local_path.as_deref().map(PathBuf::from);
        if track.source == MediaSource::Local && file.is_none() {
            tracing::warn!(track_id = %track.id, "local track has no file path");
            self.song_failed(track, PlayFailure::FileMissing, play_gen)
                .await;
            return;
        }
        if !self.should_use_native_audio() {
            self.leave_to_browser(&track, play_gen);
            return;
        }
        if let Some(path) = file.filter(|_| track.source == MediaSource::Local) {
            if !path.is_file() {
                tracing::warn!(track_id = %track.id, "local audio file is missing");
                self.song_failed(track, PlayFailure::FileMissing, play_gen)
                    .await;
                return;
            }
            let extension = path.extension().and_then(|extension| extension.to_str());
            let format = extension.filter(|extension| !extension.is_empty());
            let song = LoadedSong {
                codec: format!("Local · {}", format.unwrap_or("file").to_ascii_uppercase()),
                input: AudioInput::File(path),
                loudness: None,
                cached: false,
            };
            self.play_loaded(track, song, play_gen).await;
            return;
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
            self.play_loaded(track, song, play_gen).await;
            return;
        }

        {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return;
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
    }

    async fn play_loaded(&self, track: Track, song: LoadedSong, play_gen: u64) {
        match self.install_song(play_gen, song, track.duration_ms) {
            Ok(false) => {}
            Ok(true) => {
                self.announce_stand_in(&track);
                self.publish_state();
            }
            Err(error) => {
                tracing::warn!(track_id = %track.id, %error, "song did not open");
                self.inner
                    .last_error_handled_gen
                    .store(play_gen, Ordering::Release);
                self.song_failed(track, PlayFailure::Broken, play_gen).await;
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
    fn leave_to_browser(&self, track: &Track, play_gen: u64) {
        if track.source != MediaSource::Local && !track.is_cached {
            self.spawn_audio_cache_lookup(track.id.clone());
        }
        {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return;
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
    }

    /// Loads the song that has the player once more, because its audio broke off. It goes on
    /// where it was, unless the listener paused it or picked something else in the meantime.
    pub(super) fn reload_song(&self, play_gen: u64) -> BoxedFut<'_, ()> {
        Box::pin(async move {
            let turn = self.take_turn(Some(play_gen), |player| {
                let snap = &player.snapshot;
                let wanted = matches!(
                    snap.status,
                    PlaybackStatus::Loading | PlaybackStatus::Playing
                );
                let track = snap.current_track.clone().filter(|_| wanted)?;
                Some(Turn::Start(track, snap.position_ms))
            });
            let Some((Turn::Start(mut track, position_ms), play_gen)) = turn else {
                return;
            };
            self.inner.stall_watchdog.lock().last_progress_at = Instant::now();
            if track.source != MediaSource::Local {
                self.innertube()
                    .invalidate_stream(&self.audio_id(&track.id));
            }
            self.hydrate_track(&mut track);
            tracing::info!(track_id = %track.id, position_ms, "song goes on");
            let announced = self.announce(play_gen, || {
                self.start_song_waveform(&track, WaveformCaptureMode::Fresh);
            });
            if announced {
                self.load_song(track, play_gen).await;
            }
        })
    }

    /// The song of the playback `ended` is over.
    pub(super) async fn handle_track_eof(&self, ended: u64) {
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
        self.change_song(Some(ended), |player| {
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
        self.change_song(None, |player| {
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
        self.change_song(None, |player| {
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
        let turn = self.take_turn(None, |_| Some(Turn::Start(track, position_ms)));
        self.follow(turn.expect("the listener's turn")).await;
    }

    /// The song that has the player ends.
    #[cfg(test)]
    pub(crate) async fn song_ends(&self) {
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        self.handle_track_eof(play_gen).await;
    }
}

/// A video has the player and no song waits behind it. The queue has nothing to say then, and
/// a step in it must not end the video.
fn plays_only_a_video(player: &PlayerEngineState) -> bool {
    player.snapshot.current_track.is_none() && player.snapshot.current_video.is_some()
}

#[cfg(test)]
mod tests {
    use rytm_core::PlaybackSnapshot;
    use rytm_server::{EnqueueRequest, PlayRequest, RytmBackend};

    use super::super::youtube::{bench, bench::song, fake::FakeYouTube};
    use super::super::{CinemaStart, fallback_video};
    use super::*;

    /// Without the cache every song comes from the fake YouTube, which marks it.
    fn open_bench() -> bench::Bench {
        let bench = bench::Bench::new(6);
        bench.backend.inner.config.write().cache_max_mb = 0;
        bench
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
        assert_eq!(audio.loudness().track_lkfs, Some(FakeYouTube::loudness(&id)));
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
        let turn = backend.take_turn(None, |player| {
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

        backend.handle_track_eof(ended).await;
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
        assert_eq!(backend.inner.play_generation.load(Ordering::Acquire), before);
        assert!(backend.inner.audio.is_carrying("video"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 6)]
    async fn after_a_burst_of_clicks_one_song_is_left() {
        let bench = open_bench();
        bench
            .backend
            .enqueue(list(&["one", "two", "three", "four"]))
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
}
