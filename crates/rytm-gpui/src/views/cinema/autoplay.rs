//! What happens when a video ends: the "Up next" countdown, what holds it back, and which
//! video comes next.

use rytm_core::{SleepTimerStatus, VideoItem};

pub(super) const COUNTDOWN_SECS: u8 = 8;
pub(super) const COUNTDOWN_SECS_FULLSCREEN: u8 = 3;

/// Everything the end of a video is decided on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EndContext {
    pub autoplay: bool,
    /// Loop or an A-B loop is on, so the player starts this video again by itself.
    pub looping: bool,
    /// The sleep timer was waiting for the end of this video.
    pub sleep_at_end: bool,
    /// The app's own queue plays its next item by itself.
    pub queue_continues: bool,
    pub has_next: bool,
    pub fullscreen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AtEnd {
    /// Count this many seconds down, then play the next video.
    Count(u8),
    /// Autoplay may run, but no next video is known. Its list may still be loading.
    Wait,
    /// The video stays ended.
    Stay,
}

pub(super) fn decide_end(context: EndContext) -> AtEnd {
    let held_back =
        !context.autoplay || context.looping || context.sleep_at_end || context.queue_continues;
    if held_back {
        AtEnd::Stay
    } else if !context.has_next {
        AtEnd::Wait
    } else if context.fullscreen {
        AtEnd::Count(COUNTDOWN_SECS_FULLSCREEN)
    } else {
        AtEnd::Count(COUNTDOWN_SECS)
    }
}

/// What the last report of the sleep timer says about the end of a video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SleepTimer {
    /// It waits for the end of the video.
    Waiting,
    /// It went off by itself.
    Fired,
    /// It is off, switched off or replaced, or it counts minutes.
    Off,
}

impl SleepTimer {
    pub(super) fn of(status: &SleepTimerStatus) -> Self {
        if status.mode == "end_of_track" {
            Self::Waiting
        } else if status.fired {
            Self::Fired
        } else {
            Self::Off
        }
    }
}

/// Whether the sleep timer holds autoplay back at the end of this video. The timer turns
/// itself off the moment it fires, just before the player reports the end, so what it was
/// waiting for has to outlive it until that end has passed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SleepLatch {
    #[default]
    Free,
    /// The timer waits for the end of this video.
    Waiting,
    /// The timer went off at the end of this video. `ended` once the player has reported
    /// that end.
    Fired { ended: bool },
}

impl SleepLatch {
    /// Folds one look at the timer and the player into the latch. Only a timer that says it
    /// fired stays in the way. One that was switched off frees autoplay at once, whoever
    /// switched it off and however close to the end.
    pub(super) fn observe(self, timer: SleepTimer, at_end: bool) -> Self {
        match (timer, self) {
            (SleepTimer::Waiting, _) => Self::Waiting,
            // A report of a timer that fired outlives its video in the store. It means
            // nothing to a video the timer was not waiting for.
            (SleepTimer::Off, _) | (SleepTimer::Fired, Self::Free) => Self::Free,
            (SleepTimer::Fired, Self::Waiting) => Self::Fired { ended: at_end },
            // The end the timer went off at is over once the video plays again.
            (SleepTimer::Fired, Self::Fired { ended: true }) if !at_end => Self::Free,
            (SleepTimer::Fired, Self::Fired { ended }) => Self::Fired {
                ended: ended || at_end,
            },
        }
    }

    pub(super) fn holds(self) -> bool {
        self != Self::Free
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum UpNext {
    /// The video has not ended, or it ended and the next video is not known yet.
    #[default]
    Watching,
    Counting {
        remaining: u8,
        total: u8,
    },
    /// The video ended and stays ended: cancelled, held back, or nothing to play.
    Ended,
}

impl UpNext {
    /// Folds one look at the player into the state.
    pub(super) fn observe(self, at_end: bool, context: EndContext) -> Self {
        match (self, at_end) {
            (_, false) => Self::Watching,
            (Self::Watching, true) => match decide_end(context) {
                AtEnd::Count(total) => Self::Counting {
                    remaining: total,
                    total,
                },
                AtEnd::Wait => Self::Watching,
                AtEnd::Stay => Self::Ended,
            },
            (Self::Counting { .. }, true) if decide_end(context) == AtEnd::Stay => Self::Ended,
            (state, true) => state,
        }
    }

    /// One second of the countdown passed. True when the next video starts now.
    pub(super) fn tick(self) -> (Self, bool) {
        match self {
            Self::Counting { remaining, total } if remaining > 1 => (
                Self::Counting {
                    remaining: remaining - 1,
                    total,
                },
                false,
            ),
            Self::Counting { .. } => (Self::Ended, true),
            state => (state, false),
        }
    }

    pub(super) fn cancel(self) -> Self {
        match self {
            Self::Counting { .. } => Self::Ended,
            state => state,
        }
    }

    pub(super) fn is_counting(self) -> bool {
        matches!(self, Self::Counting { .. })
    }
}

/// The first related video that can follow `current`. Shorts are out, and so is anything
/// already watched this session, so that two videos which recommend each other cannot bounce
/// forever.
pub(super) fn pick_next<'a>(
    related: &'a [VideoItem],
    current: &str,
    watched: impl Fn(&str) -> bool,
) -> Option<&'a VideoItem> {
    related.iter().find(|video| {
        !video.is_short && !video.id.is_empty() && video.id != current && !watched(&video.id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: EndContext = EndContext {
        autoplay: true,
        looping: false,
        sleep_at_end: false,
        queue_continues: false,
        has_next: true,
        fullscreen: false,
    };

    #[test]
    fn the_countdown_is_eight_seconds_and_three_in_fullscreen() {
        assert_eq!(decide_end(FREE), AtEnd::Count(8));
        assert_eq!(
            decide_end(EndContext {
                fullscreen: true,
                ..FREE
            }),
            AtEnd::Count(3)
        );
    }

    #[test]
    fn loop_the_sleep_timer_and_the_queue_each_hold_autoplay_back() {
        let held_back = [
            EndContext {
                looping: true,
                ..FREE
            },
            EndContext {
                sleep_at_end: true,
                ..FREE
            },
            EndContext {
                queue_continues: true,
                ..FREE
            },
            EndContext {
                autoplay: false,
                ..FREE
            },
        ];
        for context in held_back {
            assert_eq!(decide_end(context), AtEnd::Stay, "{context:?}");
            assert_eq!(UpNext::Watching.observe(true, context), UpNext::Ended);
            // Knowing no next video does not lift any of them.
            let alone = EndContext {
                has_next: false,
                ..context
            };
            assert_eq!(decide_end(alone), AtEnd::Stay, "{alone:?}");
        }
    }

    #[test]
    fn an_ended_video_waits_for_its_related_list_before_it_counts_down() {
        let loading = EndContext {
            has_next: false,
            ..FREE
        };
        assert_eq!(decide_end(loading), AtEnd::Wait);
        let waiting = UpNext::Watching.observe(true, loading);
        assert_eq!(waiting, UpNext::Watching);
        assert!(waiting.observe(true, FREE).is_counting());
        // A count that is already running goes on when the list is reloaded under it.
        let counting = UpNext::Watching.observe(true, FREE);
        assert_eq!(counting.observe(true, loading), counting);
    }

    fn timer(mode: &str, fired: bool) -> SleepTimer {
        SleepTimer::of(&SleepTimerStatus {
            active: mode != "off",
            mode: mode.into(),
            fired,
            ..SleepTimerStatus::default()
        })
    }

    /// What the end of the video does to "Up next" when the timer is still off by then.
    fn ends_with_the_timer_off(latch: SleepLatch) -> UpNext {
        let context = EndContext {
            sleep_at_end: latch.observe(timer("off", false), true).holds(),
            ..FREE
        };
        UpNext::Watching.observe(true, context)
    }

    #[test]
    fn a_sleep_timer_that_fires_at_the_end_still_counts_after_it_turns_itself_off() {
        let waiting = SleepLatch::default().observe(timer("end_of_track", false), false);
        assert!(waiting.holds());
        // The timer reports that it went off, and then the player reports the end.
        let fired = waiting.observe(timer("off", true), false);
        assert!(fired.holds());
        let ended = fired.observe(timer("off", true), true);
        assert!(ended.holds());
        let context = EndContext {
            sleep_at_end: ended.holds(),
            ..FREE
        };
        assert_eq!(UpNext::Watching.observe(true, context), UpNext::Ended);
        // That report stays the last one. It holds back the end it was for and no other:
        // not the same video played again, and not the next video.
        assert!(ended.observe(timer("off", true), true).holds());
        let replayed = ended.observe(timer("off", true), false);
        assert!(!replayed.holds());
        assert!(!replayed.observe(timer("off", true), true).holds());
        let next_video = SleepLatch::default().observe(timer("off", true), false);
        assert!(!next_video.holds());
    }

    #[test]
    fn a_sleep_timer_switched_off_near_the_end_frees_autoplay_whoever_switched_it_off() {
        let waiting = SleepLatch::default().observe(timer("end_of_track", false), false);
        // Two seconds are left when the timer goes off without having fired: another client
        // picked "Off", or this one did.
        let switched_off = waiting.observe(timer("off", false), false);
        assert!(!switched_off.holds());
        assert!(ends_with_the_timer_off(switched_off).is_counting());
        // Replaced by a timer that counts minutes.
        let replaced = waiting.observe(timer("minutes", false), false);
        assert!(!replaced.holds());
        assert!(ends_with_the_timer_off(replaced).is_counting());
        // A minutes timer that goes off pauses the video. It was never waiting for the end.
        assert!(!replaced.observe(timer("off", true), false).holds());
        // Set to the end of the video again, it waits again.
        assert!(
            switched_off
                .observe(timer("end_of_track", false), false)
                .holds()
        );
    }

    #[test]
    fn the_countdown_reaches_the_next_video_after_its_seconds() {
        let mut state = UpNext::Watching.observe(true, FREE);
        assert_eq!(
            state,
            UpNext::Counting {
                remaining: 8,
                total: 8
            }
        );
        let mut seen = Vec::new();
        let plays_at = (1..=20).find(|_| {
            let (next, play) = state.tick();
            state = next;
            if let UpNext::Counting { remaining, .. } = state {
                seen.push(remaining);
            }
            play
        });
        assert_eq!(plays_at, Some(8));
        assert_eq!(seen, [7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(state, UpNext::Ended);
        assert_eq!(state.tick(), (UpNext::Ended, false));
    }

    #[test]
    fn cancel_leaves_the_video_ended_until_it_plays_again() {
        let counting = UpNext::Watching.observe(true, FREE);
        let cancelled = counting.cancel();
        assert_eq!(cancelled, UpNext::Ended);
        assert_eq!(cancelled.observe(true, FREE), UpNext::Ended);
        assert_eq!(cancelled.tick(), (UpNext::Ended, false));
        let replayed = cancelled.observe(false, FREE);
        assert_eq!(replayed, UpNext::Watching);
        assert!(replayed.observe(true, FREE).is_counting());
    }

    #[test]
    fn turning_autoplay_off_stops_a_running_countdown() {
        let counting = UpNext::Watching.observe(true, FREE);
        let off = EndContext {
            autoplay: false,
            ..FREE
        };
        assert_eq!(counting.observe(true, off), UpNext::Ended);
        // Entering fullscreen mid-count keeps the seconds that are left.
        let (counting, _) = counting.tick();
        let fullscreen = EndContext {
            fullscreen: true,
            ..FREE
        };
        assert_eq!(
            counting.observe(true, fullscreen),
            UpNext::Counting {
                remaining: 7,
                total: 8
            }
        );
    }

    fn video(id: &str, is_short: bool) -> VideoItem {
        VideoItem {
            id: id.into(),
            title: String::new(),
            channel: String::new(),
            channel_id: None,
            channel_avatar: None,
            duration_ms: 1,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short,
            chapters: Vec::new(),
        }
    }

    #[test]
    fn the_next_video_skips_shorts_the_current_video_and_watched_videos() {
        let related = [
            video("", false),
            video("current", false),
            video("short", true),
            video("seen", false),
            video("fresh", false),
            video("later", false),
        ];
        let next = |watched: &[&str]| {
            pick_next(&related, "current", |id| watched.contains(&id)).map(|v| v.id.as_str())
        };
        assert_eq!(next(&[]), Some("seen"));
        assert_eq!(next(&["seen"]), Some("fresh"));
        assert_eq!(next(&["seen", "fresh", "later"]), None);
        assert!(pick_next(&[], "current", |_| false).is_none());
    }
}
