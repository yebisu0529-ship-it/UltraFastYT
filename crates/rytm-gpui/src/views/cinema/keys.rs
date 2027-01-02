//! The keyboard of the watch page: which key asks for what, and the arithmetic behind speed
//! steps, caption sizes, chapter jumps and frame steps. Nothing here touches the player.

use rytm_core::{Chapter, CinemaPreferences};

use super::feedback::Side;

pub(super) const SPEED_MIN: f32 = 0.25;
/// The top of the keys and the slider. A faster preset can be chosen, but not stepped up to.
pub(super) const SPEED_MAX: f32 = 2.0;
pub(super) const SPEED_KEY_STEP: f32 = 0.25;
pub(super) const SPEED_FINE_STEP: f32 = 0.05;
pub(super) const SPEED_PRESETS: [f32; 5] = [1.0, 1.25, 1.5, 2.0, 3.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum WatchKey {
    /// Space arms the 2x hold. Releasing it early toggles play and pause.
    SpaceDown,
    TogglePlay,
    ToggleMute,
    Seek {
        side: Side,
        seconds: u32,
    },
    Volume {
        up: bool,
    },
    /// A digit seeks to that many tenths of the video.
    SeekTenth(u8),
    SeekStart,
    SeekEnd,
    FrameStep {
        forward: bool,
    },
    Speed {
        up: bool,
    },
    Chapter {
        next: bool,
    },
    CaptionSize {
        up: bool,
    },
    Captions,
    Fullscreen,
    Theater,
    MiniPlayer,
    NextVideo,
    PreviousVideo,
    Loop,
    PlayInMusic,
    Dismiss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct KeyMods {
    pub shift: bool,
    /// The chapter modifier is down: Ctrl, or Option on macOS.
    pub chapter: bool,
}

/// `key` is the key's name and `key_char` the character it types, which is where a layout that
/// reports `,` with Shift still says `<`.
pub(super) fn watch_key(key: &str, key_char: Option<&str>, mods: KeyMods) -> Option<WatchKey> {
    use WatchKey::*;
    if mods.chapter {
        return match key {
            "left" => Some(Chapter { next: false }),
            "right" => Some(Chapter { next: true }),
            _ => None,
        };
    }
    match (key, key_char, mods.shift) {
        ("<", _, _) | (_, Some("<"), _) | (",", _, true) => return Some(Speed { up: false }),
        (">", _, _) | (_, Some(">"), _) | (".", _, true) => return Some(Speed { up: true }),
        ("+" | "=", _, _) | (_, Some("+"), _) => return Some(CaptionSize { up: true }),
        ("-", _, false) => return Some(CaptionSize { up: false }),
        _ => {}
    }
    if mods.shift {
        return match key {
            "n" => Some(NextVideo),
            "p" => Some(PreviousVideo),
            "l" => Some(Loop),
            "m" => Some(PlayInMusic),
            _ => None,
        };
    }
    Some(match key {
        "space" => SpaceDown,
        "k" => TogglePlay,
        "m" => ToggleMute,
        "left" => Seek {
            side: Side::Back,
            seconds: 5,
        },
        "right" => Seek {
            side: Side::Forward,
            seconds: 5,
        },
        "j" => Seek {
            side: Side::Back,
            seconds: 10,
        },
        "l" => Seek {
            side: Side::Forward,
            seconds: 10,
        },
        "up" => Volume { up: true },
        "down" => Volume { up: false },
        "home" => SeekStart,
        "end" => SeekEnd,
        "," => FrameStep { forward: false },
        "." => FrameStep { forward: true },
        "f" => Fullscreen,
        "t" => Theater,
        "i" => MiniPlayer,
        "c" => Captions,
        "escape" => Dismiss,
        _ => match key.as_bytes() {
            [digit @ b'0'..=b'9'] => SeekTenth(digit - b'0'),
            _ => return None,
        },
    })
}

/// Whether holding the key down repeats it.
pub(super) fn repeats(key: WatchKey) -> bool {
    matches!(
        key,
        WatchKey::Seek { .. } | WatchKey::Volume { .. } | WatchKey::FrameStep { .. }
    )
}

/// One step of `step` from `current`, kept between the slowest speed and 2x. A rate that is
/// already above 2x does not go up and steps down from where it is.
pub(super) fn step_speed(current: f32, step: f32, up: bool) -> f32 {
    let next = if !up {
        (current - step).max(SPEED_MIN)
    } else if current >= SPEED_MAX {
        current
    } else {
        (current + step).min(SPEED_MAX)
    };
    (next * 100.0).round() / 100.0
}

/// The rate a speed step ends on. A hold is ended before the step, so the step starts from
/// the rate the hold restores and not from the 2x it was playing at.
pub(super) fn speed_after_step(restored: Option<f32>, target: f32, step: f32, up: bool) -> f32 {
    step_speed(restored.unwrap_or(target), step, up)
}

/// The speed under the slider at `ratio` of its length, in steps of 0.05.
pub(super) fn slider_speed(ratio: f32) -> f32 {
    let steps = ((SPEED_MAX - SPEED_MIN) / SPEED_FINE_STEP).round();
    let rate = SPEED_MIN + (ratio.clamp(0.0, 1.0) * steps).round() * SPEED_FINE_STEP;
    (rate * 100.0).round() / 100.0
}

pub(super) fn slider_ratio(rate: f32) -> f32 {
    ((rate - SPEED_MIN) / (SPEED_MAX - SPEED_MIN)).clamp(0.0, 1.0)
}

/// How far an arrow key seeks. The step grows with the speed, so it covers the same watching
/// time at any rate.
pub(super) fn seek_delta_ms(side: Side, seconds: u32, rate: f32) -> i64 {
    let rate = if rate.is_finite() && rate > 0.0 {
        f64::from(rate)
    } else {
        1.0
    };
    let distance = (f64::from(seconds) * 1000.0 * rate).round() as i64;
    match side {
        Side::Back => -distance,
        Side::Forward => distance,
    }
}

/// The next caption size on the ladder. The ends do not wrap.
pub(super) fn step_caption_size(percent: u16, up: bool) -> u16 {
    let sizes = CinemaPreferences::CAPTION_SIZES;
    let next = if up {
        sizes.iter().find(|&&size| size > percent)
    } else {
        sizes.iter().rev().find(|&&size| size < percent)
    };
    next.copied().unwrap_or(percent)
}

pub(super) fn chapter_at(chapters: &[Chapter], position: u64) -> Option<&Chapter> {
    chapters
        .iter()
        .filter(|chapter| chapter.start_ms <= position)
        .max_by_key(|chapter| chapter.start_ms)
}

/// The chapter a chapter key jumps to. Going back always lands on the chapter before the one
/// playing, never on the start of the one playing.
pub(super) fn adjacent_chapter(chapters: &[Chapter], at: u64, next: bool) -> Option<&Chapter> {
    if next {
        chapters
            .iter()
            .filter(|chapter| chapter.start_ms > at)
            .min_by_key(|chapter| chapter.start_ms)
    } else {
        let current = chapter_at(chapters, at)?;
        chapters
            .iter()
            .filter(|chapter| chapter.start_ms < current.start_ms)
            .max_by_key(|chapter| chapter.start_ms)
    }
}

pub(super) fn frame_ms(fps: Option<u32>) -> u64 {
    fps.filter(|&fps| fps > 0)
        .map_or(33, |fps| (1000.0 / f64::from(fps)).round().max(1.0) as u64)
}

/// Where a digit key lands, at that many tenths of the duration.
pub(super) fn tenth_ms(duration: u64, tenth: u8) -> u64 {
    ((u128::from(duration) * u128::from(tenth)) / 10) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: KeyMods = KeyMods {
        shift: false,
        chapter: false,
    };
    const SHIFT: KeyMods = KeyMods {
        shift: true,
        chapter: false,
    };
    const CHAPTER: KeyMods = KeyMods {
        shift: false,
        chapter: true,
    };

    #[test]
    fn plain_keys_follow_the_youtube_keyboard() {
        let seek = |side, seconds| Some(WatchKey::Seek { side, seconds });
        assert_eq!(watch_key("space", None, PLAIN), Some(WatchKey::SpaceDown));
        assert_eq!(watch_key("k", None, PLAIN), Some(WatchKey::TogglePlay));
        assert_eq!(watch_key("m", None, PLAIN), Some(WatchKey::ToggleMute));
        assert_eq!(watch_key("left", None, PLAIN), seek(Side::Back, 5));
        assert_eq!(watch_key("right", None, PLAIN), seek(Side::Forward, 5));
        assert_eq!(watch_key("j", None, PLAIN), seek(Side::Back, 10));
        assert_eq!(watch_key("l", None, PLAIN), seek(Side::Forward, 10));
        assert_eq!(
            watch_key("up", None, PLAIN),
            Some(WatchKey::Volume { up: true })
        );
        assert_eq!(watch_key("home", None, PLAIN), Some(WatchKey::SeekStart));
        assert_eq!(watch_key("end", None, PLAIN), Some(WatchKey::SeekEnd));
        assert_eq!(watch_key("f", None, PLAIN), Some(WatchKey::Fullscreen));
        assert_eq!(watch_key("t", None, PLAIN), Some(WatchKey::Theater));
        assert_eq!(watch_key("i", None, PLAIN), Some(WatchKey::MiniPlayer));
        assert_eq!(watch_key("c", None, PLAIN), Some(WatchKey::Captions));
        assert_eq!(watch_key("escape", None, PLAIN), Some(WatchKey::Dismiss));
        // YouTube turned the caption opacity keys off.
        assert_eq!(watch_key("o", None, PLAIN), None);
        assert_eq!(watch_key("w", None, PLAIN), None);
    }

    #[test]
    fn digits_seek_by_tenths_and_only_without_a_modifier() {
        assert_eq!(watch_key("0", None, PLAIN), Some(WatchKey::SeekTenth(0)));
        assert_eq!(watch_key("7", None, PLAIN), Some(WatchKey::SeekTenth(7)));
        assert_eq!(watch_key("7", None, SHIFT), None);
        assert_eq!(watch_key("7", None, CHAPTER), None);
        assert_eq!(watch_key("10", None, PLAIN), None);
        assert_eq!(tenth_ms(3_605_600, 5), 1_802_800);
        assert_eq!(tenth_ms(123_456, 0), 0);
        assert_eq!(tenth_ms(123_456, 9), 111_110);
    }

    #[test]
    fn shifted_letters_are_the_video_and_app_shortcuts_and_nothing_else() {
        assert_eq!(watch_key("n", None, SHIFT), Some(WatchKey::NextVideo));
        assert_eq!(watch_key("p", None, SHIFT), Some(WatchKey::PreviousVideo));
        assert_eq!(watch_key("l", None, SHIFT), Some(WatchKey::Loop));
        assert_eq!(watch_key("m", None, SHIFT), Some(WatchKey::PlayInMusic));
        for key in ["left", "right", "k", "space", "f", "j"] {
            assert_eq!(watch_key(key, None, SHIFT), None, "{key}");
        }
    }

    #[test]
    fn chapters_need_the_chapter_modifier() {
        assert_eq!(
            watch_key("left", None, CHAPTER),
            Some(WatchKey::Chapter { next: false })
        );
        assert_eq!(
            watch_key("right", None, CHAPTER),
            Some(WatchKey::Chapter { next: true })
        );
        assert_eq!(watch_key("k", None, CHAPTER), None);
    }

    #[test]
    fn speed_and_frame_keys_share_two_keys_on_every_layout() {
        for (punctuation, character, up) in [(",", "<", false), (".", ">", true)] {
            let speed = Some(WatchKey::Speed { up });
            assert_eq!(watch_key(punctuation, None, SHIFT), speed);
            assert_eq!(watch_key(character, None, PLAIN), speed);
            assert_eq!(watch_key("other", Some(character), PLAIN), speed);
            assert_eq!(
                watch_key(punctuation, Some(punctuation), PLAIN),
                Some(WatchKey::FrameStep { forward: up })
            );
        }
    }

    #[test]
    fn caption_size_keys_cover_plus_equals_and_minus() {
        let size = |up| Some(WatchKey::CaptionSize { up });
        assert_eq!(watch_key("+", None, PLAIN), size(true));
        assert_eq!(watch_key("=", None, PLAIN), size(true));
        assert_eq!(watch_key("=", Some("+"), SHIFT), size(true));
        assert_eq!(watch_key("-", None, PLAIN), size(false));
    }

    #[test]
    fn only_seeking_volume_and_frame_steps_repeat_while_held() {
        let repeating = [
            WatchKey::Seek {
                side: Side::Back,
                seconds: 5,
            },
            WatchKey::Volume { up: false },
            WatchKey::FrameStep { forward: true },
        ];
        assert!(repeating.into_iter().all(repeats));
        let once = [
            WatchKey::TogglePlay,
            WatchKey::SpaceDown,
            WatchKey::Fullscreen,
            WatchKey::Speed { up: true },
            WatchKey::NextVideo,
        ];
        assert!(!once.into_iter().any(repeats));
    }

    #[test]
    fn speed_keys_step_a_quarter_between_the_slowest_speed_and_2x() {
        let key = |rate, up| step_speed(rate, SPEED_KEY_STEP, up);
        assert_eq!(key(1.0, true), 1.25);
        assert_eq!(key(1.25, false), 1.0);
        assert_eq!(key(1.15, true), 1.4);
        assert_eq!(key(1.9, true), 2.0);
        assert_eq!(key(2.0, true), 2.0);
        assert_eq!(key(0.4, false), 0.25);
        assert_eq!(key(0.25, false), 0.25);
    }

    #[test]
    fn a_rate_above_2x_does_not_go_up_and_steps_down_from_where_it_is() {
        assert_eq!(step_speed(3.0, SPEED_KEY_STEP, true), 3.0);
        assert_eq!(step_speed(3.0, SPEED_KEY_STEP, false), 2.75);
        assert_eq!(step_speed(3.0, SPEED_FINE_STEP, false), 2.95);
        assert_eq!(step_speed(1.0, SPEED_FINE_STEP, true), 1.05);
        assert_eq!(step_speed(2.0, SPEED_FINE_STEP, true), 2.0);
    }

    #[test]
    fn a_speed_key_during_a_hold_steps_from_the_rate_the_hold_restores() {
        // Held at 2x over a saved 1x, the keys must not start from 2x.
        assert_eq!(speed_after_step(Some(1.0), 2.0, SPEED_KEY_STEP, true), 1.25);
        assert_eq!(
            speed_after_step(Some(1.0), 2.0, SPEED_KEY_STEP, false),
            0.75
        );
        assert_eq!(speed_after_step(None, 1.5, SPEED_KEY_STEP, true), 1.75);
    }

    #[test]
    fn the_speed_slider_covers_a_quarter_to_2x_in_steps_of_five_hundredths() {
        assert_eq!(slider_speed(0.0), 0.25);
        assert_eq!(slider_speed(1.0), 2.0);
        assert_eq!(slider_speed(-3.0), 0.25);
        assert_eq!(slider_speed(9.0), 2.0);
        assert_eq!(slider_speed(slider_ratio(1.15)), 1.15);
        assert_eq!(slider_speed(slider_ratio(1.0) + 0.01), 1.0);
        assert_eq!(slider_ratio(3.0), 1.0);
        assert_eq!(slider_ratio(0.25), 0.0);
    }

    #[test]
    fn arrow_keys_seek_farther_at_higher_speed() {
        assert_eq!(seek_delta_ms(Side::Forward, 5, 1.0), 5_000);
        assert_eq!(seek_delta_ms(Side::Back, 5, 2.0), -10_000);
        assert_eq!(seek_delta_ms(Side::Forward, 10, 1.5), 15_000);
        assert_eq!(seek_delta_ms(Side::Back, 10, 0.25), -2_500);
        assert_eq!(seek_delta_ms(Side::Forward, 5, f32::NAN), 5_000);
    }

    #[test]
    fn caption_sizes_walk_the_ladder_and_stop_at_its_ends() {
        let mut size = 100;
        let mut up = Vec::new();
        for _ in 0..6 {
            size = step_caption_size(size, true);
            up.push(size);
        }
        assert_eq!(up, [150, 200, 300, 400, 400, 400]);
        let mut down = Vec::new();
        for _ in 0..8 {
            size = step_caption_size(size, false);
            down.push(size);
        }
        assert_eq!(down, [300, 200, 150, 100, 75, 50, 50, 50]);
    }

    fn chapters(starts: [u64; 3]) -> [Chapter; 3] {
        starts.map(|start_ms| Chapter {
            start_ms,
            title: start_ms.to_string(),
            end_ms: None,
            thumbnail_url: None,
        })
    }

    #[test]
    fn the_previous_chapter_key_never_restarts_the_chapter_that_is_playing() {
        let chapters = chapters([30, 0, 10]);
        let previous = |at| adjacent_chapter(&chapters, at, false).map(|c| c.start_ms);
        assert_eq!(previous(0), None);
        assert_eq!(previous(9), None);
        assert_eq!(previous(10), Some(0));
        assert_eq!(previous(29), Some(0));
        assert_eq!(previous(30), Some(10));
        assert_eq!(previous(9_999), Some(10));
    }

    #[test]
    fn the_next_chapter_key_goes_to_the_first_later_start() {
        let chapters = chapters([30, 0, 10]);
        let next = |at| adjacent_chapter(&chapters, at, true).map(|c| c.start_ms);
        assert_eq!(next(0), Some(10));
        assert_eq!(next(10), Some(30));
        assert_eq!(next(30), None);
        assert!(adjacent_chapter(&[], 10, true).is_none());
        assert!(adjacent_chapter(&[], 10, false).is_none());
    }

    #[test]
    fn a_frame_step_is_one_frame_long_and_assumes_30_fps_when_the_rate_is_unknown() {
        for (fps, ms) in [
            (None, 33),
            (Some(0), 33),
            (Some(24), 42),
            (Some(30), 33),
            (Some(60), 17),
            (Some(120), 8),
        ] {
            assert_eq!(frame_ms(fps), ms);
        }
    }
}
