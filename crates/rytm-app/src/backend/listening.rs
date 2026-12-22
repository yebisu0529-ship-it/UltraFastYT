//! Writes down what the listener really heard.
//!
//! A listen gets its history row after five seconds of music and keeps updating it, so a crash
//! loses seconds, not the listen. Skipped songs leave no row.

use std::time::Instant;

use rytm_core::listening::{HISTORY_ROW_MS, ListenMeter};
use rytm_core::{PlaybackStatus, Track};

use super::LiveBackend;

const SAVE_EVERY_MS: u64 = 5_000;

struct Listen {
    track: Track,
    meter: ListenMeter,
    row: Option<i64>,
    saved_ms: u64,
}

#[derive(Default)]
pub(super) struct Listening(Option<Listen>);

impl LiveBackend {
    /// A song starts at `start_ms`. Going on with the song that stopped is the same listen.
    pub(super) fn begin_listen(&self, track: &Track, start_ms: u64) {
        self.save_listen();
        let mut listening = self.inner.listening.lock();
        let goes_on = |listen: &Listen| start_ms > 0 && listen.track.id == track.id;
        if !listening.0.as_ref().is_some_and(goes_on) {
            listening.0 = Some(Listen {
                track: track.clone(),
                meter: ListenMeter::default(),
                row: None,
                saved_ms: 0,
            });
        }
    }

    /// The position is about to jump, which must not count as music heard.
    pub(super) fn listen_jumps(&self) {
        let rate = self.inner.player.read().snapshot.playback_rate;
        if let Some(listen) = &mut self.inner.listening.lock().0 {
            listen.meter.interrupt(rate);
        }
    }

    /// Looks at the player on every tick.
    pub(super) fn measure_listen(&self) {
        let unannounced = {
            let player = self.inner.player.read();
            let snap = &player.snapshot;
            let music =
                snap.status == PlaybackStatus::Playing && self.inner.video_mode.read().is_none();
            let Some(track) = snap.current_track.as_ref().filter(|_| music) else {
                drop(player);
                self.save_listen();
                return;
            };
            let mut listening = self.inner.listening.lock();
            match &mut listening.0 {
                Some(listen) if listen.track.id == track.id => {
                    listen.track.duration_ms = track.duration_ms;
                    let meter = &mut listen.meter;
                    meter.observe(Instant::now(), snap.position_ms, snap.playback_rate);
                    if meter.heard_ms() < listen.saved_ms + SAVE_EVERY_MS {
                        return;
                    }
                    None
                }
                // A local file, or a video that became the music: nobody announced it.
                _ => Some(track.clone()),
            }
        };
        match unannounced {
            Some(track) => self.begin_listen(&track, 0),
            None => self.write_listen(),
        }
    }

    /// Playback pauses, stops or moves on: whatever was heard is written down now.
    pub(super) fn save_listen(&self) {
        self.listen_jumps();
        self.write_listen();
    }

    fn write_listen(&self) {
        let mut listening = self.inner.listening.lock();
        let Some(listen) = &mut listening.0 else {
            return;
        };
        let heard_ms = listen.meter.heard_ms();
        if heard_ms < HISTORY_ROW_MS || heard_ms == listen.saved_ms {
            return;
        }
        let db = &self.inner.db;
        let written = match listen.row {
            Some(row) => db.update_listen(row, heard_ms, listen.track.duration_ms),
            None => db
                .record_listen(&listen.track, heard_ms)
                .map(|row| listen.row = Some(row)),
        };
        if let Err(error) = written {
            tracing::warn!(%error, track_id = %listen.track.id, "failed to write play history");
        }
        // Also after an error, so a full disk is not asked twenty times a second.
        listen.saved_ms = heard_ms;
    }
}

#[cfg(test)]
mod tests {
    use rytm_server::{EnqueueRequest, RytmBackend};

    use super::super::youtube::bench::{Bench, song};
    use super::*;

    async fn play_list(bench: &Bench, count: usize) {
        let tracks = (0..count)
            .map(|n| song(&format!("s{n}"), &format!("Song {n}"), "Someone", 20))
            .collect();
        let request = EnqueueRequest {
            tracks,
            play_now: Some(true),
            ..Default::default()
        };
        bench.backend.enqueue(request).await.unwrap();
    }

    /// Lets the listener hear `ms` of the current song without waiting for it.
    fn hear(bench: &Bench, ms: u64) {
        let mut listening = bench.backend.inner.listening.lock();
        let listen = listening.0.as_mut().unwrap();
        let start = Instant::now();
        listen.meter.interrupt(1.0);
        listen.meter.observe(start, 0, 1.0);
        let later = start + std::time::Duration::from_millis(ms);
        listen.meter.observe(later, ms, 1.0);
        listen.meter.interrupt(1.0);
    }

    fn history(bench: &Bench) -> Vec<String> {
        let tracks = bench.backend.inner.db.list_history(100).unwrap();
        tracks.into_iter().map(|track| track.id).collect()
    }

    fn playing(index: usize) -> impl Fn(&rytm_core::PlaybackSnapshot) -> bool {
        move |snap| {
            snap.queue.current_index == Some(index)
                && snap.status == PlaybackStatus::Playing
                && snap.position_ms > 0
        }
    }

    #[tokio::test]
    async fn quick_skips_leave_no_history() {
        let bench = Bench::new(20);
        play_list(&bench, 14).await;
        for index in 0..12 {
            bench.until("the song plays", playing(index)).await;
            bench.backend.next().await.unwrap();
        }
        bench.backend.stop_playback();
        assert!(history(&bench).is_empty());
        assert_eq!(bench.backend.stats().await.unwrap().total_plays, 0);
    }

    #[tokio::test]
    async fn every_way_out_of_a_song_writes_the_same_listen_once() {
        let bench = Bench::new(20);
        play_list(&bench, 6).await;
        bench.until("the song plays", playing(0)).await;
        hear(&bench, 12_000);
        bench.backend.next().await.unwrap();
        bench.until("next", playing(1)).await;
        hear(&bench, 12_000);
        bench.backend.play_queue_index(3).await.unwrap();
        bench.until("a queue click", playing(3)).await;
        hear(&bench, 12_000);
        bench.backend.pause().await.unwrap();
        bench.backend.ticker_step(1).await;
        assert_eq!(history(&bench), ["s3", "s1", "s0"], "a pause saves too");
        bench.backend.resume().await.unwrap();
        bench.until("resume", playing(3)).await;
        hear(&bench, 12_000);
        bench.backend.remove_queue_item(3).await.unwrap();
        bench.until("a removal", playing(3)).await;
        hear(&bench, 12_000);
        play_list(&bench, 1).await;
        bench.until("a new list", playing(0)).await;
        hear(&bench, 12_000);
        bench.backend.clear_queue().await.unwrap();
        bench.backend.ticker_step(1).await;

        let stats = bench.backend.stats().await.unwrap();
        assert_eq!(stats.total_plays, 5);
        // s3 was paused and resumed: that is one listen of 24 seconds.
        let ticks_ms = stats.total_listen_ms - 6 * 12_000;
        assert!(ticks_ms < 2_000, "{} ms", stats.total_listen_ms);
        assert_eq!(history(&bench), ["s0", "s4", "s3", "s1"], "s0 once per day");
    }

    #[tokio::test]
    async fn the_history_goes_back_further_than_a_hundred_songs() {
        let bench = Bench::new(20);
        for n in 0..130 {
            let heard = song(&format!("s{n}"), &format!("Song {n}"), "Someone", 200);
            bench.backend.inner.db.record_listen(&heard, 60_000).unwrap();
        }
        let listed = bench.backend.history().await.unwrap();
        assert_eq!(listed.len(), 130);
        assert_eq!(listed[0].id, "s129", "the latest one first");
    }

    #[tokio::test]
    async fn a_listen_in_progress_is_already_in_the_history() {
        let bench = Bench::new(20);
        play_list(&bench, 1).await;
        bench.until("the song plays", playing(0)).await;
        hear(&bench, 5_200);
        bench.backend.ticker_step(1).await;
        assert_eq!(history(&bench), ["s0"], "written without any goodbye");
        assert_eq!(bench.backend.stats().await.unwrap().total_plays, 0);
        hear(&bench, 5_200);
        bench.backend.ticker_step(2).await;
        let stats = bench.backend.stats().await.unwrap();
        assert_eq!(stats.total_plays, 1, "half of a 20 second track");
    }

    #[tokio::test]
    async fn seeking_through_a_song_is_not_hearing_it() {
        let bench = Bench::new(20);
        play_list(&bench, 1).await;
        bench.until("the song plays", playing(0)).await;
        for position_ms in [8_000, 2_000, 16_000] {
            bench.backend.seek(position_ms).await.unwrap();
            bench
                .until("it plays from there", |snap| {
                    snap.status == PlaybackStatus::Playing && snap.position_ms > position_ms
                })
                .await;
        }
        bench.backend.stop_playback();
        assert!(history(&bench).is_empty());
    }
}
