//! Tells whether two uploads hold the same recording.
//!
//! YouTube Music offers one recording under several IDs: the song, its video, an upload on the
//! artist's own channel. Comparing IDs alone lets the same song play twice in a row.

use std::borrow::Cow;
use std::collections::BTreeSet;

use icu_normalizer::ComposingNormalizerBorrowed;

use crate::types::Track;

/// Two uploads of one recording differ by a little silence at the ends, not by more.
const MAX_LENGTH_DIFF_MS: u64 = 3_000;

/// Marks of another version, found in the brackets of a title or in an album name. Latin
/// words count only as whole words, so "Discover" is not a cover.
const VERSION_MARKS: [(&[&str], &[&str]); 6] = [
    (&["live"], &["ライブ", "ライヴ", "first take"]),
    (
        &["cover", "covers", "covered", "tribute"],
        &["カバー", "歌ってみた", "弾いてみた"],
    ),
    (
        &["karaoke", "instrumental", "inst"],
        &["カラオケ", "インスト", "オフボーカル", "off vocal"],
    ),
    (&["remix", "rmx", "mashup", "bootleg"], &["リミックス"]),
    (&["sped", "slowed", "nightcore", "8d"], &[]),
    (
        &["acoustic", "unplugged", "demo"],
        &["アコースティック", "弾き語り", "デモ"],
    ),
];

/// What every upload of one recording shares: the title without its bracketed parts, and the
/// lead artist. Equal keys mean the same recording.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecordingKey {
    title: String,
    artist: String,
}

impl RecordingKey {
    pub fn of(track: &Track) -> Self {
        let title = if track.title.trim().is_empty() {
            // Without a title there is nothing to compare, so the track equals only itself.
            format!("id:{}", track.id)
        } else {
            base_text(&track.title)
        };
        Self {
            title,
            artist: base_text_normalized(&lead_artist_normalized(track)),
        }
    }
}

/// The first credited artist. The list of credits wins over the line of text, because a name
/// like "Tyler, The Creator" contains a separator of its own.
pub fn lead_artist(track: &Track) -> String {
    lead_artist_normalized(track).into_owned()
}

fn lead_artist_normalized(track: &Track) -> Cow<'_, str> {
    if let Some(first) = track.artists.first() {
        let norm = nfkc(&first.name);
        if !norm.trim().is_empty() {
            return match norm {
                Cow::Borrowed(s) => Cow::Borrowed(without_topic(s)),
                Cow::Owned(s) => Cow::Owned(without_topic(&s).to_owned()),
            };
        }
    }
    match nfkc(&track.artist) {
        Cow::Borrowed(s) => Cow::Borrowed(without_topic(first_credit(s))),
        Cow::Owned(s) => Cow::Owned(without_topic(first_credit(&s)).to_owned()),
    }
}

/// What two spellings of one artist name share. Full-width letters, case, spacing,
/// punctuation, bracketed parts and the " - Topic" of upload channels do not count.
pub fn name_key(name: &str) -> String {
    base_text_normalized(without_topic(&nfkc(name)))
}

fn without_topic(name: &str) -> &str {
    let name = name.trim();
    name.strip_suffix(" - Topic").unwrap_or(name).trim()
}

/// Whether `candidate` may play in place of `wanted`, an upload that cannot be played. It has
/// to be the same recording in the same version and equally long: anything less puts on a
/// song nobody asked for.
pub fn can_stand_in(wanted: &Track, candidate: &Track) -> bool {
    candidate.id != wanted.id
        && wanted.duration_ms > 0
        && candidate.duration_ms > 0
        && wanted.duration_ms.abs_diff(candidate.duration_ms) <= MAX_LENGTH_DIFF_MS
        && RecordingKey::of(wanted) == RecordingKey::of(candidate)
        && version_marks(wanted) == version_marks(candidate)
        && title_details(wanted) == title_details(candidate)
        && !are_namesakes(wanted, candidate)
}

/// Whether the lead artists have different pages, although they share a name.
fn are_namesakes(a: &Track, b: &Track) -> bool {
    let page = |track: &Track| {
        let credited = track.artists.first().and_then(|lead| lead.id.clone());
        credited.or_else(|| track.artist_id.clone())
    };
    matches!((page(a), page(b)), (Some(a), Some(b)) if a != b)
}

/// What the brackets of a title say about the recording: "Part II", "English Version". Credits,
/// the film a song is from and what kind of upload this is say nothing about it.
fn title_details(track: &Track) -> BTreeSet<String> {
    const NOT_THE_SONG: [&str; 7] = ["feat", "ft", "featuring", "with", "prod", "from", "公式"];
    const KIND_OF_UPLOAD: [&str; 18] = [
        "official",
        "music",
        "video",
        "audio",
        "lyric",
        "lyrics",
        "visualizer",
        "visualiser",
        "mv",
        "m",
        "v",
        "pv",
        "hd",
        "hq",
        "4k",
        "remaster",
        "remastered",
        "explicit",
    ];
    let is_year = |word: &str| word.len() == 4 && word.bytes().all(|b| b.is_ascii_digit());
    let title = nfkc(&track.title).to_lowercase();
    let mut details = BTreeSet::new();
    for bracket in split_brackets(&title).1 {
        let words: Vec<&str> = bracket
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        if words
            .first()
            .is_some_and(|word| NOT_THE_SONG.contains(word))
        {
            continue;
        }
        let remastered = words.iter().any(|word| word.starts_with("remaster"));
        let kept = words
            .into_iter()
            .filter(|word| !KIND_OF_UPLOAD.contains(word) && !(remastered && is_year(word)));
        details.extend(kept.map(str::to_owned));
    }
    details
}

fn version_marks(track: &Track) -> [bool; VERSION_MARKS.len()] {
    let title = nfkc(&track.title).to_lowercase();
    let mut text = split_brackets(&title).1.join(" ");
    if let Some(album) = &track.album {
        text.push(' ');
        text.push_str(&nfkc(album).to_lowercase());
    }
    VERSION_MARKS.map(|(words, phrases)| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| words.contains(&word))
            || phrases.iter().any(|phrase| text.contains(phrase))
    })
}

fn nfkc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        Cow::Borrowed(text)
    } else {
        ComposingNormalizerBorrowed::new_nfkc().normalize(text)
    }
}

/// Lowercase letters and digits only, without the bracketed parts. Text made of brackets or
/// symbols alone keeps them, so "!!!" does not equal every other nameless title.
fn base_text(text: &str) -> String {
    base_text_normalized(&nfkc(text))
}

fn base_text_normalized(nfkc_text: &str) -> String {
    let text = nfkc_text.to_lowercase();
    let letters = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let outside = split_brackets(&text).0;
    let kept = letters(&outside);
    if !kept.is_empty() {
        return kept;
    }
    let fallback = letters(&text);
    if !fallback.is_empty() {
        return fallback;
    }
    text.trim().to_owned()
}

/// The text outside of brackets, and what each bracket holds. A bracket that never closes is
/// plain text.
fn split_brackets(text: &str) -> (String, Vec<&str>) {
    const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('【', '】')];
    let (mut outside, mut inside) = (String::new(), Vec::new());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let closing = PAIRS
            .iter()
            .find(|(open, _)| *open == c)
            .and_then(|&(open, close)| matching_close(after, open, close));
        match closing {
            Some((at, len)) => {
                inside.push(&after[..at]);
                rest = &after[at + len..];
            }
            None => {
                outside.push(c);
                rest = after;
            }
        }
    }
    (outside, inside)
}

fn matching_close(text: &str, open: char, close: char) -> Option<(usize, usize)> {
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                return Some((at, c.len_utf8()));
            }
            depth -= 1;
        }
    }
    None
}

/// The first name in a line of credits such as "berlioz、Ted Jasper" or "A feat. B".
fn first_credit(credits: &str) -> &str {
    let end = credits
        .char_indices()
        .find(|&(at, c)| {
            matches!(c, '、' | ',' | '&' | '×')
                || (c.is_whitespace() && starts_with_joiner(&credits[at + c.len_utf8()..]))
        })
        .map_or(credits.len(), |(at, _)| at);
    let first = credits[..end].trim();
    if first.is_empty() { credits } else { first }
}

fn starts_with_joiner(rest: &str) -> bool {
    let word_end = rest
        .find(|c: char| c.is_whitespace() || c == '.')
        .unwrap_or(rest.len());
    let word = &rest[..word_end];
    ["feat", "ft", "featuring"]
        .iter()
        .any(|joiner| word.eq_ignore_ascii_case(joiner))
        // Lowercase only: "Lil Nas X & Jack Harlow" is not a "Lil Nas" song.
        || (word == "x" && rest[word_end..].starts_with(char::is_whitespace))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ArtistRef;

    fn track(id: &str, title: &str, artist: &str, secs: u64) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms: secs * 1_000,
            ..Track::default()
        }
    }

    fn same(a: (&str, &str), b: (&str, &str)) -> bool {
        RecordingKey::of(&track("a", a.0, a.1, 0)) == RecordingKey::of(&track("b", b.0, b.1, 0))
    }

    /// Neighbours in a real listening history: each song played twice in a row, once per ID.
    #[test]
    fn songs_that_played_twice_in_one_evening_are_the_same_recording() {
        for (first, second) in [
            (
                track("kBbnPzFcty8", "deep in it", "berlioz、Ted Jasper", 155),
                track(
                    "AiRd4E5SwmE",
                    "deep in it",
                    "berlioz、テッド・ジャスパー",
                    155,
                ),
            ),
            (
                track("FWfNydbjFqY", "Swallows", "Hara Noda", 183),
                track("EM9rpwZocSE", "Swallows", "Hara Noda", 183),
            ),
            (
                track("NM3GortIxcE", "Largo", "Hara Noda", 256),
                track("WNoFlll2I6c", "Largo", "Hara Noda", 257),
            ),
            (
                track("Lmn_1ARKO-s", "Happy Hourrr", "ブッチャー・ブラウン", 68),
                track("gjPQrAHK-ws", "Happy Hourrr", "ブッチャー・ブラウン", 68),
            ),
        ] {
            assert_eq!(RecordingKey::of(&first), RecordingKey::of(&second));
            assert!(can_stand_in(&first, &second));
        }
    }

    #[test]
    fn spelling_width_and_credits_do_not_tell_recordings_apart() {
        for (a, b) in [
            (("ＹＯＡＳＯＢＩ", "ｱｲﾄﾞﾙ"), ("yoasobi", "アイドル")),
            (
                ("奏(かなで)", "スキマスイッチ"),
                ("奏（かなで）", "スキマスイッチ"),
            ),
            (
                ("Closer 【MV】 [4K]", "SixTONES"),
                ("closer", "SixTONES - Topic"),
            ),
            (("Song (a (b) c)", "One feat. Two"), ("Song", "One & Three")),
            (
                ("Song", "Kupla x Philanthrope"),
                ("Song", "Kupla ft. Nobody"),
            ),
            (
                ("Bling-Bang-Bang-Born", "Creepy Nuts"),
                ("Bling Bang Bang Born", "CreepyNuts"),
            ),
        ] {
            assert!(same(a, b), "{a:?} / {b:?}");
        }
    }

    #[test]
    fn different_songs_stay_different() {
        for (a, b) in [
            (("Swallows", "Hara Noda"), ("Largo", "Hara Noda")),
            (("Closer", "SixTONES"), ("Closer", "The Chainsmokers")),
            (
                ("Industry Baby", "Lil Nas X & Jack Harlow"),
                ("Industry Baby", "Lil Nas"),
            ),
            (("!!!", "Artist"), ("???", "Artist")),
            (("(1)", "Artist"), ("(2)", "Artist")),
            (("Open (bracket", "Artist"), ("Open", "Artist")),
            (("", "Artist"), ("", "Artist")),
        ] {
            assert!(!same(a, b), "{a:?} / {b:?}");
        }
    }

    #[test]
    fn a_credited_name_with_a_comma_stays_whole() {
        let mut song = track("a", "EARFQUAKE", "Tyler, The Creator", 190);
        song.artists = vec![
            ArtistRef {
                name: "Tyler, The Creator".into(),
                id: None,
            },
            ArtistRef {
                name: "Playboi Carti".into(),
                id: None,
            },
        ];
        assert_eq!(lead_artist(&song), "Tyler, The Creator");
        assert_eq!(
            lead_artist(&track("b", "t", "berlioz、Ted Jasper", 1)),
            "berlioz"
        );
    }

    /// The titles and lengths are from a real history, where most of these had been put on in
    /// place of the song that was asked for.
    #[test]
    fn only_the_same_version_of_a_song_may_stand_in_for_it() {
        let wanted = |title, artist, secs| track("wanted", title, artist, secs);
        let other = |title, artist, secs| track("other", title, artist, secs);
        let live = "クリスマスソング (Live)";
        for (wanted, candidate, allowed) in [
            (
                wanted("斜陽", "ヨルシカ", 201),
                other("斜陽", "ヨルシカ", 203),
                true,
            ),
            (
                wanted(live, "back number", 341),
                other(live, "back number", 338),
                true,
            ),
            (
                wanted("Live Forever", "Oasis", 276),
                other("Live Forever (Remastered)", "Oasis", 277),
                true,
            ),
            (
                wanted("クリスマスソング", "back number", 341),
                other(live, "back number", 338),
                false,
            ),
            (
                wanted(live, "back number", 338),
                other("クリスマスソング", "back number", 341),
                false,
            ),
            (
                wanted("Live Forever", "Oasis", 276),
                other("Live Forever (Live)", "Oasis", 276),
                false,
            ),
            (
                wanted("青のすみか", "キタニタツヤ", 199),
                other("青のすみか (From 'THE FIRST TAKE')", "キタニタツヤ", 200),
                false,
            ),
            (
                wanted("まちがいさがし", "菅田将暉", 224),
                other("まちがいさがし", "菅田将暉", 228),
                false,
            ),
            (
                wanted("踊り子", "Vaundy", 232),
                other("踊り子", "ピアノ音楽館", 232),
                false,
            ),
            (
                wanted("踊り子", "Vaundy", 232),
                other("踊り子 (歌ってみた)", "Vaundy", 232),
                false,
            ),
            (
                wanted("踊り子", "Vaundy", 0),
                other("踊り子", "Vaundy", 232),
                false,
            ),
            (
                wanted("踊り子", "Vaundy", 232),
                other("踊り子", "Vaundy", 0),
                false,
            ),
        ] {
            assert_eq!(
                can_stand_in(&wanted, &candidate),
                allowed,
                "{wanted:?} / {candidate:?}"
            );
        }

        for (wanted_title, candidate_title, allowed) in [
            ("Song (Part I)", "Song (Part II)", false),
            ("Song (Part 1)", "Song (Part 1)", true),
            ("Song", "Song (English Version)", false),
            ("Song", "Song (TV Size)", false),
            ("曲名", "曲名 (ピアノ ver.)", false),
            ("Song (2020)", "Song (1995)", false),
            ("Song", "Song (2011 Remaster)", true),
            ("Song 【Official Music Video】 [4K]", "Song", true),
            ("Song (feat. Someone Else)", "Song", true),
            (
                "Blue in Green (From \"Kind of Blue\")",
                "Blue in Green",
                true,
            ),
            // A reading, but nobody can tell it from the names of other versions.
            ("奏", "奏(かなで)", false),
            ("夜", "夜 (からおけ)", false),
            ("夜", "夜 (うたってみた)", false),
            ("Home", "Home (ピアノ)", false),
            ("奏", "奏(ピアノ)", false),
            ("Home", "Home (ほーむ)", false),
        ] {
            assert_eq!(
                can_stand_in(
                    &wanted(wanted_title, "Artist", 200),
                    &other(candidate_title, "Artist", 200)
                ),
                allowed,
                "{wanted_title} / {candidate_title}"
            );
        }

        let mut on_a_live_album = other("踊り子", "Vaundy", 232);
        on_a_live_album.album = Some("LIVE TOUR 2025".into());
        assert!(!can_stand_in(
            &wanted("踊り子", "Vaundy", 232),
            &on_a_live_album
        ));
        on_a_live_album.album = Some("Discovery".into());
        assert!(can_stand_in(
            &wanted("踊り子", "Vaundy", 232),
            &on_a_live_album
        ));

        let song = wanted("踊り子", "Vaundy", 232);
        assert!(
            !can_stand_in(&song, &song),
            "the upload that failed is no replacement"
        );
    }

    #[test]
    fn a_namesake_never_stands_in() {
        let by = |id: &str, page: Option<&str>| {
            let mut song = track(id, "Home", "Joy", 200);
            song.artists = vec![ArtistRef {
                name: "Joy".into(),
                id: page.map(Into::into),
            }];
            song
        };
        let wanted = by("wanted", Some("UC-one"));
        assert!(can_stand_in(&wanted, &by("same", Some("UC-one"))));
        assert!(!can_stand_in(&wanted, &by("namesake", Some("UC-two"))));
        assert!(can_stand_in(&wanted, &by("unlinked", None)));
        let mut older = track("older", "Home", "Joy", 200);
        older.artist_id = Some("UC-two".into());
        assert!(!can_stand_in(&wanted, &older));
        // The name is credited without a page, but the song knows one.
        let mut half_linked = by("half linked", None);
        half_linked.artist_id = Some("UC-two".into());
        assert!(!can_stand_in(&wanted, &half_linked));
    }

    #[test]
    fn ascii_fast_path_and_lazy_base_text_match_icu_nfkc_and_fallbacks() {
        let all_ascii: String = (0u8..=127).map(char::from).collect();
        let icu = ComposingNormalizerBorrowed::new_nfkc();
        assert!(matches!(nfkc(&all_ascii), Cow::Borrowed(_)));
        assert_eq!(
            nfkc(&all_ascii).as_ref(),
            icu.normalize(&all_ascii).as_ref()
        );

        assert_eq!(base_text("Song (Bonus)"), "song");
        assert_eq!(base_text("(2026)"), "2026");
        assert_eq!(base_text("  [???]  "), "[???]");
        assert_eq!(name_key("ＹＯＡＳＯＢＩ - Topic"), "yoasobi");
        assert_eq!(name_key("SixTONES (Official) - Topic"), "sixtones");

        let mut blank_credit = track("id-1", "Swallows (Live)", "Hara Noda - Topic", 180);
        blank_credit.artists = vec![ArtistRef {
            name: "   ".into(),
            id: None,
        }];
        assert_eq!(
            RecordingKey::of(&blank_credit),
            RecordingKey::of(&track("id-2", "swallows", "Hara Noda", 180))
        );
    }
}
