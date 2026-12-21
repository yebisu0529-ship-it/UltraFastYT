//! What counts as having listened to a song.

use std::time::{Duration, Instant};

/// A listen shorter than this leaves no trace in the history.
pub const HISTORY_ROW_MS: u64 = 5_000;
const COUNTED_PLAY_MS: u64 = 30_000;

/// Whether a listen counts as a play in statistics and recommendations: 30 seconds, or half
/// of a track that is shorter than a minute.
pub fn counts_as_play(heard_ms: u64, duration_ms: u64) -> bool {
    let short = (1..2 * COUNTED_PLAY_MS).contains(&duration_ms);
    heard_ms >= COUNTED_PLAY_MS || (short && heard_ms * 2 >= duration_ms)
}

/// Measures how long a song was really heard, from positions seen now and then.
///
/// Between two sightings the listener heard the shorter of the time that passed and the music
/// that went by. A stalled stream moves no music, and a jump forward takes no time.
#[derive(Debug, Default)]
pub struct ListenMeter {
    heard: Duration,
    /// Where the stretch being measured started, and the latest sighting in it.
    stretch: Option<(Sighting, Sighting)>,
}

#[derive(Debug, Clone, Copy)]
struct Sighting {
    at: Instant,
    position_ms: u64,
}

impl ListenMeter {
    /// Audio moves in blocks, so single ticks are too short to compare time and music.
    const STRETCH: Duration = Duration::from_secs(1);

    /// The song is playing and was seen at `position_ms`.
    pub fn observe(&mut self, at: Instant, position_ms: u64, rate: f32) {
        let now = Sighting { at, position_ms };
        let start = match self.stretch {
            Some((start, last)) if position_ms >= last.position_ms => start,
            // The first sighting, or a jump back.
            _ => {
                self.settle(rate);
                now
            }
        };
        self.stretch = Some((start, now));
        if at.saturating_duration_since(start.at) >= Self::STRETCH
            && position_ms > start.position_ms
        {
            self.settle(rate);
            self.stretch = Some((now, now));
        }
    }

    /// Playback pauses, or its position is about to jump. What comes next is a new stretch.
    pub fn interrupt(&mut self, rate: f32) {
        self.settle(rate);
        self.stretch = None;
    }

    pub fn heard_ms(&self) -> u64 {
        u64::try_from(self.heard.as_millis()).unwrap_or(u64::MAX)
    }

    fn settle(&mut self, rate: f32) {
        let Some((start, last)) = self.stretch else {
            return;
        };
        let music_ms = (last.position_ms - start.position_ms) as f64 / f64::from(rate.max(0.01));
        let passed = last.at.saturating_duration_since(start.at);
        self.heard += passed.min(Duration::from_secs_f64(music_ms / 1_000.0));
        self.stretch = Some((last, last));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ticks of 50 ms. Audio arrives in blocks, so the position moves unevenly.
    struct Player {
        meter: ListenMeter,
        now: Instant,
        position_ms: u64,
    }

    impl Player {
        fn new() -> Self {
            Self {
                meter: ListenMeter::default(),
                now: Instant::now(),
                position_ms: 0,
            }
        }

        fn play(&mut self, ms: u64, rate: f32) {
            for tick in 1..=ms / 50 {
                self.now += Duration::from_millis(50);
                let uneven = if tick % 2 == 0 { 70.0 } else { 30.0 };
                self.position_ms += (uneven * rate) as u64;
                self.meter.observe(self.now, self.position_ms, rate);
            }
        }

        fn wait(&mut self, ms: u64) {
            for _ in 0..ms / 50 {
                self.now += Duration::from_millis(50);
                self.meter.observe(self.now, self.position_ms, 1.0);
            }
        }

        #[track_caller]
        fn heard(&mut self, expected_ms: u64) {
            self.meter.interrupt(1.0);
            let heard = self.meter.heard_ms();
            assert!(
                heard.abs_diff(expected_ms) <= 120,
                "{heard} ms, not {expected_ms}"
            );
        }
    }

    #[test]
    fn heard_time_is_time_with_music_moving() {
        let mut player = Player::new();
        player.position_ms = 90_000;
        player.play(10_000, 1.0);
        player.heard(10_000);
        // A pause of an hour, then a jump while paused.
        player.now += Duration::from_secs(3_600);
        player.position_ms = 5_000;
        player.play(4_000, 1.0);
        player.heard(14_000);
    }

    #[test]
    fn jumps_and_stalls_add_nothing() {
        let mut player = Player::new();
        player.play(3_000, 1.0);
        player.position_ms += 120_000;
        player.play(3_000, 1.0);
        player.position_ms -= 100_000;
        player.play(3_000, 1.0);
        player.wait(20_000);
        player.play(3_000, 1.0);
        player.heard(12_000);
    }

    #[test]
    fn a_faster_rate_does_not_make_the_listener_hear_longer() {
        let mut player = Player::new();
        player.play(10_000, 2.0);
        player.meter.interrupt(2.0);
        assert!(player.meter.heard_ms().abs_diff(10_000) <= 120);
        assert_eq!(player.position_ms, 20_000);
    }

    #[test]
    fn a_play_is_half_a_minute_or_half_of_a_short_track() {
        for (heard, duration, counted) in [
            (29_999, 200_000, false),
            (30_000, 200_000, true),
            (30_000, 0, true),
            (20_000, 0, false),
            (19_999, 40_000, false),
            (20_000, 40_000, true),
            (29_000, 60_000, false),
        ] {
            assert_eq!(
                counts_as_play(heard, duration),
                counted,
                "{heard} of {duration}"
            );
        }
    }
}
