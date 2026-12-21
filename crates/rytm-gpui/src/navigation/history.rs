//! The pages a listener visited, in order, and what each of them showed.
//!
//! The store holds the page on screen. A visit the listener leaves takes along whatever another
//! page could change, so going back shows the same page without asking anyone for it again.

use gpui::{AnyEntity, ScrollHandle};
use rytm_core::{AppAxis, DiscoveryFeed, MusicChartsData, Playlist, PopularMix, VideoItem};

use super::pages::{AlbumVisit, ArtistVisit};
use crate::{
    app::ControlAction,
    state::{AppStore, LibraryTab, MusicView, RemoteContext, YtSearchStatus, YtView},
    views::palette::ShownSearch,
};

const MAX_VISITS: usize = 50;

/// Which page is on screen, as the store says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    Music(MusicView),
    Library(LibraryTab),
    Video(YtView),
}

impl Screen {
    pub(crate) fn of(store: &AppStore) -> Self {
        match (store.axis, store.music_view) {
            (AppAxis::Music, MusicView::Library) => Self::Library(store.library_tab),
            (AppAxis::Music, view) => Self::Music(view),
            (AppAxis::YouTube, _) => Self::Video(store.yt_view),
        }
    }

    #[cfg(test)]
    fn axis(self) -> AppAxis {
        match self {
            Self::Music(_) | Self::Library(_) => AppAxis::Music,
            Self::Video(_) => AppAxis::YouTube,
        }
    }

    /// What puts this page on screen.
    pub(super) fn action(self) -> ControlAction {
        match self {
            Self::Music(view) => ControlAction::Music(view),
            Self::Library(tab) => ControlAction::LibraryTab(tab),
            Self::Video(view) => ControlAction::YouTube(view),
        }
    }

    /// The 端末 / YT Music switch turns one library page over. It is not a move to another page.
    fn turns_into(self, other: Self) -> bool {
        use LibraryTab as Tab;
        let (Self::Library(from), Self::Library(to)) = (self, other) else {
            return false;
        };
        [
            (Tab::Liked, Tab::CloudLiked),
            (Tab::Playlists, Tab::CloudPlaylists),
            (Tab::History, Tab::CloudHistory),
        ]
        .iter()
        .any(|&(device, cloud)| (from, to) == (device, cloud) || (from, to) == (cloud, device))
    }
}

/// A page with what it needs to be shown again. The boxed parts are filled in when the listener
/// leaves; until then the store has them.
pub(crate) enum Place {
    /// Home, the player and the equalizer show nothing but the store.
    Music(MusicView),
    Explore(Option<Box<ExploreShown>>),
    Discover(Option<Box<DiscoverShown>>),
    Library {
        tab: LibraryTab,
        playlist: Option<String>,
        cloud: Option<Box<CloudPlaylistVisit>>,
    },
    Search(Option<Box<ShownSearch>>),
    Artist(ArtistVisit),
    Album(AlbumVisit),
    Video(YtView),
    VideoSearch(Option<Box<VideoSearchShown>>),
}

impl Place {
    pub(crate) fn screen(&self) -> Screen {
        match self {
            Self::Music(view) => Screen::Music(*view),
            Self::Explore(_) => Screen::Music(MusicView::Explore),
            Self::Discover(_) => Screen::Music(MusicView::Discover),
            Self::Library { tab, .. } => Screen::Library(*tab),
            Self::Search(_) => Screen::Music(MusicView::Search),
            Self::Artist(_) => Screen::Music(MusicView::Artist),
            Self::Album(_) => Screen::Music(MusicView::Album),
            Self::Video(view) => Screen::Video(*view),
            Self::VideoSearch(_) => Screen::Video(YtView::Search),
        }
    }

    /// A page that is on screen now. `None` for artists and albums, which are more than a view.
    fn on_screen(screen: Screen) -> Option<Self> {
        Some(match screen {
            Screen::Music(MusicView::Artist | MusicView::Album) => return None,
            Screen::Music(MusicView::Explore) => Self::Explore(None),
            Screen::Music(MusicView::Discover) => Self::Discover(None),
            Screen::Music(MusicView::Search) => Self::Search(None),
            Screen::Music(view) => Self::Music(view),
            Screen::Library(tab) => Self::Library {
                tab,
                playlist: None,
                cloud: None,
            },
            Screen::Video(YtView::Search) => Self::VideoSearch(None),
            Screen::Video(view) => Self::Video(view),
        })
    }

    /// Takes from the store what this page showed.
    fn keep(&mut self, store: &mut AppStore) {
        match self {
            Self::Explore(shown) => *shown = Some(Box::new(ExploreShown::of(store))),
            Self::Discover(shown) => *shown = Some(Box::new(DiscoverShown::of(store))),
            Self::Library {
                tab: LibraryTab::Playlists,
                playlist,
                ..
            } => playlist.clone_from(&store.selected_playlist_id),
            Self::Search(shown) => *shown = Some(Box::new(ShownSearch::take(store))),
            Self::VideoSearch(shown) => *shown = Some(Box::new(VideoSearchShown::of(store))),
            Self::Library { .. }
            | Self::Music(_)
            | Self::Artist(_)
            | Self::Album(_)
            | Self::Video(_) => {}
        }
    }

    /// Hands back to the store what this page showed.
    fn put_back(&mut self, store: &mut AppStore) {
        match self {
            Self::Explore(shown) => {
                if let Some(shown) = shown.take() {
                    shown.put(store);
                }
            }
            Self::Discover(shown) => {
                if let Some(shown) = shown.take() {
                    shown.put(store);
                }
            }
            Self::Library {
                tab: LibraryTab::Playlists,
                playlist,
                ..
            } => {
                store.selected_playlist = playlist
                    .as_deref()
                    .and_then(|id| store.playlists.iter().find(|list| list.id == id))
                    .cloned();
                store.selected_playlist_id = store.selected_playlist.as_ref().map(|p| p.id.clone());
            }
            Self::Search(shown) => {
                if let Some(shown) = shown.take() {
                    shown.put(store);
                }
            }
            Self::VideoSearch(shown) => {
                if let Some(shown) = shown.take() {
                    shown.put(store);
                }
            }
            Self::Library { .. }
            | Self::Music(_)
            | Self::Artist(_)
            | Self::Album(_)
            | Self::Video(_) => {}
        }
    }
}

pub(crate) struct CloudPlaylistVisit {
    pub(crate) id: String,
    pub(super) context: RemoteContext,
    pub(super) request: u64,
    pub(super) details: Option<Playlist>,
}

impl CloudPlaylistVisit {
    pub(crate) fn playlist(&self, context: RemoteContext) -> Option<&Playlist> {
        self.details.as_ref().filter(|_| self.context == context)
    }
}

/// One stop on the way.
pub(crate) struct Visit {
    pub(super) place: Place,
    pub(super) scroll: ScrollHandle,
    pub(super) remote: Option<RemoteContext>,
    /// What the page keeps for itself while it is open. See [`super::page_state`].
    pub(super) state: Option<AnyEntity>,
}

impl Visit {
    pub(super) fn new(place: Place) -> Self {
        Self {
            place,
            scroll: ScrollHandle::new(),
            remote: None,
            state: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Back,
    Forward,
}

/// Never empty: the page on screen is always one of the visits.
pub(crate) struct History {
    visits: Vec<Visit>,
    at: usize,
    revision: u64,
    requests: u64,
}

impl History {
    pub(crate) fn starting_at(axis: AppAxis) -> Self {
        let place = match axis {
            AppAxis::Music => Place::Music(MusicView::Home),
            AppAxis::YouTube => Place::Video(YtView::Home),
        };
        Self {
            visits: vec![Visit::new(place)],
            at: 0,
            revision: 0,
            requests: 0,
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn current(&self) -> &Visit {
        &self.visits[self.at]
    }

    pub(super) fn current_mut(&mut self) -> &mut Visit {
        &mut self.visits[self.at]
    }

    /// The scroll position of the page on screen. It stays with the visit.
    pub(crate) fn scroll(&self) -> ScrollHandle {
        self.current().scroll.clone()
    }

    pub(crate) fn artist(&self) -> Option<&ArtistVisit> {
        match &self.current().place {
            Place::Artist(visit) => Some(visit),
            _ => None,
        }
    }

    pub(crate) fn album(&self) -> Option<&AlbumVisit> {
        match &self.current().place {
            Place::Album(visit) => Some(visit),
            _ => None,
        }
    }

    pub(crate) fn cloud_selection(&self) -> Option<&CloudPlaylistVisit> {
        match &self.current().place {
            Place::Library {
                tab: LibraryTab::CloudPlaylists,
                cloud,
                ..
            } => cloud.as_deref(),
            _ => None,
        }
    }

    /// Whether an artist or album page on screen is still waiting for something.
    pub(crate) fn page_loading(&self) -> bool {
        match &self.current().place {
            Place::Artist(visit) => visit.is_loading(),
            Place::Album(visit) => visit.is_loading(),
            _ => false,
        }
    }

    /// A number that ties an answer to the visits that asked for it.
    pub(super) fn next_request(&mut self) -> u64 {
        self.requests += 1;
        self.requests
    }

    pub(super) fn visits_mut(&mut self) -> impl Iterator<Item = &mut Visit> {
        self.visits.iter_mut()
    }

    fn push(&mut self, visit: Visit) {
        self.revision = self.revision.wrapping_add(1);
        self.visits.truncate(self.at + 1);
        self.visits.push(visit);
        if self.visits.len() > MAX_VISITS {
            self.visits.remove(0);
        }
        self.at = self.visits.len() - 1;
    }

    /// The nearest visit in that direction that can be shown.
    fn next_stop(&self, step: Step, video: bool) -> Option<usize> {
        let reachable = |&index: &usize| {
            video || !matches!(self.visits[index].place.screen(), Screen::Video(_))
        };
        match step {
            Step::Back => (0..self.at).rev().find(reachable),
            Step::Forward => (self.at + 1..self.visits.len()).find(reachable),
        }
    }

    /// The artist or album page last seen, for a return to the music side of the app.
    fn latest(&self, screen: Screen) -> Option<Visit> {
        let visit = self.visits[..=self.at]
            .iter()
            .rev()
            .find(|visit| visit.place.screen() == screen)?;
        let place = match &visit.place {
            Place::Artist(artist) => Place::Artist(artist.clone()),
            Place::Album(album) => Place::Album(album.clone()),
            _ => return None,
        };
        Some(Visit {
            place,
            scroll: visit.scroll.clone(),
            remote: visit.remote,
            state: None,
        })
    }

    /// Shows a like on every page that is still one step or more away.
    pub(crate) fn mark_liked(&mut self, id: &str, liked: bool) {
        for visit in &mut self.visits {
            match &mut visit.place {
                Place::Artist(artist) => artist.mark_liked(id, liked),
                Place::Album(album) => album.mark_liked(id, liked),
                Place::Search(Some(shown)) => shown.mark_liked(id, liked),
                Place::Library {
                    cloud: Some(cloud), ..
                } => {
                    for track in cloud.details.iter_mut().flat_map(|list| &mut list.tracks) {
                        if track.id == id {
                            track.is_liked = liked;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    #[cfg(test)]
    fn screens(&self) -> Vec<Screen> {
        self.visits
            .iter()
            .map(|visit| visit.place.screen())
            .collect()
    }
}

/// Leaves the page on screen for `visit`.
pub(super) fn open(store: &mut AppStore, visit: Visit) {
    keep_current(store);
    store.pages.push(visit);
}

fn keep_current(store: &mut AppStore) {
    let mut place = std::mem::replace(
        &mut store.pages.current_mut().place,
        Place::Music(MusicView::Home),
    );
    place.keep(store);
    store.pages.current_mut().place = place;
}

/// Records the page the store has just moved to, if it is another one.
pub(crate) fn follow(store: &mut AppStore) {
    let screen = Screen::of(store);
    let left = store.pages.current().place.screen();
    if left == screen {
        return;
    }
    if left.turns_into(screen) {
        keep_current(store);
        if let (Place::Library { tab, .. }, Screen::Library(next)) =
            (&mut store.pages.current_mut().place, screen)
        {
            *tab = next;
        }
        store.pages.revision = store.pages.revision.wrapping_add(1);
        show_current(store);
        return;
    }
    let visit = match Place::on_screen(screen) {
        Some(place) => Visit {
            // The library keeps the order and place of each list while its tabs change.
            state: matches!((left, screen), (Screen::Library(_), Screen::Library(_)))
                .then(|| store.pages.current().state.clone())
                .flatten(),
            ..Visit::new(place)
        },
        None => match store.pages.latest(screen) {
            Some(visit) => visit,
            None => {
                store.music_view = MusicView::Home;
                Visit::new(Place::Music(MusicView::Home))
            }
        },
    };
    open(store, visit);
}

/// Moves to the nearest page in that direction and gives the store what it showed. Returns the
/// page to put on screen, or `None` when there is none.
pub(super) fn step(store: &mut AppStore, step: Step) -> Option<Screen> {
    let to = store
        .pages
        .next_stop(step, store.config.youtube_axis_enabled)?;
    keep_current(store);
    store.pages.at = to;
    store.pages.revision = store.pages.revision.wrapping_add(1);
    show_current(store);
    Some(store.pages.current().place.screen())
}

/// Gives the store what the current visit showed.
pub(super) fn show_current(store: &mut AppStore) {
    let mut place = std::mem::replace(
        &mut store.pages.current_mut().place,
        Place::Music(MusicView::Home),
    );
    place.put_back(store);
    store.pages.current_mut().place = place;
}

pub(crate) struct ExploreShown {
    remote: RemoteContext,
    country: String,
    genre: Option<String>,
    genre_params: Option<String>,
    /// `None` when the answer for this filter had not arrived yet.
    charts: Option<MusicChartsData>,
    mixes: Vec<PopularMix>,
}

impl ExploreShown {
    fn of(store: &AppStore) -> Self {
        Self {
            remote: store.remote_context(),
            country: store.explore_country.clone(),
            genre: store.explore_genre.clone(),
            genre_params: store.explore_genre_params.clone(),
            charts: store.charts.clone().filter(|_| !store.explore_loading),
            mixes: store.mixes.clone(),
        }
    }

    fn put(self, store: &mut AppStore) {
        // The same filter still has its charts in the store, perhaps newer ones.
        let current = self.remote == store.remote_context();
        if current
            && store.explore_country == self.country
            && store.explore_genre == self.genre
            && store.explore_genre_params == self.genre_params
        {
            return;
        }
        store.explore_country = self.country;
        store.explore_genre = self.genre;
        store.explore_genre_params = self.genre_params;
        store.charts = self.charts.filter(|_| current);
        store.mixes = if current { self.mixes } else { Vec::new() };
        store.explore_loading = false;
    }
}

pub(crate) struct DiscoverShown {
    mode: String,
    mood: Option<String>,
    new_artists: bool,
    reroll: u64,
    feed: Option<DiscoveryFeed>,
    /// A song hidden since then must not come back with an old feed.
    generation: u64,
}

impl DiscoverShown {
    fn of(store: &AppStore) -> Self {
        Self {
            mode: store.discover_mode.clone(),
            mood: store.discover_mood.clone(),
            new_artists: store.discover_new_artists,
            reroll: store.discover_reroll,
            feed: store.discover.clone().filter(|_| !store.discover_loading),
            generation: store.recommendation_generation,
        }
    }

    fn put(self, store: &mut AppStore) {
        if store.recommendation_generation == self.generation
            && store.discover_mode == self.mode
            && store.discover_mood == self.mood
            && store.discover_new_artists == self.new_artists
            && store.discover_reroll == self.reroll
        {
            return;
        }
        store.discover_mode = self.mode;
        store.discover_mood = self.mood;
        store.discover_new_artists = self.new_artists;
        store.discover_reroll = self.reroll;
        store.discover = self
            .feed
            .filter(|_| store.recommendation_generation == self.generation);
        store.discover_visibility = Default::default();
        store.discover_loading = false;
    }
}

pub(crate) struct VideoSearchShown {
    remote: Option<RemoteContext>,
    query: String,
    results: Vec<VideoItem>,
    status: YtSearchStatus,
}

impl VideoSearchShown {
    fn of(store: &AppStore) -> Self {
        Self {
            remote: store.cinema_search_context,
            query: store.cinema_search_query.clone(),
            results: store.yt_search_results.clone(),
            status: store.cinema_search_status,
        }
    }

    fn put(self, store: &mut AppStore) {
        let same_search = store.cinema_search_query == self.query
            && store.cinema_search_context == Some(store.remote_context());
        let current = self.remote == Some(store.remote_context());
        if same_search && current {
            return;
        }
        store.begin_video_search(&self.query);
        if current && self.status != YtSearchStatus::Loading {
            store.yt_search_results = self.results;
            store.cinema_search_status = self.status;
        } else {
            store.cinema_search_context = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::{AlbumCard, ArtistCard, Playlist, Track};

    use super::*;
    use crate::state::tests::{test_store, video_snapshot};

    const HOME: Screen = Screen::Music(MusicView::Home);
    const EXPLORE: Screen = Screen::Music(MusicView::Explore);
    const ARTIST: Screen = Screen::Music(MusicView::Artist);
    const ALBUM: Screen = Screen::Music(MusicView::Album);
    const CINEMA: Screen = Screen::Video(YtView::Cinema);

    /// What a click on a sidebar entry does to the store.
    fn go(store: &mut AppStore, screen: Screen) {
        put(store, screen);
        follow(store);
    }

    fn put(store: &mut AppStore, screen: Screen) {
        match screen {
            Screen::Music(view) => (store.axis, store.music_view) = (AppAxis::Music, view),
            Screen::Library(tab) => {
                store.axis = AppAxis::Music;
                store.music_view = MusicView::Library;
                store.library_tab = tab;
            }
            Screen::Video(view) => (store.axis, store.yt_view) = (AppAxis::YouTube, view),
        }
    }

    fn walk(store: &mut AppStore, to: Step) -> Option<Screen> {
        let screen = step(store, to)?;
        if store.axis != screen.axis() {
            store.begin_axis_move(screen.axis());
        }
        put(store, screen);
        follow(store);
        Some(screen)
    }

    fn artist(store: &mut AppStore, id: &str) {
        let request = store.pages.next_request();
        let card = ArtistCard {
            id: id.into(),
            name: format!("Artist {id}"),
            ..Default::default()
        };
        open(
            store,
            Visit::new(Place::Artist(ArtistVisit::new(request, card))),
        );
        put(store, ARTIST);
        follow(store);
    }

    fn shown_artist(store: &AppStore) -> &str {
        &store.pages.artist().expect("an artist page").known.id
    }

    #[test]
    fn back_and_forward_walk_the_pages_and_a_new_page_drops_the_way_forward() {
        let (_rt, mut store) = test_store();
        assert_eq!(walk(&mut store, Step::Back), None);
        go(&mut store, EXPLORE);
        artist(&mut store, "UCa");
        artist(&mut store, "UCb");
        assert_eq!(shown_artist(&store), "UCb");

        assert_eq!(walk(&mut store, Step::Back), Some(ARTIST));
        assert_eq!(shown_artist(&store), "UCa");
        assert_eq!(walk(&mut store, Step::Back), Some(EXPLORE));
        assert_eq!(walk(&mut store, Step::Forward), Some(ARTIST));
        assert_eq!(shown_artist(&store), "UCa");

        go(&mut store, HOME);
        assert_eq!(walk(&mut store, Step::Forward), None);
        assert_eq!(store.pages.screens(), [HOME, EXPLORE, ARTIST, HOME]);
    }

    #[test]
    fn staying_on_a_page_adds_nothing() {
        let (_rt, mut store) = test_store();
        for _ in 0..3 {
            go(&mut store, HOME);
        }
        assert_eq!(store.pages.screens(), [HOME]);
    }

    #[test]
    fn the_history_keeps_the_latest_fifty_pages() {
        let (_rt, mut store) = test_store();
        for index in 0..80 {
            artist(&mut store, &format!("UC{index}"));
        }
        assert_eq!(store.pages.screens().len(), MAX_VISITS);
        let mut steps = 0;
        while walk(&mut store, Step::Back).is_some() {
            steps += 1;
        }
        assert_eq!(steps, MAX_VISITS - 1);
        assert_eq!(shown_artist(&store), "UC30");
    }

    #[test]
    fn pages_of_both_sides_share_one_history_and_video_pages_are_skipped_while_video_is_off() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        go(&mut store, Screen::Video(YtView::Home));
        go(&mut store, CINEMA);
        go(&mut store, EXPLORE);
        assert_eq!(walk(&mut store, Step::Back), Some(CINEMA));
        assert_eq!(walk(&mut store, Step::Forward), Some(EXPLORE));

        store.config.youtube_axis_enabled = false;
        assert_eq!(walk(&mut store, Step::Back), Some(HOME));
        assert_eq!(walk(&mut store, Step::Forward), Some(EXPLORE));
    }

    #[test]
    fn a_player_opened_video_is_a_stop_in_history() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        put(&mut store, CINEMA);
        follow(&mut store);
        assert_eq!(store.pages.screens(), [HOME, CINEMA]);
    }

    #[test]
    fn a_late_video_snapshot_after_back_keeps_the_music_page() {
        use rytm_core::PlaybackSnapshot;

        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        let hear = |store: &mut AppStore, axis, axis_revision| {
            store.set_playback(PlaybackSnapshot {
                axis,
                axis_revision,
                ..video_snapshot()
            });
            follow(store);
        };
        // `ryt <link>` starts a video while Home is up: the window goes along.
        hear(&mut store, AppAxis::YouTube, 1);
        assert_eq!(store.pages.screens(), [HOME, CINEMA]);

        // Back. What the player said before it heard of that comes late, twice.
        assert_eq!(walk(&mut store, Step::Back), Some(HOME));
        hear(&mut store, AppAxis::YouTube, 1);
        store.finish_axis_move(Some(2));
        hear(&mut store, AppAxis::YouTube, 1);
        hear(&mut store, AppAxis::Music, 2);
        assert_eq!(Screen::of(&store), HOME);
        assert_eq!(store.pages.screens(), [HOME, CINEMA]);

        // Forward and Back again before the player has answered either.
        assert_eq!(walk(&mut store, Step::Forward), Some(CINEMA));
        assert_eq!(walk(&mut store, Step::Back), Some(HOME));
        hear(&mut store, AppAxis::YouTube, 3);
        store.finish_axis_move(Some(3));
        hear(&mut store, AppAxis::YouTube, 3);
        store.finish_axis_move(Some(4));
        hear(&mut store, AppAxis::Music, 4);
        assert_eq!(Screen::of(&store), HOME);
        assert_eq!(store.pages.screens(), [HOME, CINEMA]);

        // The same video, started from outside once more, is a new page all the same.
        hear(&mut store, AppAxis::YouTube, 5);
        assert_eq!(Screen::of(&store), CINEMA);
    }

    #[test]
    fn returning_to_the_music_side_shows_the_artist_that_was_open() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        artist(&mut store, "UCa");
        go(&mut store, Screen::Video(YtView::Home));
        go(&mut store, ARTIST);
        assert_eq!(shown_artist(&store), "UCa");
        assert_eq!(
            walk(&mut store, Step::Back),
            Some(Screen::Video(YtView::Home))
        );
    }

    #[test]
    fn a_page_without_its_artist_is_home_instead_of_nothing() {
        let (_rt, mut store) = test_store();
        go(&mut store, EXPLORE);
        go(&mut store, ALBUM);
        assert_eq!(store.music_view, MusicView::Home);
        assert_eq!(store.pages.screens(), [HOME, EXPLORE, HOME]);
    }

    #[test]
    fn going_back_shows_the_charts_and_the_playlist_that_were_on_screen() {
        let (_rt, mut store) = test_store();
        let charts = |country: &str| MusicChartsData {
            country: country.into(),
            top_tracks: vec![Track {
                id: country.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        go(&mut store, EXPLORE);
        store.explore_country = "US".into();
        store.charts = Some(charts("US"));
        store
            .pages
            .scroll()
            .set_offset(gpui::point(gpui::px(0.0), gpui::px(-480.0)));
        artist(&mut store, "UCa");
        go(&mut store, EXPLORE);
        assert_eq!(store.pages.scroll().offset().y, gpui::px(0.0));
        store.explore_country = "KR".into();
        store.charts = Some(charts("KR"));

        walk(&mut store, Step::Back);
        walk(&mut store, Step::Back);
        assert_eq!(store.explore_country, "US");
        assert_eq!(store.charts.as_ref().unwrap().top_tracks[0].id, "US");
        assert_eq!(store.pages.scroll().offset().y, gpui::px(-480.0));

        let list = |id: &str| Playlist {
            id: id.into(),
            name: id.into(),
            description: None,
            cover_url: None,
            tracks: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        store.playlists = vec![list("one"), list("two")];
        go(&mut store, Screen::Library(LibraryTab::Playlists));
        store.selected_playlist_id = Some("two".into());
        artist(&mut store, "UCb");
        store.selected_playlist_id = Some("one".into());
        walk(&mut store, Step::Back);
        assert_eq!(store.selected_playlist_id.as_deref(), Some("two"));
        assert_eq!(store.selected_playlist.as_ref().unwrap().id, "two");
    }

    #[test]
    fn charts_that_were_still_loading_are_asked_for_again() {
        let (_rt, mut store) = test_store();
        go(&mut store, EXPLORE);
        store.charts = Some(MusicChartsData::default());
        store.explore_country = "KR".into();
        store.explore_loading = true;
        go(&mut store, HOME);
        store.explore_country = "JP".into();
        walk(&mut store, Step::Back);
        assert_eq!(store.explore_country, "KR");
        assert!(store.charts.is_none() && !store.explore_loading);
    }

    #[test]
    fn a_song_hidden_since_does_not_return_with_an_old_discovery_feed() {
        for hidden_since in [false, true] {
            let (_rt, mut store) = test_store();
            go(&mut store, Screen::Music(MusicView::Discover));
            store.discover = Some(DiscoveryFeed::default());
            let mode = store.discover_mode.clone();
            go(&mut store, HOME);
            store.discover_mode = "deep_cuts".into();
            store.discover = None;
            if hidden_since {
                store.recommendation_generation += 1;
            }
            walk(&mut store, Step::Back);
            assert_eq!(store.discover_mode, mode);
            assert_eq!(store.discover.is_some(), !hidden_since);
        }
    }

    #[test]
    fn the_library_switch_turns_the_page_over_without_a_new_visit() {
        let (_rt, mut store) = test_store();
        go(&mut store, Screen::Library(LibraryTab::Liked));
        go(&mut store, Screen::Library(LibraryTab::CloudLiked));
        assert_eq!(
            store.pages.screens(),
            [HOME, Screen::Library(LibraryTab::CloudLiked)]
        );
        go(&mut store, Screen::Library(LibraryTab::History));
        assert_eq!(store.pages.screens().len(), 3);
    }

    #[test]
    fn an_album_page_is_found_again_with_what_it_showed() {
        let (_rt, mut store) = test_store();
        let request = store.pages.next_request();
        let card = AlbumCard {
            id: "MPREb_1".into(),
            title: "盗作".into(),
            ..Default::default()
        };
        open(
            &mut store,
            Visit::new(Place::Album(AlbumVisit::new(request, card))),
        );
        put(&mut store, ALBUM);
        go(&mut store, HOME);
        assert!(store.pages.album().is_none());
        assert_eq!(walk(&mut store, Step::Back), Some(ALBUM));
        assert_eq!(store.pages.album().unwrap().known.title, "盗作");
        assert!(store.pages.page_loading());
    }
}
