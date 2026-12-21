//! Which shelves earn a place on Home.
//!
//! The feed repeats itself: the songs of Quick Picks come back in "mixed for you" shelves under
//! other titles. A shelf shows only what is new to the page. One that lost songs that way stays
//! only when enough are left to look like a shelf.

use std::collections::HashSet;

use rytm_core::{MusicHomeData, MusicHomeSection, Track};

use crate::{state::AppStore, views::stage::queue_filter::fold};

/// Songs a shelf shows at most.
pub(super) const SHELF_SONGS: usize = 12;
/// Quick Picks shown on the page, beside the hero and on their own shelf.
pub(super) const QUICK_PICKS: usize = 16;
/// What a shelf needs once its repeats are gone.
const NEW_SONGS_FOR_A_SHELF: usize = 5;

/// One recording under any of its uploads: the title without brackets, spaces and signs, and the
/// lead artist.
fn recording(track: &Track) -> (String, String) {
    let mut depth = 0_usize;
    let bare: String = track
        .title
        .chars()
        .filter(|c| match c {
            '(' | '（' | '[' | '［' | '【' => {
                depth += 1;
                false
            }
            ')' | '）' | ']' | '］' | '】' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect();
    let key =
        |text: &str| -> String { fold(text).chars().filter(|c| c.is_alphanumeric()).collect() };
    let title = Some(key(&bare))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| track.title.clone());
    (title, key(lead_artist(track)))
}

fn lead_artist(track: &Track) -> &str {
    if let Some(first) = track.artists.first() {
        return &first.name;
    }
    let credit = track.artist.as_str();
    let end = ["、", ",", "&", " feat", " ft", "×", " - Topic"]
        .into_iter()
        .filter_map(|mark| credit.find(mark))
        .min()
        .unwrap_or(credit.len());
    credit[..end].trim()
}

fn drop_repeats(home: &mut MusicHomeData, personal: &[MusicHomeSection]) {
    let mut shown: HashSet<_> = home
        .quick_picks
        .iter()
        .take(QUICK_PICKS)
        .chain(
            personal
                .iter()
                .flat_map(|shelf| shelf.items.iter().take(SHELF_SONGS)),
        )
        .map(recording)
        .collect();
    home.sections.retain_mut(|shelf| {
        let songs = shelf.items.len();
        shelf
            .items
            .retain(|track| !shown.contains(&recording(track)));
        let new = shelf.items.len();
        let brings_news = new >= NEW_SONGS_FOR_A_SHELF || (new > 0 && new == songs);
        if brings_news {
            shown.extend(shelf.items.iter().take(SHELF_SONGS).map(recording));
        }
        brings_news
    });
}

/// Puts a new feed on the page.
pub(super) fn take_feed(store: &mut AppStore, mut feed: MusicHomeData) {
    // The feed already leaves out the songs hidden so far. The personal shelves are older.
    let hidden = std::mem::take(&mut store.home_visibility);
    for shelf in &mut store.home_personal {
        shelf.items.retain(|track| hidden.visible(track));
    }
    drop_repeats(&mut feed, &store.home_personal);
    store.home = Some(feed);
}

/// Puts the shelves from this listener's own history on the page. They sit above the feed, so a
/// feed shelf that only repeats them goes.
pub(super) fn take_personal(store: &mut AppStore, shelves: Vec<MusicHomeSection>) {
    if let Some(home) = &mut store.home {
        drop_repeats(home, &shelves);
    }
    store.home_personal = shelves;
}

#[cfg(test)]
mod tests {
    use rytm_core::ArtistRef;

    use super::*;
    use crate::{state::tests::test_store, views::recommendations::hide_target};

    fn song(title: &str, artist: &str) -> Track {
        Track {
            id: format!("{title}/{artist}"),
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        }
    }

    fn shelf(title: &str, songs: &[&str]) -> MusicHomeSection {
        MusicHomeSection {
            title: title.into(),
            items: songs.iter().map(|title| song(title, "A")).collect(),
        }
    }

    fn titles(store: &AppStore) -> Vec<&str> {
        let home = store.home.as_ref().unwrap();
        home.sections
            .iter()
            .map(|shelf| shelf.title.as_str())
            .collect()
    }

    #[test]
    fn a_shelf_shows_only_new_songs_and_goes_when_too_few_are_left() {
        let (_runtime, mut store) = test_store();
        let feed = MusicHomeData {
            quick_picks: shelf("", &["a", "b", "c"]).items,
            sections: vec![
                shelf("mostly repeats", &["a", "b", "c", "x", "y"]),
                shelf("a row of new ones", &["a", "b", "c", "p", "q", "r", "s", "t"]),
                shelf("repeats the shelf above it", &["p", "q", "r", "s"]),
                shelf("short, all new", &["x", "y"]),
                shelf("empty", &[]),
            ],
            ..Default::default()
        };
        take_feed(&mut store, feed);
        assert_eq!(titles(&store), ["a row of new ones", "short, all new"]);
        let songs = &store.home.as_ref().unwrap().sections[0].items;
        assert!(
            songs
                .iter()
                .map(|song| &song.title)
                .eq(["p", "q", "r", "s", "t"])
        );
    }

    #[test]
    fn the_listeners_own_shelves_push_out_feed_shelves_that_repeat_them() {
        let (_runtime, mut store) = test_store();
        let feed = || MusicHomeData {
            sections: vec![shelf("mix", &["a", "b"]), shelf("new", &["x", "y"])],
            ..Default::default()
        };
        take_feed(&mut store, feed());
        assert_eq!(titles(&store), ["mix", "new"]);

        take_personal(&mut store, vec![shelf("again", &["a", "b", "c"])]);
        assert_eq!(titles(&store), ["new"]);
        take_feed(&mut store, feed());
        assert_eq!(titles(&store), ["new"]);
        assert_eq!(store.home_personal[0].items.len(), 3);
    }

    #[test]
    fn a_hidden_song_leaves_the_personal_shelves_and_a_new_feed_does_not_bring_it_back() {
        let (_runtime, mut store) = test_store();
        take_feed(&mut store, MusicHomeData::default());
        take_personal(&mut store, vec![shelf("again", &["a", "b"])]);
        let hide = |hidden| rytm_core::WsEvent::RecommendationChanged {
            track: hide_target(&Track {
                id: "a".into(),
                ..Default::default()
            })
            .unwrap(),
            hidden,
        };
        store.home_personal[0].items[0].id = "a".into();
        store.apply_ws_event(hide(true));
        let count = |store: &AppStore| store.home_visibility.count(&store.home_personal[0].items);
        assert_eq!(count(&store), 1);

        store.apply_ws_event(hide(false));
        assert_eq!(count(&store), 2);

        store.apply_ws_event(hide(true));
        take_feed(&mut store, MusicHomeData::default());
        assert_eq!(count(&store), 1);
    }

    #[test]
    fn uploads_of_one_recording_count_as_the_same_song() {
        let same = |a: &Track, b: &Track| recording(a) == recording(b);
        let original = song("踊り子", "Vaundy");
        assert!(same(
            &original,
            &song("踊り子 (Official Video)", "Vaundy - Topic")
        ));
        assert!(same(&original, &song("踊り子【MV】", "ＶＡＵＮＤＹ")));
        assert!(same(
            &song("Bling-Bang-Bang-Born", "Creepy Nuts"),
            &song("Bling Bang Bang Born", "Creepy Nuts feat. X")
        ));
        assert!(!same(&original, &song("踊り子", "Aimer")));
        assert!(!same(&song("(1)", "A"), &song("(2)", "A")));

        let credited = Track {
            artists: vec![ArtistRef {
                name: "Tyler, The Creator".into(),
                id: None,
            }],
            ..song("EARFQUAKE", "Tyler, The Creator")
        };
        assert!(!same(&credited, &song("EARFQUAKE", "Tyler")));
    }
}
