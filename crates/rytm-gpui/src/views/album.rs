//! An album: its cover, who made it, and its songs in order.

use std::{
    hash::{BuildHasher as _, Hasher as _, RandomState},
    rc::Rc,
};

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, px, rgb};
use gpui_component::{Disableable as _, button::Button};
use rytm_core::{AlbumPage, Track};
use rytm_server::EnqueueRequest;

use super::{
    catalog::{self, Lead, Look, Shape, SongRow},
    facts::Songs,
};
use crate::{
    app::UltraFastApp,
    components::{
        names::{self, Credit},
        parts::SLIM_ROW,
    },
    i18n::Locale,
    icons::IconName,
    navigation::{self, AlbumVisit, Load, Saved},
};

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let Some(visit) = app.store.pages.album().cloned() else {
        return gpui::Empty.into_any_element();
    };
    let look = Look::new(app, window);
    let page = visit.page.ready();
    let name = page
        .map(|page| page.title.as_str())
        .filter(|title| !title.is_empty())
        .unwrap_or(&visit.known.title);
    let cover = page
        .map(|page| page.thumbnail_url.as_str())
        .filter(|url| !url.is_empty())
        .unwrap_or(&visit.known.thumbnail_url);
    let picture = catalog::picture(cover, &visit.known.id, look.picture(), Shape::Cover, &look);
    let actions = match &visit.page {
        Load::Loading => None,
        Load::Ready(page) => Some(actions(page, visit.saved, &look, app, cx)),
        Load::Failed(_) => Some(Vec::new()),
    };
    let hero = catalog::hero(picture, name, facts(&visit, &look, app, cx), actions, &look);
    let content = div().child(hero);
    let content = match &visit.page {
        Load::Loading => content.child(catalog::awaited_songs(app, &look, 8, SLIM_ROW)),
        Load::Failed(failure) => content.child(catalog::failed(
            *failure,
            app.store.t(
                "This album is not on YouTube Music",
                "YouTube Music に見つからないアルバムです",
            ),
            &look,
            app,
            cx,
        )),
        Load::Ready(page) => content.child(songs(page, &look, app, cx)),
    };
    catalog::page("album-page", name, &look, content, app, cx).into_any_element()
}

/// Who made it, then its year, kind, number of songs and length.
fn facts(
    visit: &AlbumVisit,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Vec<AnyElement> {
    let known = &visit.known;
    let page = visit.page.ready();
    let loading = matches!(visit.page, Load::Loading);
    let credit = page.map(|page| Credit::from(&**page)).unwrap_or_else(|| {
        Credit::named(
            known.artist.as_deref().unwrap_or_default(),
            known.artist_id.as_deref(),
        )
    });
    let mut facts = Vec::with_capacity(2);
    if !credit.is_empty() {
        facts.push(
            div()
                .flex()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(rgb(look.palette.foreground))
                .child(names::artist_names("album-artists", credit, cx))
                .into_any_element(),
        );
    } else if loading {
        facts.push(catalog::awaited_line(app, look, 120.0, 20.0));
    }
    let numbers = page.map_or_else(
        || {
            summary(
                known.year.as_deref(),
                known.release_kind.as_deref(),
                &[],
                app.store.locale,
            )
        },
        |page| {
            let lengths: Vec<_> = page
                .tracks
                .iter()
                .map(|row| row.track.duration_ms)
                .collect();
            summary(
                page.year.as_deref(),
                page.release_kind.as_deref(),
                &lengths,
                app.store.locale,
            )
        },
    );
    if !numbers.is_empty() {
        facts.push(catalog::fact(numbers, look));
    } else if loading {
        facts.push(catalog::awaited_line(app, look, 180.0, 18.0));
    }
    facts
}

/// "2020 · アルバム · 14曲 · 48分", without what is not known.
fn summary(year: Option<&str>, kind: Option<&str>, lengths: &[u64], locale: Locale) -> String {
    let songs = (!lengths.is_empty()).then(|| Songs::of(lengths.iter().copied()).facts(locale));
    [year.map(str::to_owned), kind.map(str::to_owned), songs]
        .into_iter()
        .flatten()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn actions(
    page: &Rc<AlbumPage>,
    saved: Saved,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Vec<Button> {
    let store = &app.store;
    if !page.tracks.iter().any(|row| row.playable) {
        return Vec::new();
    }
    let action = if look.has_room_for_labels() {
        catalog::action
    } else {
        catalog::icon_action
    };
    let (in_order, shuffled, queued) = (page.clone(), page.clone(), page.clone());
    let save = match saved {
        Saved::Yes => action(
            "album-save",
            IconName::Check,
            store.t("Saved", "保存しました"),
        )
        .disabled(true),
        saved => catalog::waiting(
            action(
                "album-save",
                IconName::BookmarkPlus,
                store.t("Save as playlist", "プレイリストに保存"),
            ),
            saved == Saved::Saving,
        )
        .on_click(cx.listener(|app, _, _, cx| navigation::save_album(app, cx))),
    };
    vec![
        catalog::main_action("album-play", IconName::Play, store.t("Play", "再生"))
            .on_click(cx.listener(move |app, _, _, cx| play(app, &in_order, 0, Some(false), cx))),
        action(
            "album-shuffle",
            IconName::Shuffle,
            store.t("Shuffle", "シャッフル"),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            let start = any_of(shuffled.tracks.len());
            play(app, &shuffled, start, Some(true), cx);
        })),
        action(
            "album-queue",
            IconName::ListPlus,
            store.t("Add to end of queue", "キューの末尾に追加"),
        )
        .on_click(cx.listener(move |app, _, _, cx| add_to_queue(app, &queued, cx))),
        save,
    ]
}

/// The songs that can be played, and the place of the pressed one among them. A pressed song
/// that cannot be played gives its place to the next one.
fn playable(page: &AlbumPage, pressed: usize) -> (Vec<Track>, usize) {
    let songs: Vec<_> = page.tracks.iter().filter(|row| row.playable).collect();
    let before = page
        .tracks
        .iter()
        .take(pressed)
        .filter(|row| row.playable)
        .count();
    let start = before.min(songs.len().saturating_sub(1));
    (
        songs.into_iter().map(|row| row.track.clone()).collect(),
        start,
    )
}

/// Plays the album from `start`. Shuffle stays as it is unless the listener chose an order.
fn play(
    app: &UltraFastApp,
    page: &AlbumPage,
    start: usize,
    shuffle: Option<bool>,
    cx: &mut Context<UltraFastApp>,
) {
    let (tracks, start) = playable(page, start);
    if tracks.is_empty() {
        return;
    }
    app.run_backend(
        move |backend| async move {
            backend
                .enqueue(EnqueueRequest {
                    tracks,
                    play_now: Some(true),
                    start_index: Some(start),
                    shuffle,
                    ..Default::default()
                })
                .await
        },
        |app, queue, _| app.store.playback.queue = queue,
        cx,
    );
}

fn any_of(count: usize) -> usize {
    let number = RandomState::new().build_hasher().finish();
    usize::try_from(number % count.max(1) as u64).unwrap_or(0)
}

fn add_to_queue(app: &UltraFastApp, page: &AlbumPage, cx: &mut Context<UltraFastApp>) {
    let (tracks, _) = playable(page, 0);
    let message = match app.store.locale {
        Locale::En => format!("Added {} songs to the end of the queue", tracks.len()),
        Locale::Ja => format!("{}曲をキューの末尾に追加しました", tracks.len()),
    };
    app.run_backend(
        move |backend| async move {
            backend
                .enqueue(EnqueueRequest {
                    tracks,
                    play_now: Some(false),
                    ..Default::default()
                })
                .await
        },
        move |app, queue, _| {
            app.store.playback.queue = queue;
            app.store.toast("success", message);
        },
        cx,
    );
}

fn songs(
    page: &Rc<AlbumPage>,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> gpui::Div {
    let album = Credit::from(&**page).doors();
    let rows = page.tracks.iter().enumerate().map(|(index, row)| {
        let page = page.clone();
        // The album already names its artist. A guest is worth a line.
        let guests = Credit::from(&row.track).doors() != album;
        let line =
            guests.then(|| names::artist_names("song-artists", &row.track, cx).into_any_element());
        catalog::song(
            SongRow {
                index,
                track: &row.track,
                lead: Lead::Number(row.number),
                line,
                album: None,
                playable: row.playable,
            },
            look,
            app,
            cx,
            move |app, cx| play(app, &page, index, None, cx),
        )
    });
    catalog::songs(look, rows.collect())
}

#[cfg(test)]
mod tests {
    use rytm_core::AlbumTrack;

    use super::*;

    fn album(playable: &[bool]) -> AlbumPage {
        AlbumPage {
            tracks: playable
                .iter()
                .enumerate()
                .map(|(index, &playable)| AlbumTrack {
                    number: index as u32 + 1,
                    playable,
                    track: Track {
                        id: format!("t{}", index + 1),
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        }
    }

    fn first_song(page: &AlbumPage, pressed: usize) -> (String, usize) {
        let (songs, start) = playable(page, pressed);
        (songs[start].id.clone(), songs.len())
    }

    #[test]
    fn a_pressed_song_starts_and_the_album_goes_on_from_there() {
        let page = album(&[true, true, true]);
        assert_eq!(first_song(&page, 0), ("t1".into(), 3));
        assert_eq!(first_song(&page, 2), ("t3".into(), 3));
    }

    #[test]
    fn songs_that_cannot_be_played_stay_out_of_the_queue() {
        let page = album(&[false, true, false, true, false]);
        assert_eq!(first_song(&page, 0), ("t2".into(), 2));
        assert_eq!(first_song(&page, 3), ("t4".into(), 2));
        assert_eq!(first_song(&page, 4), ("t4".into(), 2));
        assert!(playable(&album(&[false, false]), 1).0.is_empty());
    }

    #[test]
    fn the_line_under_an_album_leaves_out_what_is_not_known() {
        let lengths = [214_000, 187_000];
        assert_eq!(
            summary(Some("2020"), Some("アルバム"), &lengths, Locale::Ja),
            "2020 · アルバム · 2曲 · 7分"
        );
        assert_eq!(
            summary(Some("2024"), None, &lengths[..1], Locale::En),
            "2024 · 1 song · 4 min"
        );
        assert_eq!(
            summary(None, Some("Single"), &[214_000, 0], Locale::En),
            "Single · 2 songs · 3 min+",
            "a song without a length makes the time a lower bound"
        );
        assert_eq!(summary(None, None, &[], Locale::Ja), "");
    }

    #[test]
    fn a_shuffled_album_can_start_anywhere_but_not_outside_it() {
        let starts: std::collections::HashSet<_> = (0..200).map(|_| any_of(4)).collect();
        assert_eq!(starts.len(), 4);
        assert!(starts.iter().all(|start| *start < 4));
        assert_eq!(any_of(0), 0);
    }
}
