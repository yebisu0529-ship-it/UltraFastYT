//! How a track list of the library is shown: its display order, its count and its total length.
//!
//! An order only decides where each row is drawn. It never reorders a playlist, the liked tracks
//! or the queue. Every row keeps its index in the source list, so the track a row shows is the
//! track its buttons act on, and two copies of one track stay two rows.
//!
//! Work happens only when the list, the filter text or the order changed. A steady frame costs a
//! few comparisons.

use std::{
    cmp::Ordering,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
};

use gpui::{App, Div, ParentElement, Styled, div};
use gpui_component::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use rytm_core::Track;

use super::AppCx;
use crate::{
    app::UltraFastApp,
    i18n::{Locale, tr_pair},
    views::stage::queue_filter::fold,
};

/// A property of a track that a list can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Title,
    Artist,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Ascending,
    Descending,
}

/// The order a track list is shown in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    /// The list's own order, such as playlist order or newest like first.
    #[default]
    Source,
    By(Column, Direction),
}

impl Order {
    /// The direction in which `column` orders the list, if it does.
    fn direction(self, column: Column) -> Option<Direction> {
        match self {
            Self::By(by, direction) if by == column => Some(direction),
            _ => None,
        }
    }

    /// The order after the button of `column` is pressed: ascending, then descending on the
    /// next press.
    fn pressed(self, column: Column) -> Self {
        match self.direction(column) {
            Some(Direction::Ascending) => Self::By(column, Direction::Descending),
            _ => Self::By(column, Direction::Ascending),
        }
    }
}

impl Column {
    const ALL: [Self; 3] = [Self::Title, Self::Artist, Self::Duration];

    fn name(self, locale: Locale) -> &'static str {
        match self {
            Self::Title => tr_pair(locale, "Title", "曲名"),
            Self::Artist => tr_pair(locale, "Artist", "アーティスト"),
            Self::Duration => tr_pair(locale, "Duration", "長さ"),
        }
    }

    /// The button text, with an arrow while the column orders the list.
    fn label(self, direction: Option<Direction>, locale: Locale) -> String {
        let name = self.name(locale);
        match direction {
            None => name.to_owned(),
            Some(Direction::Ascending) => format!("{name} ↑"),
            Some(Direction::Descending) => format!("{name} ↓"),
        }
    }

    /// What pressing the button does, for its tooltip and for assistive technology.
    fn hint(self, direction: Option<Direction>, locale: Locale) -> String {
        let name = self.name(locale);
        match (direction, locale) {
            (None, Locale::En) => format!("Sort by {}", name.to_lowercase()),
            (None, Locale::Ja) => format!("{name}で並べ替え"),
            (Some(Direction::Ascending), Locale::En) => format!(
                "Sorted by {}, ascending. Press again for descending.",
                name.to_lowercase()
            ),
            (Some(Direction::Ascending), Locale::Ja) => {
                format!("{name}の昇順で表示中。もう一度押すと降順になります。")
            }
            (Some(Direction::Descending), Locale::En) => format!(
                "Sorted by {}, descending. Press again for ascending.",
                name.to_lowercase()
            ),
            (Some(Direction::Descending), Locale::Ja) => {
                format!("{name}の降順で表示中。もう一度押すと昇順になります。")
            }
        }
    }
}

/// The key a name sorts by. Letter case, character width, kana type and accents do not matter.
fn text_key(name: &str) -> Option<String> {
    Some(fold(name)).filter(|key| !key.is_empty())
}

/// Sorts `rows` by `key`. Rows with equal keys keep their order, and rows without a key go last
/// in both directions.
fn sort_by_key<K: Ord>(rows: &mut [usize], direction: Direction, key: impl Fn(usize) -> Option<K>) {
    let mut keyed: Vec<(Option<K>, usize)> = rows.iter().map(|&row| (key(row), row)).collect();
    keyed.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) => match direction {
            Direction::Ascending => a.cmp(b),
            Direction::Descending => b.cmp(a),
        },
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    for (slot, (_, row)) in rows.iter_mut().zip(keyed) {
        *slot = row;
    }
}

/// The lower-case words of the filter text. A listed track contains every one of them in its
/// title, artist or album.
#[derive(Debug, Default, PartialEq, Eq)]
struct Needle(Vec<String>);

impl Needle {
    fn parse(query: &str) -> Self {
        Self(
            query
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        )
    }

    fn matches(&self, track: &Track) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let text = format!(
            "{} {} {}",
            track.title,
            track.artist,
            track.album.as_deref().unwrap_or("")
        )
        .to_lowercase();
        self.0.iter().all(|word| text.contains(word.as_str()))
    }
}

/// A track list as shown: which tracks, in which order, and what they add up to.
#[derive(Debug, Default, Clone)]
pub(super) struct Listing {
    /// Source indexes of the shown tracks, in display order.
    rows: Rc<[usize]>,
    /// Tracks in the source list, shown or not.
    total: usize,
    /// Summed length of the shown tracks that state one.
    duration_ms: u64,
    /// Shown tracks that state no length. They make the sum a lower bound.
    untimed: usize,
}

impl Listing {
    fn of(tracks: &[Track], needle: &Needle, order: Order) -> Self {
        let mut rows: Vec<usize> = (0..tracks.len())
            .filter(|&row| needle.matches(&tracks[row]))
            .collect();
        match order {
            Order::Source => {}
            Order::By(Column::Title, direction) => {
                sort_by_key(&mut rows, direction, |row| text_key(&tracks[row].title));
            }
            Order::By(Column::Artist, direction) => {
                sort_by_key(&mut rows, direction, |row| text_key(&tracks[row].artist));
            }
            Order::By(Column::Duration, direction) => {
                sort_by_key(&mut rows, direction, |row| {
                    Some(tracks[row].duration_ms).filter(|&ms| ms > 0)
                });
            }
        }
        let lengths = rows.iter().map(|&row| tracks[row].duration_ms);
        let duration_ms = lengths.clone().fold(0, u64::saturating_add);
        let untimed = lengths.filter(|&ms| ms == 0).count();
        Self {
            rows: rows.into(),
            total: tracks.len(),
            duration_ms,
            untimed,
        }
    }

    /// The number of shown tracks.
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The number of tracks in the source list, shown or not.
    pub(super) fn total(&self) -> usize {
        self.total
    }

    /// The tracks drawn at `range` of the list, each with its index in `tracks`.
    pub(super) fn visible<'a>(
        &'a self,
        tracks: &'a [Track],
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, &'a Track)> {
        let end = range.end.min(self.rows.len());
        self.rows[range.start.min(end)..end]
            .iter()
            .filter_map(|&row| Some((row, tracks.get(row)?)))
    }

    /// The shown tracks in display order, and where the track at `row` of the list stands.
    pub(super) fn play_order(&self, tracks: &[Track], row: usize) -> (Vec<Track>, usize) {
        let start = self.rows.iter().position(|&shown| shown == row);
        let shown = self.rows.iter().filter_map(|&row| tracks.get(row).cloned());
        (shown.collect(), start.unwrap_or_default())
    }

    /// Count and total length of the shown tracks, such as `128 tracks · 7 hr 42 min`.
    pub(super) fn summary(&self, locale: Locale) -> String {
        let shown = self.rows.len();
        let count = match (shown == self.total, locale) {
            (true, Locale::En) if shown == 1 => "1 track".to_owned(),
            (true, Locale::En) => format!("{shown} tracks"),
            (true, Locale::Ja) => format!("全 {shown} 曲"),
            (false, Locale::En) => format!("{shown} of {}", self.total),
            (false, Locale::Ja) => format!("{} 曲中 {shown} 件", self.total),
        };
        match self.length(locale) {
            Some(length) => format!("{count} · {length}"),
            None => count,
        }
    }

    /// The total length in words, or nothing when no shown track states a length.
    fn length(&self, locale: Locale) -> Option<String> {
        let length = length_words(self.duration_ms, locale)?;
        Some(if self.untimed == 0 {
            length
        } else {
            format!("{length}{}", tr_pair(locale, "+", "以上"))
        })
    }
}

/// Count and total length of a whole list.
pub(super) fn total(tracks: &[Track], locale: Locale) -> String {
    Listing::of(tracks, &Needle::default(), Order::Source).summary(locale)
}

/// A length such as `7 hr 42 min`, or nothing when it is under a second.
pub(super) fn length_words(ms: u64, locale: Locale) -> Option<String> {
    let seconds = ms / 1_000;
    if seconds == 0 {
        return None;
    }
    let unit = |amount: u64, en: &'static str, ja: &'static str| {
        format!("{amount} {}", tr_pair(locale, en, ja))
    };
    let (hours, minutes) = (seconds / 3_600, seconds / 60 % 60);
    Some(match (hours, minutes) {
        (0, 0) => unit(seconds, "sec", "秒"),
        (0, _) if !seconds.is_multiple_of(60) => format!(
            "{} {}",
            unit(minutes, "min", "分"),
            unit(seconds % 60, "sec", "秒")
        ),
        (0, _) => unit(minutes, "min", "分"),
        (_, 0) => unit(hours, "hr", "時間"),
        _ => format!(
            "{} {}",
            unit(hours, "hr", "時間"),
            unit(minutes, "min", "分")
        ),
    })
}

/// Feeds the parts of `track` that filtering, ordering and the total length read.
fn feed(hasher: &mut DefaultHasher, track: &Track) {
    track.title.hash(hasher);
    track.artist.hash(hasher);
    track.album.hash(hasher);
    track.duration_ms.hash(hasher);
}

fn fingerprint<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for track in tracks {
        feed(&mut hasher, track);
    }
    hasher.finish()
}

/// What a frame can tell about a list without reading all of it: where it is stored, how long
/// it is, and three of its tracks. A list that keeps its stamp is taken as unchanged. The
/// library replaces its lists whole or adds and removes single tracks, and each of those changes
/// the stamp.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    address: usize,
    len: usize,
    sample: u64,
}

impl Stamp {
    fn of(tracks: &[Track]) -> Self {
        let sample = [0, tracks.len() / 2, tracks.len().saturating_sub(1)];
        Self {
            address: tracks.as_ptr().addr(),
            len: tracks.len(),
            sample: fingerprint(sample.into_iter().filter_map(|at| tracks.get(at))),
        }
    }
}

#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Work {
    /// Passes over a whole list to see whether it changed.
    scans: u32,
    /// Listings filtered and ordered from scratch.
    builds: u32,
}

/// The listing of the track list on screen, kept between frames. Pure, so it is testable without
/// a window.
#[derive(Default)]
pub(super) struct ListingCache {
    seen: Option<Stamp>,
    fingerprint: u64,
    query: String,
    needle: Needle,
    order: Order,
    listing: Listing,
    #[cfg(test)]
    work: Work,
}

impl ListingCache {
    /// Brings the listing up to date with `tracks`, the filter text `query` and `order`, and
    /// returns it.
    pub(super) fn sync(&mut self, tracks: &[Track], query: &str, order: Order) -> Listing {
        let stamp = Stamp::of(tracks);
        let mut stale = false;
        if self.seen != Some(stamp) {
            #[cfg(test)]
            {
                self.work.scans += 1;
            }
            let fingerprint = fingerprint(tracks);
            stale = self.seen.is_none() || fingerprint != self.fingerprint;
            self.seen = Some(stamp);
            self.fingerprint = fingerprint;
        }
        if self.query != query {
            let needle = Needle::parse(query);
            stale |= needle != self.needle;
            self.needle = needle;
            query.clone_into(&mut self.query);
        }
        stale |= self.order != order;
        self.order = order;
        if stale {
            #[cfg(test)]
            {
                self.work.builds += 1;
            }
            self.listing = Listing::of(tracks, &self.needle, order);
        }
        self.listing.clone()
    }
}

/// The line above a track list: its count and total length unless the page already says them, and
/// the buttons that order it. `pick` receives the order a pressed button asks for.
pub(super) fn header(
    app: &UltraFastApp,
    listing: &Listing,
    summary: bool,
    order: Order,
    pick: impl Fn(Order, &mut App) + Clone + 'static,
    cx: &AppCx<'_>,
) -> Div {
    let locale = app.store.locale;
    let choice = |index: usize, label: String, hint: String, selected: bool, next: Order| {
        let pick = pick.clone();
        Button::new(("library-order", index))
            .ghost()
            .small()
            .label(label)
            .selected(selected)
            .tooltip(hint.clone())
            .accessibility_label(hint)
            .on_click(cx.listener(move |_, _, _, cx| pick(next, cx)))
    };
    let source = choice(
        0,
        tr_pair(locale, "Original order", "元の順").to_owned(),
        tr_pair(
            locale,
            "Show the list in its own order",
            "並べ替えずに元の順序で表示",
        )
        .to_owned(),
        order == Order::Source,
        Order::Source,
    );
    let columns = Column::ALL.into_iter().enumerate().map(|(index, column)| {
        let direction = order.direction(column);
        choice(
            index + 1,
            column.label(direction, locale),
            column.hint(direction, locale),
            direction.is_some(),
            order.pressed(column),
        )
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_3()
        .gap_y_1()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .children(summary.then(|| listing.summary(locale))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(source)
                .children(columns),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE_UP: Order = Order::By(Column::Title, Direction::Ascending);
    const TITLE_DOWN: Order = Order::By(Column::Title, Direction::Descending);
    const ARTIST_UP: Order = Order::By(Column::Artist, Direction::Ascending);
    const ARTIST_DOWN: Order = Order::By(Column::Artist, Direction::Descending);
    const DURATION_UP: Order = Order::By(Column::Duration, Direction::Ascending);
    const DURATION_DOWN: Order = Order::By(Column::Duration, Direction::Descending);

    fn track(id: &str, title: &str, artist: &str, seconds: u64) -> Track {
        Track {
            id: id.to_owned(),
            title: title.to_owned(),
            artist: artist.to_owned(),
            duration_ms: seconds * 1_000,
            ..Track::default()
        }
    }

    /// A playlist that holds "Banana" twice, at source indexes 2 and 4.
    fn playlist() -> Vec<Track> {
        vec![
            track("c", "Cherry", "ｱﾝ", 200),
            track("a", "apple", "Zed", 100),
            track("dup", "Banana", "yuki", 300),
            track("i", "アイ", "Bob", 50),
            track("dup", "Banana", "yuki", 300),
        ]
    }

    /// Whole-list scans and listing builds done so far.
    fn work(cache: &ListingCache) -> (u32, u32) {
        (cache.work.scans, cache.work.builds)
    }

    fn rows(tracks: &[Track], query: &str, order: Order) -> Vec<usize> {
        ListingCache::default()
            .sync(tracks, query, order)
            .rows
            .to_vec()
    }

    /// The source index and the title that each drawn row of `range` carries.
    fn drawn(listing: &Listing, tracks: &[Track], range: Range<usize>) -> Vec<(usize, String)> {
        listing
            .visible(tracks, range)
            .map(|(index, track)| (index, track.title.clone()))
            .collect()
    }

    #[test]
    fn source_order_lists_every_track_once() {
        let tracks = playlist();
        assert_eq!(rows(&tracks, "", Order::Source), [0, 1, 2, 3, 4]);
        assert_eq!(rows(&[], "", TITLE_UP), [] as [usize; 0]);
    }

    #[test]
    fn each_column_orders_both_ways_and_equal_tracks_keep_their_source_order() {
        let tracks = playlist();
        assert_eq!(rows(&tracks, "", TITLE_UP), [1, 2, 4, 0, 3]);
        assert_eq!(rows(&tracks, "", TITLE_DOWN), [3, 0, 2, 4, 1]);
        assert_eq!(rows(&tracks, "", ARTIST_UP), [3, 2, 4, 1, 0]);
        assert_eq!(rows(&tracks, "", ARTIST_DOWN), [0, 1, 2, 4, 3]);
        assert_eq!(rows(&tracks, "", DURATION_UP), [3, 1, 0, 2, 4]);
        assert_eq!(rows(&tracks, "", DURATION_DOWN), [2, 4, 0, 1, 3]);
    }

    #[test]
    fn a_pressed_row_plays_on_in_the_order_on_screen() {
        let tracks = playlist();
        let listing = ListingCache::default().sync(&tracks, "", TITLE_UP);
        let (queue, start) = listing.play_order(&tracks, 4);
        let titles: Vec<&str> = queue.iter().map(|track| track.title.as_str()).collect();
        assert_eq!(titles, ["apple", "Banana", "Banana", "Cherry", "アイ"]);
        assert_eq!(start, 2, "the second copy, not the first one");

        let filtered = ListingCache::default().sync(&tracks, "banana", Order::Source);
        let (queue, start) = filtered.play_order(&tracks, 2);
        assert_eq!((queue.len(), start), (2, 0));
    }

    #[test]
    fn names_order_without_regard_to_case_width_kana_type_or_accents() {
        let tracks: Vec<Track> = ["ＡＢＣ", "abd", "ガラス", "からす", "ｶﾗｽ", "Émile", "eagle"]
            .into_iter()
            .map(|title| track(title, title, "", 1))
            .collect();
        assert_eq!(rows(&tracks, "", TITLE_UP), [0, 1, 6, 5, 3, 4, 2]);
    }

    #[test]
    fn tracks_without_a_name_or_a_length_go_last_in_both_directions() {
        let tracks = vec![
            track("blank", "", "x", 0),
            track("b", "B", "x", 30),
            track("spaces", "   ", "x", 10),
            track("a", "A", "x", 0),
        ];
        assert_eq!(rows(&tracks, "", TITLE_UP), [3, 1, 0, 2]);
        assert_eq!(rows(&tracks, "", TITLE_DOWN), [1, 3, 0, 2]);
        assert_eq!(rows(&tracks, "", DURATION_UP), [2, 1, 0, 3]);
        assert_eq!(rows(&tracks, "", DURATION_DOWN), [1, 2, 0, 3]);
    }

    #[test]
    fn a_drawn_row_carries_the_track_stored_at_its_source_index() {
        let tracks = playlist();
        let mut cache = ListingCache::default();
        for order in [Order::Source, TITLE_UP, ARTIST_DOWN, DURATION_DOWN] {
            let listing = cache.sync(&tracks, "", order);
            let pairs: Vec<_> = listing.visible(&tracks, 0..listing.len()).collect();
            assert_eq!(pairs.len(), tracks.len());
            for (index, track) in pairs {
                assert!(std::ptr::eq(track, &tracks[index]), "{order:?} row {index}");
            }
        }

        let listing = cache.sync(&tracks, "", TITLE_DOWN);
        assert_eq!(
            drawn(&listing, &tracks, 1..4),
            [
                (0, "Cherry".to_owned()),
                (2, "Banana".to_owned()),
                (4, "Banana".to_owned()),
            ]
        );
        assert_eq!(drawn(&listing, &tracks, 4..99), [(1, "apple".to_owned())]);
        assert!(drawn(&listing, &tracks, 9..12).is_empty());
    }

    #[test]
    fn removing_a_copy_of_a_duplicate_drops_one_row_and_keeps_the_rest_on_their_tracks() {
        let mut tracks = playlist();
        let mut cache = ListingCache::default();
        let listing = cache.sync(&tracks, "", TITLE_DOWN);
        let (index, pressed) = listing
            .visible(&tracks, 3..4)
            .next()
            .expect("the second copy is the fourth row");
        assert_eq!((index, pressed.id.as_str()), (4, "dup"));

        // The library database removes the first track of the playlist that has the id.
        let id = pressed.id.clone();
        let first = tracks
            .iter()
            .position(|track| track.id == id)
            .expect("the playlist holds the track");
        tracks.remove(first);

        let listing = cache.sync(&tracks, "", TITLE_DOWN);
        assert_eq!(
            drawn(&listing, &tracks, 0..listing.len()),
            [
                (2, "アイ".to_owned()),
                (0, "Cherry".to_owned()),
                (3, "Banana".to_owned()),
                (1, "apple".to_owned()),
            ]
        );
    }

    #[test]
    fn the_filter_chooses_the_rows_and_the_order_arranges_them() {
        let mut tracks = playlist();
        tracks[1].album = Some("Fruit Basket".to_owned());
        assert_eq!(rows(&tracks, "yuki ban", Order::Source), [2, 4]);
        assert_eq!(rows(&tracks, "  BASKET ", TITLE_UP), [1]);
        assert_eq!(rows(&tracks, "an", DURATION_UP), [2, 4]);
        assert_eq!(rows(&tracks, "e", TITLE_DOWN), [0, 1]);
        assert_eq!(rows(&tracks, "no such track", TITLE_UP), [] as [usize; 0]);

        let listing = ListingCache::default().sync(&tracks, "yuki", DURATION_DOWN);
        assert_eq!((listing.len(), listing.total()), (2, 5));
        assert_eq!(listing.summary(Locale::En), "2 of 5 · 10 min");
        assert_eq!(listing.summary(Locale::Ja), "5 曲中 2 件 · 10 分");
    }

    #[test]
    fn a_steady_frame_does_no_work_and_an_unchanged_refresh_keeps_the_listing() {
        let tracks = playlist();
        let mut cache = ListingCache::default();
        let first = cache.sync(&tracks, "", TITLE_UP);
        assert_eq!(work(&cache), (1, 1));
        for _ in 0..3 {
            let again = cache.sync(&tracks, "", TITLE_UP);
            assert!(Rc::ptr_eq(&first.rows, &again.rows));
        }
        assert_eq!(work(&cache), (1, 1));

        let refreshed = tracks.clone();
        let after = cache.sync(&refreshed, "", TITLE_UP);
        assert!(Rc::ptr_eq(&first.rows, &after.rows));
        assert_eq!(work(&cache), (2, 1));

        cache.sync(&refreshed, "", TITLE_DOWN);
        assert_eq!(work(&cache), (2, 2));
    }

    #[test]
    fn retyping_the_same_filter_words_does_not_rebuild() {
        let tracks = playlist();
        let mut cache = ListingCache::default();
        cache.sync(&tracks, "Yuki", Order::Source);
        cache.sync(&tracks, " yuki  ", Order::Source);
        assert_eq!(cache.work.builds, 1);
        assert_eq!(cache.sync(&tracks, "yuki b", Order::Source).len(), 2);
        assert_eq!(cache.work.builds, 2);
    }

    #[test]
    fn a_like_moved_to_the_front_in_place_is_noticed() {
        let mut liked = Vec::with_capacity(16);
        liked.extend(playlist());
        let mut cache = ListingCache::default();
        assert_eq!(
            cache.sync(&liked, "", TITLE_UP).rows.to_vec(),
            [1, 2, 4, 0, 3]
        );

        let address = liked.as_ptr();
        let moved = liked.remove(3);
        liked.insert(0, moved);
        assert_eq!(liked.as_ptr(), address);
        assert_eq!(
            cache.sync(&liked, "", TITLE_UP).rows.to_vec(),
            [2, 3, 4, 1, 0]
        );

        liked.remove(0);
        assert_eq!(cache.sync(&liked, "", TITLE_UP).rows.to_vec(), [1, 2, 3, 0]);
    }

    #[test]
    fn the_summary_counts_tracks_and_adds_up_their_length_in_both_languages() {
        let summary = |tracks: &[Track], locale| {
            ListingCache::default()
                .sync(tracks, "", Order::Source)
                .summary(locale)
        };
        let tracks = playlist();
        assert_eq!(summary(&tracks, Locale::En), "5 tracks · 15 min 50 sec");
        assert_eq!(summary(&tracks, Locale::Ja), "全 5 曲 · 15 分 50 秒");

        let one = [track("a", "A", "x", 185)];
        assert_eq!(summary(&one, Locale::En), "1 track · 3 min 5 sec");
        assert_eq!(summary(&one, Locale::Ja), "全 1 曲 · 3 分 5 秒");

        let long = [track("a", "A", "x", 3_600), track("b", "B", "x", 1_859)];
        assert_eq!(summary(&long, Locale::En), "2 tracks · 1 hr 30 min");
        assert_eq!(summary(&long, Locale::Ja), "全 2 曲 · 1 時間 30 分");

        let whole_hours = [track("a", "A", "x", 7_200)];
        assert_eq!(summary(&whole_hours, Locale::En), "1 track · 2 hr");
        assert_eq!(summary(&whole_hours, Locale::Ja), "全 1 曲 · 2 時間");

        let short = [track("a", "A", "x", 45)];
        assert_eq!(summary(&short, Locale::En), "1 track · 45 sec");
        assert_eq!(summary(&short, Locale::Ja), "全 1 曲 · 45 秒");
    }

    #[test]
    fn the_summary_says_when_the_total_length_is_a_lower_bound_or_unknown() {
        let summary = |tracks: &[Track], locale| {
            ListingCache::default()
                .sync(tracks, "", Order::Source)
                .summary(locale)
        };
        let partly = [track("a", "A", "x", 40), track("b", "B", "x", 0)];
        assert_eq!(summary(&partly, Locale::En), "2 tracks · 40 sec+");
        assert_eq!(summary(&partly, Locale::Ja), "全 2 曲 · 40 秒以上");

        let unknown = [track("a", "A", "x", 0), track("b", "B", "x", 0)];
        assert_eq!(summary(&unknown, Locale::En), "2 tracks");
        assert_eq!(summary(&unknown, Locale::Ja), "全 2 曲");

        let absurd = [
            Track {
                duration_ms: u64::MAX,
                ..track("a", "A", "x", 0)
            },
            track("b", "B", "x", 60),
        ];
        assert!(summary(&absurd, Locale::En).starts_with("2 tracks · "));
    }

    #[test]
    fn pressing_a_column_orders_ascending_then_descending() {
        let pressed = Order::Source.pressed(Column::Title);
        assert_eq!(pressed, TITLE_UP);
        assert_eq!(pressed.pressed(Column::Title), TITLE_DOWN);
        assert_eq!(TITLE_DOWN.pressed(Column::Title), TITLE_UP);
        assert_eq!(TITLE_DOWN.pressed(Column::Duration), DURATION_UP);

        assert_eq!(
            TITLE_UP.direction(Column::Title),
            Some(Direction::Ascending)
        );
        assert_eq!(TITLE_UP.direction(Column::Artist), None);
        assert_eq!(Order::Source.direction(Column::Title), None);
    }

    #[test]
    fn only_the_ordering_column_shows_an_arrow_and_every_button_explains_itself() {
        for locale in [Locale::En, Locale::Ja] {
            let name = Column::Title.name(locale);
            assert_eq!(Column::Title.label(None, locale), name);
            assert_eq!(
                Column::Title.label(Some(Direction::Ascending), locale),
                format!("{name} ↑")
            );
            assert_eq!(
                Column::Title.label(Some(Direction::Descending), locale),
                format!("{name} ↓")
            );
            for column in Column::ALL {
                let hints = [
                    column.hint(None, locale),
                    column.hint(Some(Direction::Ascending), locale),
                    column.hint(Some(Direction::Descending), locale),
                ];
                assert!(hints.iter().all(|hint| !hint.is_empty()));
                assert_ne!(hints[0], hints[1]);
                assert_ne!(hints[1], hints[2]);
            }
        }
    }

    #[test]
    fn a_large_list_is_ordered_once_and_then_only_read() {
        const COUNT: usize = 20_000;
        let tracks: Vec<Track> = (0..COUNT)
            .map(|n| {
                let shuffled = n * 7_919 % COUNT;
                track(
                    &format!("id-{n}"),
                    &format!("Song {shuffled:05}"),
                    "Artist",
                    1 + shuffled as u64,
                )
            })
            .collect();
        let mut cache = ListingCache::default();
        let listing = cache.sync(&tracks, "", TITLE_UP);
        assert_eq!(listing.len(), COUNT);
        let head: Vec<String> = drawn(&listing, &tracks, 0..3)
            .into_iter()
            .map(|(_, title)| title)
            .collect();
        assert_eq!(head, ["Song 00000", "Song 00001", "Song 00002"]);
        let ordered = listing
            .rows
            .windows(2)
            .all(|pair| tracks[pair[0]].title < tracks[pair[1]].title);
        assert!(ordered);

        for _ in 0..100 {
            cache.sync(&tracks, "", TITLE_UP);
        }
        assert_eq!(work(&cache), (1, 1));
    }
}
