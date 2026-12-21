//! How many songs there are and how long they play, said the same way on every page.

use crate::i18n::{Locale, tr_pair};

/// What a list of songs adds up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Songs {
    count: usize,
    known_ms: u64,
    /// Songs that state no length. With them the list plays longer than `known_ms`.
    untimed: usize,
}

impl Songs {
    /// Adds up songs of these lengths in milliseconds. 0 is a length nobody stated.
    pub(super) fn of(lengths: impl IntoIterator<Item = u64>) -> Self {
        lengths.into_iter().fold(Self::default(), |sum, ms| Self {
            count: sum.count + 1,
            known_ms: sum.known_ms.saturating_add(ms),
            untimed: sum.untimed + usize::from(ms == 0),
        })
    }

    /// "7曲 · 24分".
    pub(super) fn facts(self, locale: Locale) -> String {
        self.with_time(song_count(self.count, locale), locale)
    }

    /// "28曲中7曲 · 24分", for the songs a filter leaves of `all`.
    pub(super) fn facts_among(self, all: usize, locale: Locale) -> String {
        self.with_time(songs_among(self.count, all, locale), locale)
    }

    fn with_time(self, count: String, locale: Locale) -> String {
        match (self.known_ms, self.untimed) {
            (0, _) => count,
            (ms, 0) => format!("{count} · {}", play_time(ms, locale)),
            (ms, _) => format!(
                "{count} · {}{}",
                hours_and_minutes(ms / 60_000, locale),
                tr_pair(locale, "+", "以上")
            ),
        }
    }
}

/// "7曲".
pub(super) fn song_count(songs: usize, locale: Locale) -> String {
    match (locale, songs) {
        (Locale::Ja, _) => format!("{songs}曲"),
        (Locale::En, 1) => "1 song".to_owned(),
        (Locale::En, _) => format!("{songs} songs"),
    }
}

/// "28曲中7曲".
pub(super) fn songs_among(shown: usize, all: usize, locale: Locale) -> String {
    match locale {
        Locale::Ja => format!("{all}曲中{shown}曲"),
        Locale::En => format!("{shown} of {all} songs"),
    }
}

/// "2時間14分", to the nearest minute.
pub(super) fn play_time(ms: u64, locale: Locale) -> String {
    hours_and_minutes(ms.saturating_add(30_000) / 60_000, locale)
}

fn hours_and_minutes(minutes: u64, locale: Locale) -> String {
    let minutes = minutes.max(1);
    match (locale, minutes / 60, minutes % 60) {
        (Locale::En, 0, minutes) => format!("{minutes} min"),
        (Locale::En, hours, 0) => format!("{hours} hr"),
        (Locale::En, hours, minutes) => format!("{hours} hr {minutes} min"),
        (Locale::Ja, 0, minutes) => format!("{minutes}分"),
        (Locale::Ja, hours, 0) => format!("{hours}時間"),
        (Locale::Ja, hours, minutes) => format!("{hours}時間{minutes}分"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;

    fn both(lengths: &[u64]) -> [String; 2] {
        let songs = Songs::of(lengths.iter().copied());
        [songs.facts(Locale::En), songs.facts(Locale::Ja)]
    }

    #[test]
    fn songs_are_counted_and_their_time_is_told_in_whole_minutes() {
        assert_eq!(
            both(&[24 * MINUTE; 7]),
            ["7 songs · 2 hr 48 min", "7曲 · 2時間48分"]
        );
        assert_eq!(both(&[214_000, 187_000]), ["2 songs · 7 min", "2曲 · 7分"]);
        assert_eq!(both(&[185_000]), ["1 song · 3 min", "1曲 · 3分"]);
        assert_eq!(both(&[20_000]), ["1 song · 1 min", "1曲 · 1分"]);
        assert_eq!(both(&[60 * MINUTE; 2]), ["2 songs · 2 hr", "2曲 · 2時間"]);
        assert_eq!(both(&[]), ["0 songs", "0曲"]);
    }

    #[test]
    fn a_song_without_a_length_makes_the_time_a_lower_bound() {
        assert_eq!(
            both(&[24 * MINUTE + 40_000, 0]),
            ["2 songs · 24 min+", "2曲 · 24分以上"],
            "never more than what is known"
        );
        assert_eq!(both(&[0, 0]), ["2 songs", "2曲"]);
        assert!(both(&[u64::MAX, MINUTE])[0].starts_with("2 songs · "));
    }

    #[test]
    fn a_filtered_list_says_what_it_was_taken_from() {
        let found = Songs::of([5 * MINUTE, 5 * MINUTE]);
        assert_eq!(found.facts_among(5, Locale::En), "2 of 5 songs · 10 min");
        assert_eq!(found.facts_among(5, Locale::Ja), "5曲中2曲 · 10分");
    }
}
