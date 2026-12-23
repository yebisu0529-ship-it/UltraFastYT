//! An artist: who they are, their popular songs, and what they released.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
};
use rytm_core::{ArtistPage, Track};
use rytm_server::{BackendError, BackendResult, EnqueueRequest, RytmBackend};

use super::{
    catalog::{self, Lead, Look, Shape, SongRow},
    palette::{ResultFilter, play_track},
};
use crate::{
    app::UltraFastApp,
    components::{
        names::{self, Credit},
        page::space,
        parts::ROW,
    },
    icons::IconName,
    navigation::{self, ArtistVisit, Load},
};

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let Some(visit) = app.store.pages.artist().cloned() else {
        return gpui::Empty.into_any_element();
    };
    let radio = window.use_keyed_state("artist-radio-awaited", cx, |_, _| false);
    let look = Look::new(app, window);
    let picture = catalog::picture(
        visit.picture(),
        &visit.known.id,
        look.picture(),
        Shape::Portrait,
        &look,
    );
    let audience = visit
        .page
        .ready()
        .and_then(|page| page.audience.as_deref())
        .or(visit.known.subtitle.as_deref())
        .map(catalog::subtitle)
        .filter(|audience| !audience.is_empty());
    let (audience, actions) = match &visit.page {
        Load::Loading if audience.is_none() => {
            (Some(catalog::awaited_line(app, &look, 160.0, 18.0)), None)
        }
        page => (
            audience.map(|audience| catalog::fact(audience, &look)),
            match page {
                Load::Loading => None,
                Load::Ready(page) => Some(actions(page, &visit, &radio, app, cx)),
                Load::Failed(_) => Some(Vec::new()),
            },
        ),
    };
    let hero = catalog::hero(picture, visit.name(), audience, actions, &look);
    let content = div().child(hero);
    let content = match &visit.page {
        Load::Loading => content
            .child(section(
                catalog::heading(popular(app), None, &look),
                catalog::awaited_songs(app, &look, 5, ROW),
            ))
            .child(catalog::awaited_cards(app, &look)),
        Load::Failed(failure) => content.child(catalog::failed(
            *failure,
            app.store.t(
                "This artist is not on YouTube Music",
                "YouTube Music に見つからないアーティストです",
            ),
            &look,
            app,
            cx,
        )),
        Load::Ready(page) if page.top_tracks.is_empty() && page.shelves.is_empty() => {
            content.child(no_music(visit.name(), &look, app, cx))
        }
        Load::Ready(page) => content
            .when(!page.top_tracks.is_empty(), |content| {
                content.child(songs(&visit, &look, app, cx))
            })
            .children(shelves(page, &visit, &look, app, cx)),
    };
    catalog::page("artist-page", visit.name(), &look, content, app, cx).into_any_element()
}

fn popular(app: &UltraFastApp) -> &'static str {
    app.store.t("Popular songs", "人気の曲")
}

fn section(heading: impl IntoElement, body: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(gpui::px(space::M))
        .child(heading)
        .child(body)
}

fn actions(
    page: &Rc<ArtistPage>,
    visit: &ArtistVisit,
    radio: &Entity<bool>,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Vec<Button> {
    let mut actions = Vec::with_capacity(2);
    if !page.top_tracks.is_empty() {
        let (songs, rest) = (
            visit.songs().to_vec(),
            visit.unread_songs().map(str::to_owned),
        );
        actions.push(
            catalog::main_action("artist-play", IconName::Play, app.store.t("Play", "再生"))
                .on_click(cx.listener(move |app, _, _, cx| {
                    play_popular(app, songs.clone(), rest.clone(), cx);
                })),
        );
    }
    if let Some(id) = page.radio_id.clone() {
        let waiting = radio.clone();
        let button = catalog::action(
            "artist-radio",
            IconName::Radio,
            app.store.t("Radio", "ラジオ"),
        );
        actions.push(
            catalog::waiting(button, *radio.read(cx)).on_click(
                cx.listener(move |app, _, _, cx| play_radio(app, id.clone(), &waiting, cx)),
            ),
        );
    }
    actions
}

fn play_popular(
    app: &UltraFastApp,
    songs: Vec<Track>,
    rest: Option<String>,
    cx: &mut Context<UltraFastApp>,
) {
    let pick = app.store.server_state.backend.begin_pick();
    app.run_backend(
        move |backend| async move { start_popular(&*backend, pick, songs, rest).await },
        |_, _, _| {},
        cx,
    );
}

/// Starts with the songs on screen, so there is no wait, and adds the rest of the list behind
/// them. If the listener has picked something else or changed the queue meanwhile, the rest
/// stays out of it.
async fn start_popular(
    backend: &dyn RytmBackend,
    pick: u64,
    songs: Vec<Track>,
    rest: Option<String>,
) -> BackendResult<()> {
    let ids: Vec<_> = songs.iter().map(|track| track.id.clone()).collect();
    let started = backend
        .enqueue(EnqueueRequest {
            tracks: songs,
            play_now: Some(true),
            pick: Some(pick),
            ..Default::default()
        })
        .await?;
    // After a later pick, the answer is the queue of that pick.
    let ours = started.items.iter().map(|track| &track.id).eq(&ids);
    let Some(list) = rest.filter(|_| ours) else {
        return Ok(());
    };
    let Ok(all) = backend.music_playlist(list).await else {
        return Ok(());
    };
    let tracks = songs_behind(&started.items, all.tracks);
    let queue = backend.get_queue().await?;
    if queue.revision == started.revision && !tracks.is_empty() {
        backend
            .enqueue(EnqueueRequest {
                tracks,
                play_now: Some(false),
                ..Default::default()
            })
            .await?;
    }
    Ok(())
}

fn songs_behind(started: &[Track], all: Vec<Track>) -> Vec<Track> {
    all.into_iter()
        .filter(|track| !started.iter().any(|first| first.id == track.id))
        .collect()
}

fn play_radio(
    app: &UltraFastApp,
    id: String,
    waiting: &Entity<bool>,
    cx: &mut Context<UltraFastApp>,
) {
    waiting.update(cx, |waiting, _| *waiting = true);
    let (done, failed) = (waiting.downgrade(), waiting.downgrade());
    let pick = app.store.server_state.backend.begin_pick();
    app.run_backend_with_err(
        move |backend| async move { start_radio(&*backend, pick, id).await },
        move |_, (), cx| {
            let _ = done.update(cx, |waiting, _| *waiting = false);
        },
        move |_, cx| {
            let _ = failed.update(cx, |waiting, _| *waiting = false);
        },
        cx,
    );
    cx.notify();
}

async fn start_radio(backend: &dyn RytmBackend, pick: u64, id: String) -> BackendResult<()> {
    let tracks = backend.music_radio(id).await?;
    if tracks.is_empty() {
        return Err(BackendError::not_found("no songs in this radio"));
    }
    backend
        .enqueue(EnqueueRequest {
            tracks,
            play_now: Some(true),
            pick: Some(pick),
            ..Default::default()
        })
        .await?;
    Ok(())
}

fn songs(
    visit: &ArtistVisit,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> gpui::Div {
    let shown = visit.shown_songs();
    let columns = look.popular_columns(shown.len());
    let per_column = shown.len().div_ceil(columns);
    let rows =
        div()
            .flex()
            .items_start()
            .gap(gpui::px(look.frame.section))
            .children(
                shown
                    .chunks(per_column)
                    .enumerate()
                    .map(|(column, tracks)| {
                        div().flex_1().min_w_0().child(catalog::songs(
                            tracks.iter().enumerate().map(|(line, track)| {
                                let index = column * per_column + line;
                                let song = track.clone();
                                let (line, album) = song_lines(track, look.album_column(), cx);
                                catalog::song(
                                    SongRow {
                                        index,
                                        track,
                                        lead: Lead::Cover,
                                        line,
                                        album,
                                        playable: true,
                                    },
                                    look,
                                    app,
                                    cx,
                                    move |app, cx| play_track(app, song.clone(), cx),
                                )
                            }),
                        ))
                    }),
            );
    let reading = matches!(visit.all_songs(), Some(Load::Loading));
    let store = &app.store;
    let more = (visit.has_more_songs() || reading).then(|| {
        catalog::waiting(
            Button::new("artist-more-songs")
                .ghost()
                .small()
                .label(store.t("Show more", "もっと見る")),
            reading,
        )
        .on_click(cx.listener(|app, _, _, cx| navigation::show_more_songs(app, cx)))
    });
    let fewer = visit.shows_extra_songs().then(|| {
        Button::new("artist-fewer-songs")
            .ghost()
            .small()
            .label(store.t("Show less", "表示を減らす"))
            .on_click(cx.listener(|app, _, _, cx| navigation::show_few_songs(app, cx)))
    });
    section(
        catalog::heading(popular(app), None, look),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(rows)
            .child(div().flex().gap_2().children(more).children(fewer)),
    )
}

/// The page already says whose song it is. A wide page gives the album its own column; a narrow
/// one keeps it under the title, with the artists only when there are several.
fn song_lines(
    track: &Track,
    album_column: bool,
    cx: &Context<UltraFastApp>,
) -> (Option<AnyElement>, Option<AnyElement>) {
    let several = Credit::from(track).doors().len() > 1;
    let album = names::album_name("song-album", track, cx);
    if album_column {
        let line = (several || album.is_none())
            .then(|| names::artist_names("song-artists", track, cx).into_any_element());
        return (line, album.map(IntoElement::into_any_element));
    }
    let line = div().flex().min_w_0();
    let line = match album {
        Some(album) if several => line
            .child(names::artist_names("song-artists", track, cx))
            .child(div().flex_none().child(" · "))
            .child(album),
        Some(album) => line.child(album),
        None => line.child(names::artist_names("song-artists", track, cx)),
    };
    (Some(line.into_any_element()), None)
}

fn shelves(
    page: &ArtistPage,
    visit: &ArtistVisit,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Vec<gpui::Div> {
    page.shelves
        .iter()
        .enumerate()
        .filter(|(_, shelf)| !shelf.items.is_empty())
        .map(|(index, shelf)| {
            let reading = visit.reads_shelf(index);
            let more = (reading || visit.unread_shelf(index).is_some()).then(|| {
                catalog::waiting(
                    Button::new(("artist-shelf-more", index))
                        .ghost()
                        .small()
                        .label(app.store.t("Show all", "すべて見る")),
                    reading,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    navigation::show_whole_shelf(app, index, cx);
                }))
            });
            section(
                catalog::heading(shelf.title.clone(), more, look),
                catalog::cards(index, visit.shelf(index), look, app, cx),
            )
        })
        .collect()
}

/// A channel that makes no music can still be the name on a song.
fn no_music(name: &str, look: &Look, app: &UltraFastApp, cx: &Context<UltraFastApp>) -> gpui::Div {
    let store = &app.store;
    let name = name.to_owned();
    catalog::notice(
        IconName::Music,
        store.t(
            "This channel has no music of its own",
            "このチャンネルには曲がありません",
        ),
        store.t(
            "Songs by others may carry the name.",
            "この名前がつく曲は、検索で見つかることがあります。",
        ),
        look,
    )
    .child(
        catalog::main_action(
            "artist-search",
            IconName::Search,
            store.t("Search for this name", "この名前で検索"),
        )
        .on_click(cx.listener(move |app, _, window, cx| {
            navigation::search_for(app, &name, ResultFilter::All, window, cx);
        })),
    )
}

#[cfg(test)]
mod tests {
    use rytm_server::PlayRequest;

    use super::*;
    use crate::state::tests::test_store;

    fn song(id: &str) -> Track {
        Track {
            id: id.into(),
            ..Default::default()
        }
    }

    async fn queued(backend: &dyn RytmBackend) -> Vec<String> {
        let queue = backend.get_queue().await.unwrap();
        queue.items.into_iter().map(|track| track.id).collect()
    }

    /// The listener plays one song right after the click that is still being answered.
    async fn pick_another(backend: &dyn RytmBackend) {
        let request = PlayRequest {
            track: Some(song("mine")),
            ..Default::default()
        };
        backend.play(request).await.unwrap();
    }

    #[test]
    fn a_slow_radio_never_replaces_what_was_picked_since() {
        let (runtime, store) = test_store();
        let backend = &*store.server_state.backend;
        runtime.block_on(async {
            let click = backend.begin_pick();
            pick_another(backend).await;
            start_radio(backend, click, "artist".into()).await.unwrap();
            assert_eq!(queued(backend).await, ["mine"]);

            let click = backend.begin_pick();
            start_radio(backend, click, "artist".into()).await.unwrap();
            assert_eq!(queued(backend).await[0], "radio-artist-0");
        });
    }

    #[test]
    fn popular_songs_neither_replace_nor_join_what_was_picked_since() {
        let (runtime, store) = test_store();
        let backend = &*store.server_state.backend;
        runtime.block_on(async {
            let popular = || vec![song("a"), song("b")];
            let rest = || Some("popular".to_owned());
            let click = backend.begin_pick();
            pick_another(backend).await;
            let answer = start_popular(backend, click, popular(), rest());
            answer.await.unwrap();
            assert_eq!(queued(backend).await, ["mine"]);

            let click = backend.begin_pick();
            let answer = start_popular(backend, click, popular(), rest());
            answer.await.unwrap();
            let queue = queued(backend).await;
            assert_eq!(queue[..2], ["a", "b"]);
            assert!(queue.len() > 2, "the rest of the list follows");
        });
    }

    #[test]
    fn the_rest_of_the_list_follows_without_repeating_what_already_plays() {
        let behind = songs_behind(
            &[song("a"), song("b")],
            vec![song("b"), song("c"), song("a"), song("d")],
        );
        let ids: Vec<_> = behind.iter().map(|track| track.id.as_str()).collect();
        assert_eq!(ids, ["c", "d"]);
    }
}
