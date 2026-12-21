//! Deterministic one-click mixes for the AI Copilot.
//!
//! [`plan`] reads only the tracks it is given and returns clones of them. A mix
//! never holds a track the listener does not have, and the same input always
//! gives the same list.

use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use rytm_core::Track;

pub(super) const MAX_TRACKS: usize = 50;
const SHORT_MAX_MS: u64 = 3 * 60 * 1_000;
const LONG_MIN_MS: u64 = 5 * 60 * 1_000;
const FOCUS_SECS: usize = 25 * 60;

/// Metadata that names nobody, so it never links two tracks.
const PLACEHOLDERS: [&str; 8] = [
    "unknown",
    "unknown artist",
    "unknown album",
    "n/a",
    "none",
    "no artist",
    "-",
    "\u{2014}",
];

/// Choose up to 50 tracks for the mix named by `kind`.
///
/// Candidates come from `queue`, then `liked`, then `history` (newest first).
/// Each id counts once, blank ids are dropped and `current` is left out. Tracks
/// come back exactly as they were given. An unknown `kind`, or nothing that
/// qualifies, gives an empty list.
///
/// - `queue_unique`: the whole queue in order, each id once, `current` included.
///   Reads nothing else.
/// - `artist_mix`: tracks by the artist of `current`. Two tracks share an
///   artist when their `artist_id`s match, or when the names of their first
///   credited artists are equal after folding case, width and spacing (one
///   artist can have two ids). Generic names such as "Unknown" match nothing
///   and a partial name never matches.
/// - `album_mix`: tracks from the album of `current`. Matches on `album_id`
///   when both have one, otherwise on the same album title by the same artist.
/// - `rediscover`: liked tracks only. Tracks missing from `history` come first,
///   then those whose latest play is oldest. Ties keep the order of `liked`.
/// - `variety`: tracks arranged so the same artist never neighbours itself
///   when the artist counts allow it. Keeps the first 50 by taking one track
///   per artist in turn, and avoids opening with the artist of `current`.
/// - `short_mix`: tracks of 3:00 or less.
/// - `long_mix`: tracks of 5:00 or more.
/// - `focus_25`: the whole tracks that add up closest to 25:00 without passing
///   it, in candidate order. Lengths round up to the second and earlier
///   candidates win ties.
///
/// A track with no known length never qualifies for `short_mix`, `long_mix` or
/// `focus_25`.
pub(super) fn plan(
    kind: &str,
    current: Option<&Track>,
    queue: &[Track],
    liked: &[Track],
    history: &[Track],
) -> Vec<Track> {
    let pool = || candidates(current, queue, liked, history);
    let chosen: Vec<&Track> = match kind {
        "queue_unique" => queue_unique(queue),
        "artist_mix" => related(current, pool(), same_artist),
        "album_mix" => related(current, pool(), same_album),
        "rediscover" => rediscover(current, liked, history),
        "variety" => variety(current, pool()),
        "short_mix" => pool()
            .into_iter()
            .filter(|t| (1..=SHORT_MAX_MS).contains(&t.duration_ms))
            .collect(),
        "long_mix" => pool()
            .into_iter()
            .filter(|t| t.duration_ms >= LONG_MIN_MS)
            .collect(),
        "focus_25" => focus(pool()),
        _ => Vec::new(),
    };
    chosen.into_iter().take(MAX_TRACKS).cloned().collect()
}

pub(super) fn queue_unique(queue: &[Track]) -> Vec<&Track> {
    unique(queue.iter(), None)
}

fn candidates<'a>(
    current: Option<&Track>,
    queue: &'a [Track],
    liked: &'a [Track],
    history: &'a [Track],
) -> Vec<&'a Track> {
    let playing = current.and_then(|c| id_key(&c.id));
    unique(queue.iter().chain(liked).chain(history), playing)
}

/// Each non-blank id once, in order, leaving out `skip`.
fn unique<'a>(tracks: impl IntoIterator<Item = &'a Track>, skip: Option<&str>) -> Vec<&'a Track> {
    let mut seen = HashSet::new();
    tracks
        .into_iter()
        .filter(|t| id_key(&t.id).is_some_and(|id| Some(id) != skip && seen.insert(id)))
        .collect()
}

fn id_key(id: &str) -> Option<&str> {
    let id = id.trim();
    (!id.is_empty()).then_some(id)
}

/// Comparison key for a display name. Case, full-width letters and spacing do
/// not tell two names apart. Blank text and placeholders give `None`.
fn name_key(text: &str) -> Option<String> {
    let mut key = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !key.is_empty() {
            key.push(' ');
        }
        key.extend(word.chars().map(half_width).flat_map(char::to_lowercase));
    }
    (!key.is_empty() && !PLACEHOLDERS.contains(&key.as_str())).then_some(key)
}

fn half_width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

fn same_artist(a: &Track, b: &Track) -> bool {
    let id = |t: &Track| t.artist_id.as_deref().and_then(id_key).map(str::to_string);
    let name = |t: &Track| name_key(t.artists.first().map_or(&t.artist, |a| &a.name));
    matches!((id(a), id(b)), (Some(x), Some(y)) if x == y)
        || matches!((name(a), name(b)), (Some(x), Some(y)) if x == y)
}

fn same_album(a: &Track, b: &Track) -> bool {
    match (
        a.album_id.as_deref().and_then(id_key),
        b.album_id.as_deref().and_then(id_key),
    ) {
        (Some(x), Some(y)) => x == y,
        _ => {
            let title = |t: &Track| t.album.as_deref().and_then(name_key);
            matches!((title(a), title(b)), (Some(x), Some(y)) if x == y) && same_artist(a, b)
        }
    }
}

/// Candidates that `same` links to `current`. Without a current track nothing
/// is related.
fn related<'a>(
    current: Option<&Track>,
    pool: Vec<&'a Track>,
    same: fn(&Track, &Track) -> bool,
) -> Vec<&'a Track> {
    let Some(current) = current else {
        return Vec::new();
    };
    pool.into_iter().filter(|t| same(current, t)).collect()
}

fn rediscover<'a>(
    current: Option<&Track>,
    liked: &'a [Track],
    history: &[Track],
) -> Vec<&'a Track> {
    let mut last_heard: HashMap<&str, usize> = HashMap::new();
    for (age, track) in history.iter().enumerate() {
        if let Some(id) = id_key(&track.id) {
            last_heard.entry(id).or_insert(age);
        }
    }
    let mut favourites = unique(liked, current.and_then(|c| id_key(&c.id)));
    // Never heard counts as the oldest play. The sort is stable, so ties keep the liked order.
    favourites.sort_by_key(|t| {
        let age = id_key(&t.id).and_then(|id| last_heard.get(id));
        Reverse(age.copied().unwrap_or(usize::MAX))
    });
    favourites
}

/// Who a listener reads as the artist of a track. The name comes first, so one
/// artist stays one artist when only some of their tracks carry an id.
#[derive(PartialEq, Eq, Hash)]
enum Performer {
    Named(String),
    Id(String),
    Anonymous(usize),
}

fn performer(track: &Track, position: usize) -> Performer {
    match (
        name_key(&track.artist),
        track.artist_id.as_deref().and_then(id_key),
    ) {
        (Some(name), _) => Performer::Named(name),
        (None, Some(id)) => Performer::Id(id.to_owned()),
        (None, None) => Performer::Anonymous(position),
    }
}

fn variety<'a>(current: Option<&Track>, pool: Vec<&'a Track>) -> Vec<&'a Track> {
    let mut slot_of: HashMap<Performer, usize> = HashMap::new();
    let mut groups: Vec<Vec<&'a Track>> = Vec::new();
    for (position, track) in pool.into_iter().enumerate() {
        let slot = match slot_of.entry(performer(track, position)) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(new) => {
                groups.push(Vec::new());
                *new.insert(groups.len() - 1)
            }
        };
        groups[slot].push(track);
    }
    let after = current.and_then(|c| slot_of.get(&performer(c, usize::MAX)).copied());

    // Keep the first 50 by rounds: every artist's first track, then every
    // artist's second, and so on. Many artists beat many tracks by one artist.
    let mut ranked: Vec<(usize, usize, &'a Track)> = groups
        .iter()
        .enumerate()
        .flat_map(|(slot, tracks)| {
            tracks
                .iter()
                .enumerate()
                .map(move |(round, track)| (round, slot, *track))
        })
        .collect();
    ranked.sort_by_key(|&(round, slot, _)| (round, slot));
    ranked.truncate(MAX_TRACKS);
    let mut shares: Vec<VecDeque<&'a Track>> = vec![VecDeque::new(); groups.len()];
    for (_, slot, track) in ranked {
        shares[slot].push_back(track);
    }

    // Always play the artist with the most tracks left, except the one that just played.
    let mut mix = Vec::new();
    let mut last = after;
    while let Some(slot) = (0..shares.len())
        .filter(|&s| !shares[s].is_empty())
        .max_by_key(|&s| (Some(s) != last, shares[s].len(), Reverse(s)))
    {
        mix.extend(shares[slot].pop_front());
        last = Some(slot);
    }
    mix
}

fn focus(pool: Vec<&Track>) -> Vec<&Track> {
    let mut counts = [0usize; FOCUS_SECS + 1];
    let fits: Vec<(&Track, usize)> = pool
        .into_iter()
        .filter_map(|t| {
            let secs = usize::try_from(t.duration_ms.div_ceil(1_000)).ok()?;
            if !(1..=FOCUS_SECS).contains(&secs) {
                return None;
            }
            counts[secs] += 1;
            (counts[secs] <= MAX_TRACKS.min(FOCUS_SECS / secs)).then_some((t, secs))
        })
        .collect();

    // Bit n records a solution using n tracks. Keep the first path to each
    // (duration, count) so many tiny clips cannot crowd out a full-length mix.
    const ALLOWED: u64 = (1 << (MAX_TRACKS + 1)) - 1;
    let mut reachable = vec![0u64; FOCUS_SECS + 1];
    reachable[0] = 1;
    let mut first = vec![[usize::MAX; MAX_TRACKS + 1]; FOCUS_SECS + 1];
    for (i, &(_, secs)) in fits.iter().enumerate() {
        for total in (secs..=FOCUS_SECS).rev() {
            let mut new = (reachable[total - secs] << 1) & ALLOWED & !reachable[total];
            reachable[total] |= new;
            while new != 0 {
                let count = new.trailing_zeros() as usize;
                first[total][count] = i;
                new &= new - 1;
            }
        }
        if reachable[FOCUS_SECS] != 0 {
            break;
        }
    }

    let mut total = reachable.iter().rposition(|n| *n != 0).unwrap_or(0);
    if total == 0 {
        return vec![];
    }
    let count = (1..=MAX_TRACKS).min_by_key(|&n| first[total][n]).unwrap();
    let mut picked = Vec::with_capacity(count);
    for n in (1..=count).rev() {
        let i = first[total][n];
        picked.push(fits[i].0);
        total -= fits[i].1;
    }
    picked.reverse();
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::{ArtistRef, MediaSource};

    const KINDS: [&str; 8] = [
        "queue_unique",
        "artist_mix",
        "album_mix",
        "rediscover",
        "variety",
        "short_mix",
        "focus_25",
        "long_mix",
    ];

    fn song(id: &str, artist: &str, secs: u64) -> Track {
        Track {
            id: id.into(),
            title: format!("{id} title"),
            artist: artist.into(),
            duration_ms: secs * 1_000,
            thumbnail_url: format!("https://img.example/{id}.jpg"),
            ..Track::default()
        }
    }

    /// Builds tracks from `"id=artist@seconds; ..."`. Seconds default to 200.
    fn roster(spec: &str) -> Vec<Track> {
        spec.split(';')
            .map(|entry| {
                let (id, rest) = entry.split_once('=').expect("id=artist");
                let (artist, secs) = rest.split_once('@').map_or((rest, 200), |(artist, secs)| {
                    (artist, secs.trim().parse().expect("seconds"))
                });
                song(id.trim(), artist.trim(), secs)
            })
            .collect()
    }

    fn numbered(prefix: &str, count: usize, artist: &str, secs: u64) -> Vec<Track> {
        (0..count)
            .map(|n| song(&format!("{prefix}{n}"), artist, secs))
            .collect()
    }

    fn by_id(track: Track, artist_id: &str) -> Track {
        Track {
            artist_id: Some(artist_id.into()),
            ..track
        }
    }

    fn on_album(id: &str, artist: &str, title: &str, album_id: Option<&str>) -> Track {
        Track {
            album: Some(title.into()),
            album_id: album_id.map(Into::into),
            ..song(id, artist, 200)
        }
    }

    fn ids(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|t| t.id.as_str()).collect()
    }

    fn total_ms(tracks: &[Track]) -> u64 {
        tracks.iter().map(|t| t.duration_ms).sum()
    }

    fn queue_only(kind: &str, current: Option<&Track>, queue: &[Track]) -> Vec<Track> {
        plan(kind, current, queue, &[], &[])
    }

    fn neighbours_share_an_artist(tracks: &[Track]) -> bool {
        tracks
            .windows(2)
            .any(|pair| pair[0].artist == pair[1].artist)
    }

    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % bound
        }
    }

    #[test]
    fn unknown_kinds_give_nothing() {
        let queue = roster("a=A");
        for kind in [
            "",
            "mix",
            "QUEUE_UNIQUE",
            "queue-unique",
            " queue_unique",
            "queue_unique ",
        ] {
            let out = plan(kind, Some(&queue[0]), &queue, &queue, &queue);
            assert!(out.is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn no_candidates_give_nothing_for_every_kind() {
        let current = song("now", "A", 200);
        for kind in KINDS {
            assert!(plan(kind, None, &[], &[], &[]).is_empty(), "{kind}");
            assert!(
                plan(kind, Some(&current), &[], &[], &[]).is_empty(),
                "{kind}"
            );
        }
    }

    #[test]
    fn returned_tracks_are_the_untouched_originals() {
        let rich = |id: &str, secs: u64| Track {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Eve".into(),
            artist_id: Some("UC_EVE".into()),
            artists: Vec::new(),
            album: Some("Album".into()),
            album_id: Some("MPREb_1".into()),
            duration_ms: secs * 1_000 + 250,
            thumbnail_url: format!("https://img.example/{id}.jpg"),
            is_explicit: true,
            is_liked: true,
            is_cached: true,
            source: MediaSource::Local,
            local_path: Some(format!("C:/music/{id}.flac")),
        };
        let current = rich("now", 200);
        let queue = [rich("q1", 120), rich("q2", 400)];
        let (liked, history) = ([rich("l1", 130), rich("l2", 410)], [rich("h1", 140)]);
        let originals: Vec<&Track> = queue.iter().chain(&liked).chain(&history).collect();
        for kind in KINDS {
            let out = plan(kind, Some(&current), &queue, &liked, &history);
            assert!(!out.is_empty(), "{kind} found nothing");
            assert!(
                out.iter().all(|t| originals.contains(&t)),
                "{kind} changed a track"
            );
        }
    }

    #[test]
    fn queue_unique_keeps_the_first_of_each_id_in_order() {
        let mut queue = roster("a=A; b=B");
        queue.extend([song("", "A", 200), song("   ", "A", 200)]);
        queue.push(Track {
            title: "later copy".into(),
            ..song("a", "A", 200)
        });
        queue.extend(roster("AbC=A; abc=A; c=C; b=B"));
        let out = queue_only("queue_unique", None, &queue);
        assert_eq!(ids(&out), ["a", "b", "AbC", "abc", "c"]);
        assert_eq!(out[0], queue[0]);
    }

    #[test]
    fn queue_unique_reads_only_the_queue() {
        let current = song("now", "A", 200);
        let mut queue = roster("a=A");
        queue.extend([current.clone(), song("a", "A", 200)]);
        let out = plan(
            "queue_unique",
            Some(&current),
            &queue,
            &roster("l=A"),
            &roster("h=A"),
        );
        assert_eq!(ids(&out), ["a", "now"]);
    }

    #[test]
    fn queue_unique_stops_at_fifty_distinct_tracks() {
        let doubled: Vec<Track> = (0..120)
            .map(|n| song(&format!("t{}", n / 2), "A", 200))
            .collect();
        let out = queue_only("queue_unique", None, &doubled);
        assert_eq!(out.len(), 50);
        assert_eq!((out[0].id.as_str(), out[49].id.as_str()), ("t0", "t49"));

        let huge: Vec<Track> = (0..20_000)
            .map(|n| song(&format!("t{}", n % 5_000), "A", 200))
            .collect();
        assert_eq!(queue_only("queue_unique", None, &huge).len(), 50);
    }

    #[test]
    fn artist_mix_follows_artist_ids_across_every_source() {
        let eve = |id: &str, name: &str, artist_id: &str| by_id(song(id, name, 200), artist_id);
        let current = eve("now", "Eve", "UC_EVE");
        let queue = [
            eve("q1", "Eve", "UC_EVE"),
            eve("q2", "Eve", "UC_EVE_TOPIC"),
            song("q3", "Ado", 200),
        ];
        let liked = [eve("l1", "EVE", "UC_EVE")];
        let history = [
            eve("h1", "Eve (live)", "UC_EVE"),
            eve("h2", "Eve 2", "UC_OTHER"),
        ];
        let out = plan("artist_mix", Some(&current), &queue, &liked, &history);
        assert_eq!(ids(&out), ["q1", "q2", "l1", "h1"]);
    }

    #[test]
    fn artist_mix_matches_whole_names_up_to_case_width_and_spacing() {
        let current = song("now", "Hikaru Utada", 200);
        let names = [
            "hikaru utada",
            "ＨＩＫＡＲＵ　ＵＴＡＤＡ",
            "  Hikaru \t  Utada \u{3000}",
            "HikaruUtada",
            "Hikaru Utada!",
            "Hikaru Utada Jr",
            "Utada",
        ];
        let queue: Vec<Track> = names
            .iter()
            .enumerate()
            .map(|(n, name)| song(&format!("n{n}"), name, 200))
            .collect();
        let out = queue_only("artist_mix", Some(&current), &queue);
        assert_eq!(ids(&out), ["n0", "n1", "n2"]);
    }

    #[test]
    fn artist_mix_falls_back_to_the_name_of_the_first_credited_artist() {
        let duet = Track {
            artists: vec![
                ArtistRef {
                    name: "Eve".into(),
                    id: None,
                },
                ArtistRef {
                    name: "suis".into(),
                    id: None,
                },
            ],
            ..song("d", "Eve & suis", 200)
        };
        let queue = [
            song("a", "Eve", 200),
            by_id(song("b", "Eve", 200), "UC_EVE"),
            by_id(song("c", "Eve", 200), "UC_EVE_TOPIC"),
            duet,
        ];
        for current in [
            by_id(song("now", "Eve", 200), "UC_EVE"),
            song("now", "Eve", 200),
        ] {
            let out = queue_only("artist_mix", Some(&current), &queue);
            assert_eq!(ids(&out), ["a", "b", "c", "d"]);
        }
    }

    #[test]
    fn artist_mix_needs_a_usable_artist_on_the_current_track() {
        let queue = roster("a=Unknown Artist; b=unknown; c=; d=Eve");
        assert!(queue_only("artist_mix", None, &queue).is_empty());
        for name in ["Unknown Artist", "Unknown", "", "  "] {
            let current = song("now", name, 200);
            assert!(
                queue_only("artist_mix", Some(&current), &queue).is_empty(),
                "{name:?}"
            );
        }
    }

    #[test]
    fn artist_mix_leaves_out_current_and_keeps_the_earliest_copy() {
        let current = song("now", "Eve", 200);
        let queue = [current.clone(), song("a", "Eve", 200)];
        let liked = [Track {
            title: "from liked".into(),
            ..song("a", "Eve", 200)
        }];
        let history = roster("now=Eve; a=Eve; b=Eve");
        let out = plan("artist_mix", Some(&current), &queue, &liked, &history);
        assert_eq!(ids(&out), ["a", "b"]);
        assert_eq!(out[0].title, "a title", "the queue copy wins over liked");
    }

    #[test]
    fn artist_mix_orders_queue_then_liked_then_history_and_stops_at_fifty() {
        let current = song("now", "Eve", 200);
        let queue = numbered("q", 30, "Eve", 200);
        let liked = numbered("l", 30, "Eve", 200);
        let history = numbered("h", 30, "Eve", 200);
        let out = plan("artist_mix", Some(&current), &queue, &liked, &history);
        assert_eq!(out.len(), 50);
        assert_eq!(ids(&out)[28..32], ["q28", "q29", "l0", "l1"]);
        assert_eq!(out[49].id, "l19");
    }

    #[test]
    fn album_mix_follows_the_album_id_even_across_artists() {
        let current = on_album("now", "Various", "Compilation", Some("MPREb_C"));
        let queue = [
            on_album("a", "Artist One", "Compilation", Some("MPREb_C")),
            on_album("b", "Artist Two", "Compilation", Some("MPREb_D")),
        ];
        let history = [on_album("c", "Artist Three", "Renamed", Some("MPREb_C"))];
        let out = plan("album_mix", Some(&current), &queue, &[], &history);
        assert_eq!(ids(&out), ["a", "c"]);
    }

    #[test]
    fn album_mix_matches_whole_titles_by_the_same_artist() {
        let current = on_album("now", "Artist A", "Greatest Hits", None);
        let queue = [
            on_album("a", "Artist B", "Greatest Hits", None),
            on_album("b", "Artist A", "greatest hits", None),
            on_album("c", "artist a", "Greatest Hits ", None),
            on_album("d", "Artist A", "Greatest Hits Vol. 2", None),
            on_album("e", "Artist A", "The Greatest Hits", None),
        ];
        assert_eq!(
            ids(&queue_only("album_mix", Some(&current), &queue)),
            ["b", "c"]
        );
    }

    #[test]
    fn album_mix_treats_two_different_album_ids_as_two_albums() {
        let current = on_album("now", "A", "Hits", Some("MPREb_1"));
        let queue = [
            on_album("a", "A", "Hits", Some("MPREb_2")),
            on_album("b", "A", "Hits", None),
        ];
        assert_eq!(
            ids(&queue_only("album_mix", Some(&current), &queue)),
            ["b"],
            "a track with no album id still matches by title and artist"
        );
    }

    #[test]
    fn album_mix_checks_the_artist_when_it_falls_back_to_the_title() {
        let current = by_id(on_album("now", "Eve", "Hits", None), "UC1");
        let queue = [
            by_id(on_album("a", "Ado", "Hits", None), "UC2"),
            by_id(on_album("b", "Eve", "Hits", None), "UC3"),
        ];
        assert_eq!(ids(&queue_only("album_mix", Some(&current), &queue)), ["b"]);
    }

    #[test]
    fn album_mix_needs_an_album_on_the_current_track() {
        let queue = [on_album("a", "A", "Hits", Some("MPREb_1"))];
        let currents = [
            song("now", "A", 200),
            on_album("now", "A", "   ", None),
            on_album("now", "A", "Unknown Album", None),
        ];
        for current in &currents {
            assert!(queue_only("album_mix", Some(current), &queue).is_empty());
        }
        assert!(queue_only("album_mix", None, &queue).is_empty());
    }

    #[test]
    fn rediscover_puts_unheard_likes_first_then_the_stalest() {
        let liked = numbered("l", 5, "A", 200);
        let history = roster("l2=A; x=A; l0=A; l4=A");
        let out = plan("rediscover", None, &[], &liked, &history);
        assert_eq!(ids(&out), ["l1", "l3", "l4", "l0", "l2"]);
    }

    #[test]
    fn rediscover_judges_a_track_by_its_latest_play() {
        let out = plan(
            "rediscover",
            None,
            &[],
            &roster("a=A; b=A"),
            &roster("a=A; b=A; a=A"),
        );
        assert_eq!(ids(&out), ["b", "a"]);
    }

    #[test]
    fn rediscover_only_draws_from_likes() {
        let (queue, history) = (roster("q=A"), roster("h=A"));
        assert!(plan("rediscover", None, &queue, &[], &history).is_empty());
        let out = plan("rediscover", None, &queue, &roster("l=A"), &history);
        assert_eq!(ids(&out), ["l"]);
    }

    #[test]
    fn rediscover_leaves_out_current_blank_ids_and_repeats() {
        let current = song("now", "A", 200);
        let mut liked = roster("now=A");
        liked.push(song("", "A", 200));
        liked.extend(roster("a=A; a=A; b=A"));
        let out = plan("rediscover", Some(&current), &[], &liked, &[]);
        assert_eq!(ids(&out), ["a", "b"]);
    }

    #[test]
    fn rediscover_stops_at_fifty_and_prefers_the_stalest() {
        let liked = numbered("l", 120, "A", 200);
        let history: Vec<Track> = liked[..100].to_vec();
        let out = plan("rediscover", None, &[], &liked, &history);
        assert_eq!(out.len(), 50);
        assert_eq!(ids(&out)[18..22], ["l118", "l119", "l99", "l98"]);
        assert_eq!(out[49].id, "l70");
    }

    #[test]
    fn variety_alternates_a_dominant_artist_with_everyone_else() {
        let queue = roster("x0=X; x1=X; x2=X; x3=X; x4=X; b1=B1; b2=B2; b3=B3; b4=B4");
        let out = queue_only("variety", None, &queue);
        assert_eq!(
            ids(&out),
            ["x0", "b1", "x1", "b2", "x2", "b3", "x3", "b4", "x4"]
        );
    }

    #[test]
    fn variety_does_not_open_with_the_artist_that_is_playing() {
        let current = song("now", "X", 200);
        let queue = roster("x1=X; x2=X; y1=Y; y2=Y");
        let out = queue_only("variety", Some(&current), &queue);
        assert_eq!(ids(&out), ["y1", "x1", "y2", "x2"]);
    }

    #[test]
    fn variety_reads_one_name_as_one_artist_even_across_ids() {
        let queue = [
            by_id(song("a", "Eve", 200), "UC1"),
            by_id(song("b", "Eve", 200), "UC2"),
            song("c", "Ado", 200),
        ];
        assert_eq!(ids(&queue_only("variety", None, &queue)), ["a", "c", "b"]);
    }

    #[test]
    fn variety_groups_nameless_tracks_by_id_and_leaves_unknowns_alone() {
        let nameless = [
            by_id(song("n1", "", 200), "UC9"),
            by_id(song("n2", "", 200), "UC9"),
            song("z", "Zed", 200),
        ];
        assert_eq!(
            ids(&queue_only("variety", None, &nameless)),
            ["n1", "z", "n2"]
        );

        let unknown = roster("u1=; u2=Unknown; x1=X");
        assert_eq!(
            ids(&queue_only("variety", None, &unknown)),
            ["u1", "u2", "x1"],
            "tracks with no usable artist are never treated as one artist"
        );
    }

    #[test]
    fn variety_trims_a_big_artist_before_a_small_one() {
        let mut queue = numbered("x", 100, "X", 200);
        for n in 0..10 {
            queue.extend(numbered(&format!("o{n}-"), 5, &format!("other {n}"), 200));
        }
        let out = queue_only("variety", None, &queue);
        let count = |name: &str| out.iter().filter(|t| t.artist == name).count();
        assert_eq!(out.len(), 50);
        assert!(count("X") <= 5, "X took {}", count("X"));
        assert!((0..10).all(|n| count(&format!("other {n}")) >= 4));
        assert!(!neighbours_share_an_artist(&out));
    }

    #[test]
    fn variety_never_repeats_a_neighbour_when_the_counts_allow_it() {
        let mut rng = Lcg(3);
        for round in 0..300 {
            let artists = 1 + rng.below(8);
            let count = 1 + rng.below(70) as usize;
            let queue: Vec<Track> = (0..count)
                .map(|n| {
                    song(
                        &format!("t{n}"),
                        &format!("artist {}", rng.below(artists)),
                        200,
                    )
                })
                .collect();
            let out = queue_only("variety", None, &queue);
            assert_eq!(out.len(), count.min(50), "round {round}");
            if artists == 1 {
                assert_eq!(ids(&out), ids(&queue[..out.len()]), "round {round}");
            }

            let mut counts: HashMap<&str, usize> = HashMap::new();
            for track in &out {
                *counts.entry(track.artist.as_str()).or_default() += 1;
            }
            let most = counts.values().copied().max().unwrap_or(0);
            if most <= out.len().div_ceil(2) {
                assert!(!neighbours_share_an_artist(&out), "round {round}: {out:?}");
            }
        }
    }

    #[test]
    fn short_mix_keeps_tracks_of_three_minutes_or_less() {
        let queue = roster("a=A@179; b=A@180; c=A@181; d=A@0; e=A@5");
        assert_eq!(ids(&queue_only("short_mix", None, &queue)), ["a", "b", "e"]);
    }

    #[test]
    fn long_mix_keeps_tracks_of_five_minutes_or_more() {
        let queue = roster("a=A@299; b=A@300; c=A@301; d=A@0; e=A@1200");
        assert_eq!(ids(&queue_only("long_mix", None, &queue)), ["b", "c", "e"]);
    }

    #[test]
    fn length_kinds_draw_from_queue_liked_and_history_without_current() {
        for (kind, secs) in [("short_mix", 100), ("long_mix", 400), ("focus_25", 100)] {
            let current = song("now", "A", secs);
            let queue = [song("q", "A", secs), current.clone()];
            let liked = [song("q", "A", secs), song("l", "A", secs)];
            let history = [song("h", "A", secs), song("l", "A", secs), current.clone()];
            let out = plan(kind, Some(&current), &queue, &liked, &history);
            assert_eq!(ids(&out), ["q", "l", "h"], "{kind}");
        }
    }

    #[test]
    fn focus_25_keeps_the_best_fit_under_the_card_limit_even_with_tiny_tracks() {
        let mut queue = numbered("intro", 60, "A", 25);
        queue.push(song("longer", "B", 300));
        let out = queue_only("focus_25", None, &queue);
        assert_eq!(total_ms(&out), 1_500_000);
        assert_eq!(out.len(), 49);
        assert_eq!(out.last().unwrap().id, "longer");
    }

    #[test]
    fn focus_25_prefers_the_exact_fit_over_filling_in_order() {
        let queue = roster("a=A@600; b=A@1200; c=A@300");
        let out = queue_only("focus_25", None, &queue);
        assert_eq!(ids(&out), ["b", "c"]);
        assert_eq!(total_ms(&out), 1_500_000);
    }

    #[test]
    fn focus_25_prefers_earlier_candidates_when_totals_tie() {
        let queue = numbered("t", 7, "A", 300);
        let out = queue_only("focus_25", None, &queue);
        assert_eq!(ids(&out), ["t0", "t1", "t2", "t3", "t4"]);
    }

    #[test]
    fn focus_25_never_passes_the_limit_even_by_a_millisecond() {
        let over = Track {
            duration_ms: 750_001,
            ..song("a", "A", 0)
        };
        let exact = Track {
            duration_ms: 750_000,
            ..song("b", "A", 0)
        };
        let out = queue_only("focus_25", None, &[over, exact]);
        assert_eq!(ids(&out), ["a"]);
        assert!(total_ms(&out) <= 1_500_000);
    }

    #[test]
    fn focus_25_skips_tracks_that_cannot_fit_or_have_no_length() {
        let queue = roster("none=A@0; huge=A@1501; exact=A@1500; small=A@60");
        assert_eq!(ids(&queue_only("focus_25", None, &queue)), ["exact"]);
        assert!(queue_only("focus_25", None, &queue[..2]).is_empty());
    }

    #[test]
    fn focus_25_returns_what_it_has_without_padding() {
        let out = queue_only("focus_25", None, &roster("a=A@180; b=A@200"));
        assert_eq!(ids(&out), ["a", "b"]);
        assert_eq!(total_ms(&out), 380_000);
    }

    #[test]
    fn focus_25_trims_a_crowd_of_tiny_clips_to_fifty() {
        let out = queue_only("focus_25", None, &numbered("t", 200, "A", 10));
        assert_eq!(out.len(), 50);
        assert_eq!((out[0].id.as_str(), out[49].id.as_str()), ("t0", "t49"));
        assert!(total_ms(&out) <= 1_500_000);
    }

    #[test]
    fn focus_25_gets_as_close_to_the_limit_as_any_choice_can() {
        let mut rng = Lcg(11);
        for round in 0..200 {
            let count = 1 + rng.below(12) as usize;
            let pool: Vec<Track> = (0..count)
                .map(|n| song(&format!("t{n}"), "A", 20 + rng.below(700)))
                .collect();
            let best = (0u32..1 << count)
                .map(|mask| {
                    pool.iter()
                        .enumerate()
                        .filter(|(n, _)| (mask >> n) & 1 == 1)
                        .map(|(_, t)| t.duration_ms / 1_000)
                        .sum::<u64>()
                })
                .filter(|&secs| secs <= 1_500)
                .max()
                .unwrap_or(0);
            let got = total_ms(&queue_only("focus_25", None, &pool)) / 1_000;
            assert_eq!(got, best, "round {round}");
        }
    }

    #[test]
    fn large_inputs_stay_capped_unique_and_original() {
        let make = |prefix: &str, count: usize| -> Vec<Track> {
            (0..count)
                .map(|n| {
                    let k = n % 1_500;
                    Track {
                        artist_id: Some(format!("UC{}", k % 300)),
                        artists: Vec::new(),
                        album: Some(format!("album {}", k % 90)),
                        ..song(
                            &format!("{prefix}{k}"),
                            &format!("artist {}", k % 300),
                            60 + (k as u64 * 37) % 700,
                        )
                    }
                })
                .collect()
        };
        let (queue, liked, history) = (make("q", 3_000), make("l", 2_000), make("q", 1_000));
        let current = queue[7].clone();
        let originals: Vec<&Track> = queue.iter().chain(&liked).chain(&history).collect();
        for kind in KINDS {
            let out = plan(kind, Some(&current), &queue, &liked, &history);
            let distinct: HashSet<&str> = ids(&out).into_iter().collect();
            assert!(
                !out.is_empty() && out.len() <= 50,
                "{kind} returned {}",
                out.len()
            );
            assert_eq!(distinct.len(), out.len(), "{kind} repeated an id");
            assert!(out.iter().all(|t| originals.contains(&t)), "{kind}");
        }
        let varied = plan("variety", Some(&current), &queue, &liked, &history);
        let artists: HashSet<&str> = varied.iter().map(|t| t.artist.as_str()).collect();
        assert_eq!((varied.len(), artists.len()), (50, 50));
    }

    #[test]
    fn invariants_hold_for_generated_inputs() {
        const LENGTHS: [u64; 10] = [0, 45, 150, 180, 181, 299, 300, 301, 900, 1_500];
        let scatter_one = |rng: &mut Lcg| {
            let n = rng.below(40);
            let id = if n == 39 {
                String::new()
            } else {
                format!("t{n}")
            };
            Track {
                artist_id: (n % 3 < 2).then(|| format!("UC{}", n % 7)),
                artists: Vec::new(),
                album: (n % 4 < 3).then(|| format!("album {}", n % 5)),
                album_id: (n % 4 == 2).then(|| format!("MPREb_{}", n % 5)),
                ..song(
                    &id,
                    &format!("artist {}", n % 7),
                    LENGTHS[(n % 10) as usize],
                )
            }
        };
        let scatter = |rng: &mut Lcg| -> Vec<Track> {
            let count = rng.below(30);
            (0..count).map(|_| scatter_one(rng)).collect()
        };

        let mut rng = Lcg(2026);
        for round in 0..300 {
            let (queue, liked, history) = (scatter(&mut rng), scatter(&mut rng), scatter(&mut rng));
            let current = (rng.below(4) != 0).then(|| scatter_one(&mut rng));
            let inputs: Vec<&Track> = queue.iter().chain(&liked).chain(&history).collect();
            for kind in KINDS {
                let out = plan(kind, current.as_ref(), &queue, &liked, &history);
                let label = format!("round {round} {kind}");
                assert_eq!(
                    out,
                    plan(kind, current.as_ref(), &queue, &liked, &history),
                    "{label}"
                );
                let distinct: HashSet<&str> = ids(&out).into_iter().collect();
                assert!(
                    out.len() <= 50 && distinct.len() == out.len(),
                    "{label}: size or repeat"
                );
                assert!(
                    !distinct.contains("") && !distinct.contains("   "),
                    "{label}: blank id"
                );
                assert!(
                    out.iter().all(|t| inputs.contains(&t)),
                    "{label}: not an input"
                );
                let left_out = current.as_ref().filter(|_| kind != "queue_unique");
                assert!(
                    out.iter().all(|t| Some(&t.id) != left_out.map(|c| &c.id)),
                    "{label}"
                );
                match kind {
                    "short_mix" => assert!(
                        out.iter().all(|t| (1..=180_000).contains(&t.duration_ms)),
                        "{label}"
                    ),
                    "long_mix" => assert!(out.iter().all(|t| t.duration_ms >= 300_000), "{label}"),
                    "focus_25" => assert!(
                        total_ms(&out) <= 1_500_000 && out.iter().all(|t| t.duration_ms > 0),
                        "{label}"
                    ),
                    _ => {}
                }
            }
        }
    }
}
