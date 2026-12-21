//! Opens artist and album pages, and walks back through the pages a listener visited.

mod history;
mod pages;

use std::rc::Rc;

use gpui::{AppContext as _, Context, Entity, ScrollHandle, Window};
use rytm_core::{AlbumCard, ArtistCard, ArtistPage, Playlist, Track};
use rytm_server::{BackendError, BackendResult};

use crate::{
    app::UltraFastApp,
    state::{AppStore, LibraryTab, MusicView, YtView},
    views::palette::{ResultFilter, ShownSearch},
};

use history::{CloudPlaylistVisit, Place, Screen, Visit};
pub(crate) use history::{History, Step, follow};
pub(crate) use pages::{AlbumVisit, ArtistVisit, Failure, Load, Saved, card_id};

/// Opens an artist. A track often knows only the name; the page then opens on the artist of
/// exactly that name, or on the search results for it.
pub fn open_artist(
    app: &mut UltraFastApp,
    id: Option<String>,
    name: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    open_artist_card(
        app,
        ArtistCard {
            id: id.unwrap_or_default(),
            name,
            ..Default::default()
        },
        window,
        cx,
    );
}

/// Opens an artist whose picture is already known.
pub(crate) fn open_artist_card(
    app: &mut UltraFastApp,
    mut card: ArtistCard,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    card.name = card.name.trim().trim_end_matches(" - Topic").to_owned();
    if card.id.is_empty() && card.name.is_empty() {
        return;
    }
    let id = (!card.id.is_empty()).then_some(card.id.as_str());
    let open = app
        .store
        .pages
        .artist()
        .is_some_and(|visit| visit.is(id, &card.name));
    if open {
        app.uncover_page(window, cx);
        return;
    }
    let request = app.store.pages.next_request();
    let visit = ArtistVisit::new(request, card);
    open_page(app, Place::Artist(visit), window, cx);
    refresh_remote_page(app, cx);
}

/// Opens an album by its browse ID. The title shows while the page loads.
pub fn open_album(
    app: &mut UltraFastApp,
    id: String,
    title: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    open_album_card(
        app,
        AlbumCard {
            id,
            title,
            ..Default::default()
        },
        window,
        cx,
    );
}

/// Opens an album whose cover is already known.
pub(crate) fn open_album_card(
    app: &mut UltraFastApp,
    card: AlbumCard,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if card.id.is_empty() {
        return;
    }
    let open = app.store.pages.album().is_some_and(|visit| {
        visit.known.id == card.id || visit.page.ready().is_some_and(|page| page.id == card.id)
    });
    if open {
        app.uncover_page(window, cx);
        return;
    }
    let request = app.store.pages.next_request();
    let visit = AlbumVisit::new(request, card);
    open_page(app, Place::Album(visit), window, cx);
    refresh_remote_page(app, cx);
}

/// Opens the search page for a name nothing else is known about.
pub(crate) fn search_for(
    app: &mut UltraFastApp,
    query: &str,
    filter: ResultFilter,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.uncover_page(window, cx);
    history::open(
        &mut app.store,
        Visit::new(Place::Search(Some(Box::new(ShownSearch::for_name(
            query, filter,
        ))))),
    );
    history::show_current(&mut app.store);
    app.dispatch(Screen::Music(MusicView::Search).action(), window, cx);
}

/// Returns to the previous page. `false` when there is none.
pub fn go_back(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    walk(app, Step::Back, window, cx)
}

pub fn go_forward(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    walk(app, Step::Forward, window, cx)
}

fn walk(
    app: &mut UltraFastApp,
    step: Step,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let cinema = Screen::Video(YtView::Cinema);
    let from = Screen::of(&app.store);
    let Some(screen) = history::step(&mut app.store, step) else {
        return false;
    };
    app.dispatch(screen.action(), window, cx);
    if from == cinema && screen != cinema && window.is_fullscreen() {
        window.toggle_fullscreen();
    }
    if screen == Screen::Music(MusicView::Search)
        && let Some(input) = app.store.palette_input.clone()
    {
        input.update(cx, |input, cx| input.focus(window, cx));
    } else {
        app.window_focus.focus(window, cx);
    }
    true
}

/// The scroll position of the page on screen. A page that attaches it is found again where the
/// listener left it.
pub(crate) fn page_scroll(app: &UltraFastApp) -> ScrollHandle {
    app.store.pages.scroll()
}

/// State a page keeps for itself. Unlike `use_keyed_state` it survives a look at another page:
/// going back finds it as it was. Opening the page anew starts over.
pub(crate) fn page_state<T: 'static>(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    init: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) -> Entity<T> {
    let kept = app.store.pages.current().state.clone();
    if let Some(state) = kept.and_then(|state| state.downcast::<T>().ok()) {
        return state;
    }
    let state = cx.new(|cx| init(window, cx));
    cx.observe(&state, |_, _, cx| cx.notify()).detach();
    app.store.pages.current_mut().state = Some(state.clone().into_any());
    state
}

fn open_page(
    app: &mut UltraFastApp,
    place: Place,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let screen = place.screen();
    keep_search(&mut app.store);
    app.uncover_page(window, cx);
    history::open(&mut app.store, Visit::new(place));
    history::show_current(&mut app.store);
    app.dispatch(screen.action(), window, cx);
    app.window_focus.focus(window, cx);
}

pub(crate) fn open_local_playlist(
    app: &mut UltraFastApp,
    id: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if app.store.playlists.iter().any(|playlist| playlist.id == id) {
        open_page(
            app,
            Place::Library {
                tab: LibraryTab::Playlists,
                playlist: Some(id),
                cloud: None,
            },
            window,
            cx,
        );
    }
}

/// A page opened from the search window leaves the search window behind. Its results stay one
/// step back, as the search page.
pub(crate) fn keep_search(store: &mut AppStore) {
    if !store.palette_open || store.palette_query.trim().is_empty() {
        return;
    }
    if store.pages.current().place.screen() != Screen::Music(MusicView::Search) {
        history::open(store, Visit::new(Place::Search(None)));
    }
    store.pages.current_mut().scroll = store.palette_search.overlay_scroll();
}

fn artists(store: &mut AppStore, request: u64) -> impl Iterator<Item = &mut ArtistVisit> {
    let remote = store.remote_context();
    store
        .pages
        .visits_mut()
        .filter(move |visit| visit.remote.is_none_or(|loaded| loaded == remote))
        .filter_map(move |visit| match &mut visit.place {
            Place::Artist(artist) if artist.request == request => Some(artist),
            _ => None,
        })
}

fn albums(store: &mut AppStore, request: u64) -> impl Iterator<Item = &mut AlbumVisit> {
    let remote = store.remote_context();
    store
        .pages
        .visits_mut()
        .filter(move |visit| visit.remote.is_none_or(|loaded| loaded == remote))
        .filter_map(move |visit| match &mut visit.place {
            Place::Album(album) if album.request == request => Some(album),
            _ => None,
        })
}

fn prepare_remote_page(store: &mut AppStore) -> Option<(MusicView, u64)> {
    let context = store.remote_context();
    let current = store.pages.current();
    let Screen::Music(view @ (MusicView::Artist | MusicView::Album)) = current.place.screen()
    else {
        return None;
    };
    if current.remote == Some(context) {
        return None;
    }

    let request = store.pages.next_request();
    let current = store.pages.current_mut();
    current.remote = Some(context);
    match &mut current.place {
        Place::Artist(visit) => visit.reload(request),
        Place::Album(visit) => {
            visit.request = request;
            visit.page = Load::Loading;
        }
        _ => unreachable!(),
    }
    Some((view, request))
}

pub(crate) fn refresh_remote_page(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if Screen::of(&app.store) == Screen::Video(YtView::Search)
        && app.store.cinema_search_context != Some(app.store.remote_context())
    {
        load_video_search(app, app.store.cinema_search_query.clone(), cx);
    }
    match prepare_remote_page(&mut app.store) {
        Some((MusicView::Artist, request)) => load_artist(app, request, cx),
        Some((MusicView::Album, request)) => load_album(app, request, cx),
        _ => {}
    }
}

pub(crate) fn load_video_search(
    app: &mut UltraFastApp,
    query: String,
    cx: &mut Context<UltraFastApp>,
) {
    let generation = app.store.begin_video_search(&query);
    if query.is_empty() {
        return;
    }
    let hide = app.store.cinema_hide_shorts;
    app.run_backend(
        move |backend| async move { Ok(backend.youtube_search(query, hide).await) },
        move |app, result, _| match result {
            Ok(results) => {
                app.store.finish_video_search(generation, Some(results));
            }
            Err(error) if app.store.finish_video_search(generation, None) => {
                app.store.toast("error", error.to_string());
            }
            Err(_) => {}
        },
        cx,
    );
}

fn load_artist(app: &mut UltraFastApp, request: u64, cx: &mut Context<UltraFastApp>) {
    let Some(known) = artists(&mut app.store, request)
        .next()
        .map(|visit| visit.known.clone())
    else {
        return;
    };
    let id = (!known.id.is_empty()).then_some(known.id);
    app.run_backend(
        move |backend| async move { Ok(backend.music_artist(id, Some(known.name)).await) },
        move |app, result, _| finish_artist(&mut app.store, request, result),
        cx,
    );
}

fn finish_artist(store: &mut AppStore, request: u64, result: BackendResult<ArtistPage>) {
    // A name nobody is known by for certain is a search, not a guess.
    if matches!(result, Err(BackendError::NotFound(_))) {
        let name = artists(store, request)
            .next()
            .filter(|visit| visit.known.id.is_empty())
            .map(|visit| visit.known.name.clone());
        if let Some(name) = name {
            search_instead(store, request, &name);
            return;
        }
    }
    let page = Load::settle(result);
    for visit in artists(store, request) {
        visit.page = page.clone();
    }
}

fn search_instead(store: &mut AppStore, request: u64, name: &str) {
    let context = store.remote_context();
    for visit in store.pages.visits_mut() {
        if visit.remote.is_none_or(|loaded| loaded == context)
            && matches!(&visit.place, Place::Artist(artist) if artist.request == request)
        {
            let shown = ShownSearch::for_name(name, ResultFilter::All);
            visit.place = Place::Search(Some(Box::new(shown)));
        }
    }
    if Screen::of(store) == Screen::Music(MusicView::Artist)
        && store.pages.current().place.screen() == Screen::Music(MusicView::Search)
    {
        history::show_current(store);
        store.music_view = MusicView::Search;
    }
}

fn load_album(app: &mut UltraFastApp, request: u64, cx: &mut Context<UltraFastApp>) {
    let Some(id) = albums(&mut app.store, request)
        .next()
        .map(|visit| visit.known.id.clone())
    else {
        return;
    };
    app.run_backend(
        move |backend| async move { Ok(backend.music_album(id).await) },
        move |app, result, _| {
            let page = Load::settle(result);
            for visit in albums(&mut app.store, request) {
                visit.page = page.clone();
            }
        },
        cx,
    );
}

pub(crate) fn select_cloud_playlist(
    app: &mut UltraFastApp,
    id: String,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(request) = begin_cloud_playlist(&mut app.store, id.clone()) else {
        return;
    };
    app.run_backend(
        move |backend| async move { Ok(backend.music_playlist(id).await) },
        move |app, result, _| finish_cloud_playlist(&mut app.store, request, result),
        cx,
    );
    cx.notify();
}

fn begin_cloud_playlist(store: &mut AppStore, id: String) -> Option<u64> {
    let request = store.pages.next_request();
    let context = store.remote_context();
    let Place::Library {
        tab: LibraryTab::CloudPlaylists,
        cloud,
        ..
    } = &mut store.pages.current_mut().place
    else {
        return None;
    };
    *cloud = Some(Box::new(CloudPlaylistVisit {
        id,
        context,
        request,
        details: None,
    }));
    Some(request)
}

fn finish_cloud_playlist(store: &mut AppStore, request: u64, result: BackendResult<Playlist>) {
    let context = store.remote_context();
    let active = store
        .pages
        .cloud_selection()
        .is_some_and(|visit| visit.request == request);
    let Some(cloud) = store.pages.visits_mut().find_map(|visit| {
        let Place::Library { cloud, .. } = &mut visit.place else {
            return None;
        };
        cloud
            .as_ref()
            .is_some_and(|visit| visit.request == request && visit.context == context)
            .then_some(cloud)
    }) else {
        return;
    };
    match result {
        Ok(playlist) => {
            if let Some(selected) = cloud.as_mut() {
                selected.details = Some(playlist);
            }
        }
        Err(error) => {
            *cloud = None;
            if active {
                store.toast("error", error.to_string());
            }
        }
    }
}

pub(crate) fn refresh_cloud_playlist(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let remote = app.store.remote_context();
    if app.store.account.signed_in
        && let Some(selection) = app.store.pages.cloud_selection()
        && selection.context != remote
    {
        select_cloud_playlist(app, selection.id.clone(), cx);
    }
}

pub(crate) fn clear_cloud_playlist(store: &mut AppStore) {
    if let Place::Library { cloud, .. } = &mut store.pages.current_mut().place {
        *cloud = None;
    }
}

/// Asks again for the page on screen, after a failure.
pub(crate) fn retry_page(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let place = &app.store.pages.current().place;
    match place {
        Place::Artist(visit) => {
            let request = visit.request;
            for visit in artists(&mut app.store, request) {
                visit.page = Load::Loading;
            }
            load_artist(app, request, cx);
        }
        Place::Album(visit) => {
            let request = visit.request;
            for visit in albums(&mut app.store, request) {
                visit.page = Load::Loading;
            }
            load_album(app, request, cx);
        }
        _ => {}
    }
    cx.notify();
}

fn artist_on_screen(store: &mut AppStore) -> Option<&mut ArtistVisit> {
    match &mut store.pages.current_mut().place {
        Place::Artist(visit) => Some(visit),
        _ => None,
    }
}

/// Shows more of the popular songs, reading the whole list the first time.
pub(crate) fn show_more_songs(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let Some(visit) = artist_on_screen(&mut app.store) else {
        return;
    };
    visit.show_more_songs();
    let request = visit.request;
    if let Some(list) = visit.unread_songs().map(str::to_owned) {
        visit.all_songs = Some(Load::Loading);
        app.run_backend(
            move |backend| async move { Ok(backend.music_playlist(list).await) },
            move |app, result, _| {
                let result = result.map(|playlist| playlist.tracks);
                let all = Load::settle(result);
                for visit in artists(&mut app.store, request) {
                    visit.all_songs = Some(match &all {
                        Load::Ready(all) => {
                            Load::Ready(Rc::new(whole_list(visit.page.ready(), all)))
                        }
                        other => other.clone(),
                    });
                }
                if let Load::Failed(_) = all {
                    let message = app.store.t(
                        "Couldn't load more songs. Try again in a moment.",
                        "続きの曲を読み込めませんでした。少し待ってからもう一度お試しください。",
                    );
                    app.store.toast("error", message);
                }
            },
            cx,
        );
    }
    cx.notify();
}

/// The songs already on screen, then the rest of the list. Only the list knows how long a song is.
fn whole_list(page: Option<&Rc<ArtistPage>>, all: &[Track]) -> Vec<Track> {
    let mut songs = page.map_or_else(Vec::new, |page| page.top_tracks.clone());
    for track in all {
        match songs.iter_mut().find(|kept| kept.id == track.id) {
            Some(kept) if kept.duration_ms == 0 => kept.duration_ms = track.duration_ms,
            Some(_) => {}
            None => songs.push(track.clone()),
        }
    }
    songs
}

pub(crate) fn show_few_songs(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if let Some(visit) = artist_on_screen(&mut app.store) {
        visit.show_few_songs();
    }
    cx.notify();
}

/// Reads the rest of a shelf and shows it in place.
pub(crate) fn show_whole_shelf(
    app: &mut UltraFastApp,
    index: usize,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(visit) = artist_on_screen(&mut app.store) else {
        return;
    };
    let Some(more) = visit.unread_shelf(index).cloned() else {
        return;
    };
    visit.rest.insert(index, Load::Loading);
    let request = visit.request;
    app.run_backend(
        move |backend| async move { Ok(backend.music_artist_releases(more).await) },
        move |app, result, _| {
            let failed = result.is_err();
            for visit in artists(&mut app.store, request) {
                let rest = match &result {
                    Ok(all) => Ok(pages::whole_shelf(visit.shelf(index), all.clone())),
                    Err(error) => Err(BackendError::Upstream(error.to_string())),
                };
                visit.rest.insert(index, Load::settle(rest));
            }
            if failed {
                let message = app.store.t(
                    "Couldn't load the rest. Try again in a moment.",
                    "続きを読み込めませんでした。少し待ってからもう一度お試しください。",
                );
                app.store.toast("error", message);
            }
        },
        cx,
    );
    cx.notify();
}

/// Keeps the album on screen as a playlist on this device.
pub(crate) fn save_album(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let Place::Album(visit) = &mut app.store.pages.current_mut().place else {
        return;
    };
    let Some(page) = visit
        .page
        .ready()
        .cloned()
        .filter(|_| visit.saved == Saved::No)
    else {
        return;
    };
    visit.saved = Saved::Saving;
    let request = visit.request;
    let name = page.title.clone();
    let description = (!page.artist.is_empty()).then(|| page.artist.clone());
    let tracks: Vec<Track> = page.tracks.iter().map(|row| row.track.clone()).collect();
    let mark = move |app: &mut UltraFastApp, saved: Saved| {
        for visit in albums(&mut app.store, request) {
            visit.saved = saved;
        }
    };
    app.run_backend_with_err(
        move |backend| async move { backend.create_playlist(name, description, tracks).await },
        move |app, playlist, _| {
            mark(app, Saved::Yes);
            let message = match app.store.locale {
                crate::i18n::Locale::En => format!("Saved as a playlist: {}", playlist.name),
                crate::i18n::Locale::Ja => {
                    format!("プレイリストに保存しました: {}", playlist.name)
                }
            };
            app.store.toast("success", message);
            app.store.playlists.push(playlist);
        },
        move |app, _| mark(app, Saved::No),
        cx,
    );
    cx.notify();
}

#[cfg(test)]
mod tests {
    use rytm_core::AppAxis;

    use super::*;
    use crate::state::tests::test_store;

    fn open_test_artist(store: &mut AppStore, id: &str, name: &str) -> u64 {
        let request = store.pages.next_request();
        let card = ArtistCard {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        history::open(
            store,
            Visit::new(Place::Artist(ArtistVisit::new(request, card))),
        );
        store.music_view = MusicView::Artist;
        request
    }

    #[test]
    fn the_whole_list_keeps_the_songs_on_screen_first_and_tells_how_long_they_are() {
        let song = |id: &str, duration_ms| Track {
            id: id.into(),
            duration_ms,
            ..Default::default()
        };
        let page = Rc::new(ArtistPage {
            top_tracks: vec![song("b", 0), song("a", 0)],
            ..Default::default()
        });
        let list = [song("a", 1_000), song("b", 2_000), song("c", 3_000)];
        let shown = whole_list(Some(&page), &list);
        let shown: Vec<_> = shown
            .iter()
            .map(|song| (song.id.as_str(), song.duration_ms))
            .collect();
        assert_eq!(shown, [("b", 2_000), ("a", 1_000), ("c", 3_000)]);
    }

    #[test]
    fn an_answer_reaches_its_page_even_after_the_listener_moved_on() {
        let (_rt, mut store) = test_store();
        let first = open_test_artist(&mut store, "UCa", "A");
        open_test_artist(&mut store, "UCb", "B");
        let page = ArtistPage {
            id: "UCa".into(),
            name: "A, loaded".into(),
            ..Default::default()
        };
        finish_artist(&mut store, first, Ok(page));
        assert_eq!(store.pages.artist().unwrap().name(), "B");
        assert!(store.pages.page_loading());
        history::step(&mut store, Step::Back);
        assert_eq!(store.pages.artist().unwrap().name(), "A, loaded");
        assert!(!store.pages.page_loading());
    }

    #[test]
    fn a_name_that_belongs_to_nobody_for_certain_becomes_a_search() {
        let (_rt, mut store) = test_store();
        let request = open_test_artist(&mut store, "", "夜明けの楽団");
        finish_artist(
            &mut store,
            request,
            Err(BackendError::not_found("no exact match")),
        );
        assert_eq!(store.music_view, MusicView::Search);
        assert_eq!(store.palette_query, "夜明けの楽団");
        assert!(store.pages.artist().is_none());
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Home)),
            "the page that never was is not a stop on the way back"
        );
    }

    #[test]
    fn a_known_artist_that_fails_to_load_stays_on_its_page() {
        for (error, failure) in [
            (BackendError::not_found("artist UCa"), Failure::NotFound),
            (
                BackendError::Upstream("offline".into()),
                Failure::Unavailable,
            ),
        ] {
            let (_rt, mut store) = test_store();
            let request = open_test_artist(&mut store, "UCa", "A");
            finish_artist(&mut store, request, Err(error));
            assert_eq!(store.music_view, MusicView::Artist);
            let visit = store.pages.artist().unwrap();
            assert!(matches!(visit.page, Load::Failed(shown) if shown == failure));
        }
    }

    #[test]
    fn a_page_opened_from_the_search_window_leaves_its_results_one_step_back() {
        let (_rt, mut store) = test_store();
        assert_eq!(store.axis, AppAxis::Music);
        store.palette_open = true;
        store.palette_query = "ヨルシカ".into();
        keep_search(&mut store);
        store.palette_open = false;
        open_test_artist(&mut store, "UCa", "ヨルシカ");

        store.palette_query = "something else".into();
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Search))
        );
        assert_eq!(store.palette_query, "ヨルシカ");
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Home))
        );
    }

    #[test]
    fn a_local_playlist_leaves_the_search_one_step_back_with_its_scroll() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.palette_query = "ヨルシカ".into();
        store
            .palette_search
            .overlay_scroll()
            .set_offset(gpui::point(gpui::px(0.), gpui::px(-240.)));
        store.playlists.push(playlist("local"));
        keep_search(&mut store);
        store.palette_open = false;
        history::open(
            &mut store,
            Visit::new(Place::Library {
                tab: LibraryTab::Playlists,
                playlist: Some("local".into()),
                cloud: None,
            }),
        );
        history::show_current(&mut store);
        store.show_library_tab(LibraryTab::Playlists);
        follow(&mut store);

        assert_eq!(store.selected_playlist.as_ref().unwrap().id, "local");
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Search))
        );
        assert_eq!(store.palette_query, "ヨルシカ");
        assert_eq!(store.pages.scroll().offset().y, gpui::px(-240.));
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Home))
        );
    }

    fn playlist(id: &str) -> Playlist {
        Playlist {
            id: id.into(),
            name: id.into(),
            description: None,
            cover_url: None,
            tracks: vec![Track {
                id: id.into(),
                ..Default::default()
            }],
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn cloud_playlist_history_restores_the_selection_and_its_playable_tracks_together() {
        let (_rt, mut store) = test_store();
        let tab = LibraryTab::CloudPlaylists;
        store.show_library_tab(tab);
        follow(&mut store);
        let first = begin_cloud_playlist(&mut store, "A".into()).unwrap();
        store.music_view = MusicView::Home;
        follow(&mut store);
        store.show_library_tab(tab);
        follow(&mut store);
        let second = begin_cloud_playlist(&mut store, "B".into()).unwrap();
        finish_cloud_playlist(&mut store, second, Ok(playlist("B")));
        finish_cloud_playlist(&mut store, first, Ok(playlist("A")));
        assert_eq!(store.cloud_playlist().unwrap().tracks[0].id, "B");

        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Home))
        );
        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Library(tab))
        );
        assert_eq!(store.pages.cloud_selection().unwrap().id, "A");
        assert_eq!(store.cloud_playlist().unwrap().tracks[0].id, "A");
        store.mark_liked("A", true);
        assert!(store.cloud_playlist().unwrap().tracks[0].is_liked);

        store.apply_auth_change(Default::default());
        assert_eq!(store.pages.cloud_selection().unwrap().id, "A");
        assert!(store.cloud_playlist().is_none());
        assert_eq!(
            history::step(&mut store, Step::Forward),
            Some(Screen::Music(MusicView::Home))
        );
        assert_eq!(
            history::step(&mut store, Step::Forward),
            Some(Screen::Library(tab))
        );
        assert_eq!(store.pages.cloud_selection().unwrap().id, "B");
        assert!(store.cloud_playlist().is_none());
    }

    #[test]
    fn returning_to_an_artist_after_sign_out_reloads_the_same_visit() {
        let (_rt, mut store) = test_store();
        open_test_artist(&mut store, "UCa", "Artist");
        let (_, request) = prepare_remote_page(&mut store).unwrap();
        finish_artist(
            &mut store,
            request,
            Ok(ArtistPage {
                id: "UCa".into(),
                name: "Old result".into(),
                ..Default::default()
            }),
        );
        store
            .pages
            .scroll()
            .set_offset(gpui::point(gpui::px(0.), gpui::px(-240.)));
        store.music_view = MusicView::Home;
        follow(&mut store);
        store.apply_auth_change(Default::default());

        assert_eq!(
            history::step(&mut store, Step::Back),
            Some(Screen::Music(MusicView::Artist))
        );
        let (_, reloaded) = prepare_remote_page(&mut store).unwrap();
        assert_ne!(request, reloaded);
        assert!(prepare_remote_page(&mut store).is_none());
        assert_eq!(store.pages.scroll().offset().y, gpui::px(-240.));
        let visit = store.pages.artist().unwrap();
        assert_eq!(visit.known.id, "UCa");
        assert!(matches!(visit.page, Load::Loading));
        finish_artist(&mut store, request, Ok(ArtistPage::default()));
        assert!(matches!(store.pages.artist().unwrap().page, Load::Loading));
    }

    #[test]
    fn a_longer_list_keeps_the_songs_on_screen_in_place() {
        let song = |id: &str| Track {
            id: id.into(),
            ..Default::default()
        };
        let page = Rc::new(ArtistPage {
            top_tracks: vec![song("b"), song("a")],
            ..Default::default()
        });
        let whole = whole_list(Some(&page), &[song("a"), song("b"), song("c")]);
        let ids: Vec<_> = whole.iter().map(|track| track.id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "c"]);
    }
}
