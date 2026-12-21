//! What the player is doing with its loaded song, and how the other songs on Home relate to it.
//!
//! Home shows the loaded song on the hero card and again on its own row or card. A press on
//! either continues or pauses it. Only a song the player has not loaded starts from the top.

use std::collections::HashSet;

use rytm_core::{PlaybackSnapshot, PlaybackStatus};

use super::format_duration;
use crate::{
    components::dock::next_queued_index,
    i18n::{Locale, tr_pair},
    icons::IconName,
    state::PlaybackCommand,
};

/// What the player is doing with the song it has loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Session {
    Playing,
    Loading,
    /// Paused by the listener. `at` is set once the song is past its start.
    Paused {
        at: Option<u64>,
    },
    /// Stopped part-way through, as after closing the app. Play continues from `at`.
    Interrupted {
        at: u64,
    },
    /// Loaded at its start, or already over. Play starts it from the top.
    Ready,
    Failed,
}

impl Session {
    pub(in crate::views) fn of(pb: &PlaybackSnapshot) -> Option<Self> {
        pb.current_track.as_ref()?;
        let unfinished = pb.duration_ms == 0 || pb.position_ms < pb.duration_ms;
        let at = (pb.position_ms >= 1_000 && unfinished).then_some(pb.position_ms);
        Some(match (&pb.status, at) {
            (PlaybackStatus::Playing, _) => Self::Playing,
            (PlaybackStatus::Loading, _) => Self::Loading,
            (PlaybackStatus::Error(_), _) => Self::Failed,
            (PlaybackStatus::Paused, at) => Self::Paused { at },
            (PlaybackStatus::Stopped, Some(at)) => Self::Interrupted { at },
            (PlaybackStatus::Stopped, None) => Self::Ready,
        })
    }

    /// What a press on the loaded song sends to the player. It never starts the song over.
    pub(super) fn command(self) -> PlaybackCommand {
        match self {
            Self::Playing | Self::Loading => PlaybackCommand::Pause,
            Self::Paused { .. } | Self::Interrupted { .. } | Self::Ready | Self::Failed => {
                PlaybackCommand::Play
            }
        }
    }

    fn resume_at(self) -> Option<u64> {
        match self {
            Self::Paused { at } => at,
            Self::Interrupted { at } => Some(at),
            Self::Playing | Self::Loading | Self::Ready | Self::Failed => None,
        }
    }

    /// The state in words, for the hero's badge and the song's own row.
    pub(super) fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Playing => tr_pair(locale, "Now playing", "再生中"),
            Self::Loading => tr_pair(locale, "Loading", "読み込み中"),
            Self::Paused { .. } => tr_pair(locale, "Paused", "一時停止中"),
            Self::Interrupted { .. } => tr_pair(locale, "Continue listening", "前回の続き"),
            Self::Ready => tr_pair(locale, "Ready to play", "再生待ち"),
            Self::Failed => tr_pair(locale, "Playback failed", "再生できませんでした"),
        }
    }

    /// How far into the song a press continues from, as "1:05 / 3:00".
    pub(super) fn progress(self, duration_ms: u64) -> Option<String> {
        let elapsed = format_duration(self.resume_at()?);
        Some(if duration_ms == 0 {
            elapsed
        } else {
            format!("{elapsed} / {}", format_duration(duration_ms))
        })
    }
}

/// What the hero's main button says. Continuing names the position it continues from, so it is
/// not taken for a start from the top.
pub(super) fn main_action(session: Option<Session>, locale: Locale) -> String {
    let Some(session) = session else {
        return tr_pair(locale, "Play", "再生").into();
    };
    match (session, session.resume_at().map(format_duration)) {
        (Session::Playing | Session::Loading, _) => tr_pair(locale, "Pause", "一時停止").into(),
        (Session::Failed, _) => tr_pair(locale, "Retry", "再試行").into(),
        (Session::Ready, _) => tr_pair(locale, "Play", "再生").into(),
        (Session::Paused { .. } | Session::Interrupted { .. }, Some(at)) => match locale {
            Locale::En => format!("Resume from {at}"),
            Locale::Ja => format!("{at} から再開"),
        },
        (Session::Paused { .. } | Session::Interrupted { .. }, None) => {
            tr_pair(locale, "Resume", "再開").into()
        }
    }
}

/// The glyph for what a press does: pause the loaded song while it plays, play otherwise.
pub(in crate::views) fn press_glyph(session: Option<Session>) -> IconName {
    match session.map(Session::command) {
        Some(PlaybackCommand::Pause) => IconName::Pause,
        _ => IconName::Play,
    }
}

/// What a click on song `id` sends to the player. `None` means the song is not the loaded one,
/// so the click starts it.
pub(in crate::views) fn click_command(pb: &PlaybackSnapshot, id: &str) -> Option<PlaybackCommand> {
    let loaded = pb
        .current_track
        .as_ref()
        .is_some_and(|track| track.id == id);
    Session::of(pb).filter(|_| loaded).map(Session::command)
}

/// How a song shown on Home relates to the player. It decides what the song's row says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// The loaded song.
    Current(Session),
    /// Plays right after the loaded song.
    UpNext,
    /// Waits further down the queue.
    Queued,
    /// Not in the player.
    Fresh,
}

impl Standing {
    pub(super) fn session(self) -> Option<Session> {
        match self {
            Self::Current(session) => Some(session),
            Self::UpNext | Self::Queued | Self::Fresh => None,
        }
    }

    /// Words for the song's row. A playing song shows its live meter instead.
    pub(super) fn mark(self, locale: Locale) -> Option<&'static str> {
        match self {
            Self::Current(Session::Playing) | Self::Fresh => None,
            Self::Current(session) => Some(session.label(locale)),
            Self::UpNext => Some(tr_pair(locale, "Up next", "次に再生")),
            Self::Queued => Some(tr_pair(locale, "In queue", "キューに追加済み")),
        }
    }
}

/// The player as Home reads it: the loaded song and the songs waiting behind it.
pub(super) struct Lineup<'a> {
    current: Option<(&'a str, Session)>,
    next: Option<&'a str>,
    waiting: HashSet<&'a str>,
}

impl<'a> Lineup<'a> {
    pub(super) fn of(pb: &'a PlaybackSnapshot) -> Self {
        let queue = &pb.queue;
        let focus = queue
            .current_index
            .filter(|&index| index < queue.items.len());
        let next = next_queued_index(pb).filter(|&index| Some(index) != focus);
        let waiting = queue
            .items
            .iter()
            .enumerate()
            .filter(|&(index, _)| match focus {
                // Shuffle plays the rest in an order the queue itself does not show.
                Some(focus) if queue.shuffle => index != focus,
                Some(focus) => index > focus,
                None => true,
            })
            .map(|(_, track)| track.id.as_str())
            .collect();
        Self {
            current: pb
                .current_track
                .as_ref()
                .map(|track| track.id.as_str())
                .zip(Session::of(pb)),
            next: next
                .and_then(|index| queue.items.get(index))
                .map(|track| track.id.as_str()),
            waiting,
        }
    }

    pub(super) fn session(&self) -> Option<Session> {
        self.current.map(|(_, session)| session)
    }

    pub(super) fn standing(&self, id: &str) -> Standing {
        match self.current {
            Some((current, session)) if current == id => Standing::Current(session),
            _ if self.next == Some(id) => Standing::UpNext,
            _ if self.waiting.contains(id) => Standing::Queued,
            _ => Standing::Fresh,
        }
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::{Track, state::PlayerEngineState};

    use super::*;

    fn song(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Song {id}"),
            duration_ms: 180_000,
            ..Default::default()
        }
    }

    fn loaded(status: PlaybackStatus, position_ms: u64, duration_ms: u64) -> PlaybackSnapshot {
        PlaybackSnapshot {
            current_track: Some(song("a")),
            status,
            position_ms,
            duration_ms,
            ..Default::default()
        }
    }

    fn playing(ids: &[&str]) -> PlayerEngineState {
        let mut player = PlayerEngineState::new(1);
        player.replace_queue(ids.iter().map(|id| song(id)).collect(), 0);
        player.set_status(PlaybackStatus::Playing);
        player
    }

    #[test]
    fn progress_is_only_shown_for_a_loaded_song_that_will_continue() {
        let progress = |pb: PlaybackSnapshot| {
            Session::of(&pb).and_then(|session| session.progress(pb.duration_ms))
        };
        for status in [PlaybackStatus::Stopped, PlaybackStatus::Paused] {
            assert_eq!(progress(loaded(status.clone(), 0, 180_000)), None);
            assert_eq!(progress(loaded(status.clone(), 180_000, 180_000)), None);
            assert_eq!(
                progress(loaded(status.clone(), 65_000, 180_000)).as_deref(),
                Some("1:05 / 3:00")
            );
            assert_eq!(progress(loaded(status, 65_000, 0)).as_deref(), Some("1:05"));
        }
        assert_eq!(
            progress(loaded(PlaybackStatus::Playing, 65_000, 180_000)),
            None
        );
        let nothing_loaded = PlaybackSnapshot {
            position_ms: 65_000,
            duration_ms: 180_000,
            ..Default::default()
        };
        assert_eq!(Session::of(&nothing_loaded), None);
    }

    #[test]
    fn continuing_names_where_it_continues_from_and_a_start_from_the_top_does_not() {
        let paused = Session::of(&loaded(PlaybackStatus::Paused, 65_000, 180_000));
        let interrupted = Session::of(&loaded(PlaybackStatus::Stopped, 65_000, 180_000));
        let ready = Session::of(&loaded(PlaybackStatus::Stopped, 0, 180_000));
        let over = Session::of(&loaded(PlaybackStatus::Stopped, 180_000, 180_000));
        assert_eq!(paused, Some(Session::Paused { at: Some(65_000) }));
        assert_eq!(interrupted, Some(Session::Interrupted { at: 65_000 }));
        assert_eq!((ready, over), (Some(Session::Ready), Some(Session::Ready)));

        for locale in Locale::all() {
            let fresh = [main_action(None, locale), main_action(ready, locale)];
            for session in [paused, interrupted] {
                let action = main_action(session, locale);
                assert!(action.contains("1:05"), "{action}");
                assert!(!fresh.contains(&action), "{action}");
            }
            for action in &fresh {
                assert!(!action.contains(':'), "{action}");
            }
            let just_paused = Session::of(&loaded(PlaybackStatus::Paused, 0, 180_000));
            assert_eq!(just_paused, Some(Session::Paused { at: None }));
            assert!(!fresh.contains(&main_action(just_paused, locale)));
            assert_ne!(
                paused.unwrap().label(locale),
                interrupted.unwrap().label(locale)
            );
        }
    }

    #[test]
    fn a_song_that_is_not_loaded_offers_the_same_play_as_every_other_page() {
        assert_eq!(main_action(None, Locale::Ja), "再生");
        assert_eq!(main_action(None, Locale::En), "Play");
    }

    #[test]
    fn a_press_on_the_loaded_song_controls_it_and_any_other_song_starts() {
        for status in [PlaybackStatus::Playing, PlaybackStatus::Loading] {
            let pb = loaded(status, 65_000, 180_000);
            assert_eq!(click_command(&pb, "a"), Some(PlaybackCommand::Pause));
            assert_eq!(click_command(&pb, "b"), None);
            assert_eq!(press_glyph(Session::of(&pb)), IconName::Pause);
        }
        for status in [
            PlaybackStatus::Paused,
            PlaybackStatus::Stopped,
            PlaybackStatus::Error("retry".into()),
        ] {
            let pb = loaded(status, 65_000, 180_000);
            assert_eq!(click_command(&pb, "a"), Some(PlaybackCommand::Play));
            assert_eq!(click_command(&pb, "b"), None);
            assert_eq!(press_glyph(Session::of(&pb)), IconName::Play);
        }
        assert_eq!(click_command(&PlaybackSnapshot::default(), "a"), None);
        assert_eq!(press_glyph(None), IconName::Play);
    }

    #[test]
    fn every_song_says_what_the_queue_will_do_with_it() {
        let mut player = playing(&["a", "b", "c"]);
        player.enqueue_next(song("n"));
        player.enqueue(song("z"));
        let pb = player.snapshot_with_neighbors();
        let lineup = Lineup::of(&pb);
        assert_eq!(lineup.session(), Some(Session::Playing));
        assert_eq!(lineup.standing("a"), Standing::Current(Session::Playing));
        assert_eq!(lineup.standing("n"), Standing::UpNext);
        for id in ["b", "c", "z"] {
            assert_eq!(lineup.standing(id), Standing::Queued, "{id}");
        }
        assert_eq!(lineup.standing("x"), Standing::Fresh);

        player.next();
        let pb = player.snapshot_with_neighbors();
        let lineup = Lineup::of(&pb);
        assert!(matches!(lineup.standing("n"), Standing::Current(_)));
        assert_eq!(lineup.standing("b"), Standing::UpNext);
        assert_eq!(lineup.standing("a"), Standing::Fresh);

        let idle = PlaybackSnapshot::default();
        assert_eq!(Lineup::of(&idle).session(), None);
        assert_eq!(Lineup::of(&idle).standing("a"), Standing::Fresh);
    }

    #[test]
    fn shuffle_still_names_the_next_song_and_counts_the_rest_as_waiting() {
        let mut player = playing(&["a", "b", "c", "d"]);
        player.set_shuffle(true);
        let pb = player.snapshot_with_neighbors();
        let lineup = Lineup::of(&pb);
        let next = pb
            .next_track_id
            .clone()
            .expect("shuffle picked a next song");
        assert_ne!(next, "a");
        assert_eq!(lineup.standing(&next), Standing::UpNext);
        for id in ["b", "c", "d"] {
            if id != next {
                assert_eq!(lineup.standing(id), Standing::Queued, "{id}");
            }
        }
    }

    #[test]
    fn rows_name_their_standing_in_words_unless_a_live_meter_already_shows_it() {
        for locale in Locale::all() {
            assert_eq!(Standing::Current(Session::Playing).mark(locale), None);
            assert_eq!(Standing::Fresh.mark(locale), None);
            let marks = [
                Standing::UpNext,
                Standing::Queued,
                Standing::Current(Session::Paused { at: None }),
                Standing::Current(Session::Interrupted { at: 65_000 }),
            ]
            .map(|standing| standing.mark(locale).expect("named in words"));
            let distinct: HashSet<_> = marks.iter().collect();
            assert_eq!(distinct.len(), marks.len(), "{marks:?}");
        }
    }
}
