use gpui::prelude::FluentBuilder as _;
use std::{sync::Arc, time::Duration};

use gpui::{
    AppContext, Context, Div, ElementId, Entity, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, ScrollHandle, StatefulInteractiveElement, Styled, WeakEntity, Window, div,
    linear_color_stop, linear_gradient, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    scroll::{Scrollbar, ScrollbarMode},
};
use rytm_core::{
    AlbumCard, AppAxis, ArtistCard, MusicSearchResults, MusicSearchTop, Track, VideoItem,
};
use rytm_server::{BackendError, BackendResult, EnqueueRequest, PlayRequest, RytmBackend};
use tokio::task::JoinSet;

use crate::{
    app::{ControlAction, UltraFastApp},
    components::{
        page::{Bars, space},
        parts::SLIM_ROW,
    },
    glass::{Surface, cast, glass_bevel, glass_mode, glass_plate},
    i18n::Text,
    icons::{IconName, icon},
    navigation,
    state::{AppStore, MusicView, RemoteContext, YtView},
};

mod filter;
mod links;
mod result;
mod rows;
pub(crate) use filter::ResultFilter;
use links::{LinkQuery, Unsupported};
pub(crate) use rows::PlaylistSearchKeys;
use rows::{Action, Listing, ResultRow, Section, filter_for, find_track, video_results};

const SEARCH_HEADER: f32 = 64.0;
const RESULTS_PADDING: f32 = 16.0;
const SECTION_HEIGHT: f32 = 32.0;
const STATUS_HEIGHT: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionStep {
    Up,
    Down,
}

fn selected_index(rows: &[ResultRow], selected: Option<&Action>) -> Option<usize> {
    let selected = selected?;
    rows.iter().position(|row| &row.action == selected)
}

/// The row that the listener moved the highlight to, wherever it is by now.
fn steered_index(store: &AppStore, rows: &[ResultRow]) -> Option<usize> {
    let search = &store.palette_search;
    selected_index(rows, search.selected_action()).filter(|_| search.steered)
}

/// The row the list highlights and Enter runs: the one that the listener went to, else the
/// first, whatever arrives.
fn highlighted(store: &AppStore, rows: &[ResultRow]) -> Option<usize> {
    steered_index(store, rows).or_else(|| (!rows.is_empty()).then_some(0))
}

fn step_selection(selected: Option<usize>, count: usize, step: SelectionStep) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(current) = selected else {
        return Some(0);
    };
    let next = match step {
        SelectionStep::Down => (current + 1).min(last),
        SelectionStep::Up => current.saturating_sub(1),
    };
    Some(next)
}

pub(crate) fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn unsupported_message(store: &AppStore, kind: Unsupported) -> &'static str {
    match kind {
        Unsupported::Unrelated => store.t(
            "Only YouTube and YouTube Music links can be opened. Try keywords instead.",
            "YouTube と YouTube Music のリンクだけ開けます。キーワードで検索してください。",
        ),
        Unsupported::NoMedia => store.t(
            "No video or playlist found in this link. Check it or try keywords.",
            "このリンクに動画やプレイリストが見つかりません。リンクを確認するか、キーワードで検索してください。",
        ),
    }
}

fn rows_for_store(store: &AppStore) -> Vec<ResultRow> {
    Listing::of(store).rows
}

fn submitted_action(store: &AppStore, input: &str) -> Option<Action> {
    let scope = SearchScope::active(store)?;
    let search = &store.palette_search;
    if input.trim() != store.palette_query || search.scope.is_some_and(|s| s != scope) {
        return None;
    }
    let shown = search.shown.as_ref()?;
    rows_for_store(store)
        .into_iter()
        .find(|row| &row.action == shown)
        .map(|row| row.action)
}

pub(super) fn play_request(
    app: &UltraFastApp,
    request: PlayRequest,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move { backend.play(request).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

pub(super) fn play_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    play_request(
        app,
        PlayRequest {
            track: Some(track),
            ..Default::default()
        },
        cx,
    );
}

fn execute(
    app: &mut UltraFastApp,
    action: Action,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    // A page opened from here keeps these results one step back, so it closes the search itself.
    match &action {
        Action::Artist(id) => {
            let card = rows::artists(&app.store, true)
                .find(|card| card.id == *id)
                .cloned();
            if let Some(card) = card {
                navigation::open_artist_card(app, card, window, cx);
            }
            return;
        }
        Action::Album(id) => {
            let card = rows::albums(&app.store, true)
                .find(|card| card.id == *id)
                .cloned();
            if let Some(card) = card {
                navigation::open_album_card(app, card, window, cx);
            }
            return;
        }
        Action::LocalPlaylist(id) => {
            navigation::open_local_playlist(app, id.clone(), window, cx);
            return;
        }
        Action::Video(_) | Action::Link(_, AppAxis::YouTube) => {
            navigation::keep_search(&mut app.store);
            app.uncover_page(window, cx);
        }
        Action::Link(_, AppAxis::Music) if app.store.axis != AppAxis::Music => {
            navigation::keep_search(&mut app.store);
            app.uncover_page(window, cx);
        }
        _ => {}
    }
    if app.store.palette_open {
        app.dispatch(ControlAction::CloseOverlay, window, cx);
    }
    match action {
        Action::Control(action) => app.dispatch(action, window, cx),
        Action::JumpToClimax => {
            app.jump_to_next_climax(cx);
        }
        Action::CycleWaveformFx => app.cycle_waveform_fx_mode(cx),
        Action::Track(id) => {
            if let Some(track) = find_track(&app.store, &id) {
                play_track(app, track, cx);
            }
        }
        Action::Artist(_) | Action::Album(_) | Action::LocalPlaylist(_) => {}
        Action::Video(id) => {
            let video = video_results(&app.store)
                .find(|video| video.id == id)
                .cloned();
            if let Some(video) = video {
                super::cinema::play_video(app, video, None, window, cx);
                navigation::follow(&mut app.store);
            }
        }
        Action::Link(video, axis) => play_link(app, video.request(axis), window, cx),
        Action::Theme(theme) => {
            super::settings::change_config(app, cx, move |config| config.theme = theme.into())
        }
        Action::CloudPlaylist(id) => play_cloud_playlist(app, id, cx),
    }
    cx.notify();
}

fn prepare_link(store: &mut AppStore, mut request: PlayRequest) -> PlayRequest {
    if request.axis == Some(AppAxis::YouTube)
        && let Some(video) = store.playback.current_video.as_ref()
        && request.video_id.as_ref() == Some(&video.id)
    {
        // The playback event only navigates on an ID change. A second timecode still opens Cinema.
        store.yt_view = YtView::Cinema;
        request.video = Some(video.clone());
        request.video_id = None;
    }
    request
}

pub(super) fn play_link(
    app: &mut UltraFastApp,
    request: PlayRequest,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let request = prepare_link(&mut app.store, request);
    if let Some(axis) = request.axis {
        app.store.axis = axis;
        if axis == AppAxis::YouTube {
            app.store.yt_view = YtView::Cinema;
        }
        navigation::follow(&mut app.store);
    }
    app.window_focus.focus(window, cx);
    play_request(app, request, cx);
}

pub(super) fn play_cloud_playlist(app: &UltraFastApp, id: String, cx: &mut Context<UltraFastApp>) {
    let pick = app.store.server_state.backend.begin_pick();
    app.run_backend(
        move |backend| async move {
            let playlist = backend.music_playlist(id).await?;
            if playlist.tracks.is_empty() {
                return Err(BackendError::not_found("No tracks in playlist"));
            }
            backend
                .enqueue(EnqueueRequest {
                    tracks: playlist.tracks,
                    play_now: Some(true),
                    pick: Some(pick),
                    ..Default::default()
                })
                .await
        },
        |_, _, _| {},
        cx,
    );
}

/// What the YouTube-only search field does with its text.
enum VideoFieldAction {
    Search,
    Play(links::VideoLink, AppAxis),
    Playlist(String),
    Notice(&'static str),
}

fn video_field_action(store: &AppStore, query: &str) -> VideoFieldAction {
    match links::classify(query) {
        LinkQuery::Keywords => VideoFieldAction::Search,
        LinkQuery::Video(video) => {
            let axis = if store.config.youtube_axis_enabled {
                AppAxis::YouTube
            } else {
                AppAxis::Music
            };
            VideoFieldAction::Play(video, axis)
        }
        LinkQuery::Playlist(id) => VideoFieldAction::Playlist(id),
        LinkQuery::Unsupported(kind) => VideoFieldAction::Notice(unsupported_message(store, kind)),
    }
}

/// Answers a link submitted from the YouTube-only search field and returns `true`. Plain
/// keywords return `false` so the caller runs its normal search. Links are never searched.
pub(super) fn open_link_from_video_search(
    app: &mut UltraFastApp,
    query: &str,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    match video_field_action(&app.store, query) {
        VideoFieldAction::Search => return false,
        VideoFieldAction::Play(link, axis) => play_link(app, link.request(axis), window, cx),
        VideoFieldAction::Playlist(id) => play_cloud_playlist(app, id, cx),
        VideoFieldAction::Notice(message) => app.store.toast("info", message),
    }
    cx.notify();
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchSurface {
    Palette,
    Inline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SearchScope {
    surface: SearchSurface,
    hide_shorts: Option<bool>,
    remote: RemoteContext,
}

impl SearchScope {
    fn active(store: &AppStore) -> Option<Self> {
        let surface = if store.palette_open {
            SearchSurface::Palette
        } else if !store.mini_mode
            && store.axis == AppAxis::Music
            && store.music_view == MusicView::Search
        {
            SearchSurface::Inline
        } else {
            return None;
        };
        Some(Self {
            surface,
            remote: store.remote_context(),
            hide_shorts: store
                .config
                .youtube_axis_enabled
                .then_some(store.config.hide_shorts),
        })
    }
}

#[derive(Default)]
enum RemoteSearch<T> {
    #[default]
    Idle,
    Pending,
    Ready(T),
    Failed,
}

/// How far a remote search has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Idle,
    Pending,
    Ready,
    Failed,
}

impl Progress {
    /// Two searches behind one list. It waits for both, and what one of them found is a result.
    fn with(self, other: Self) -> Self {
        match (self, other) {
            (Self::Pending, _) | (_, Self::Pending) => Self::Pending,
            (Self::Ready, _) | (_, Self::Ready) => Self::Ready,
            (Self::Failed, _) | (_, Self::Failed) => Self::Failed,
            (Self::Idle, Self::Idle) => Self::Idle,
        }
    }
}

impl<T> RemoteSearch<T> {
    fn asked(ask: bool) -> Self {
        if ask { Self::Pending } else { Self::Idle }
    }

    fn progress(&self) -> Progress {
        match self {
            Self::Idle => Progress::Idle,
            Self::Pending => Progress::Pending,
            Self::Ready(_) => Progress::Ready,
            Self::Failed => Progress::Failed,
        }
    }

    fn data(&self) -> Option<&T> {
        match self {
            Self::Ready(data) => Some(data),
            _ => None,
        }
    }

    fn complete(&mut self, result: BackendResult<T>) -> bool {
        if !matches!(self, Self::Pending) {
            return false;
        }
        *self = match result {
            Ok(data) => Self::Ready(data),
            Err(error) => {
                tracing::debug!(%error, "Search provider failed");
                Self::Failed
            }
        };
        true
    }
}

/// A search somebody else answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Music,
    /// Albums alone. The music search names only a few.
    Albums,
    /// Artists alone. The music search names only a few.
    Artists,
    Videos,
}

enum SearchResponse {
    Music(Box<BackendResult<MusicSearchResults>>),
    Albums(BackendResult<Vec<AlbumCard>>),
    Artists(BackendResult<Vec<ArtistCard>>),
    Videos(BackendResult<Vec<VideoItem>>),
}

impl SearchResponse {
    fn music(result: BackendResult<MusicSearchResults>) -> Self {
        Self::Music(Box::new(result))
    }
}

impl Source {
    async fn ask(
        self,
        backend: Arc<dyn RytmBackend>,
        query: String,
        hide_shorts: bool,
    ) -> SearchResponse {
        match self {
            Self::Music => SearchResponse::music(backend.music_search(query, "all".into()).await),
            Self::Albums => {
                let found = backend.music_search(query, "albums".into()).await;
                SearchResponse::Albums(found.map(|found| found.albums))
            }
            Self::Artists => {
                let found = backend.music_search(query, "artists".into()).await;
                SearchResponse::Artists(found.map(|found| found.artists))
            }
            Self::Videos => {
                SearchResponse::Videos(backend.youtube_search(query, hide_shorts).await)
            }
        }
    }

    fn failed(self, error: BackendError) -> SearchResponse {
        match self {
            Self::Music => SearchResponse::music(Err(error)),
            Self::Albums => SearchResponse::Albums(Err(error)),
            Self::Artists => SearchResponse::Artists(Err(error)),
            Self::Videos => SearchResponse::Videos(Err(error)),
        }
    }
}

/// How a search page that comes back on screen goes on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resume {
    /// It shows the results it had.
    Results,
    /// It asks for its query under the filter it has.
    Query,
}

#[derive(Default)]
pub(crate) struct PaletteSearch {
    generation: u64,
    /// The chip chosen in this search box. Typing keeps it, and a box that comes back on screen
    /// starts from everything again.
    filter: ResultFilter,
    scope: Option<SearchScope>,
    jobs: Option<WeakEntity<SearchJob>>,
    selected: Option<(Action, usize)>,
    /// The listener moved the highlight, so it stays where it is.
    steered: bool,
    shown: Option<Action>,
    overlay_scroll: ScrollHandle,
    restore_offset: Option<Point<Pixels>>,
    music: RemoteSearch<MusicSearchResults>,
    albums: RemoteSearch<Vec<AlbumCard>>,
    artists: RemoteSearch<Vec<ArtistCard>>,
    videos: RemoteSearch<Vec<VideoItem>>,
    resume: Option<Resume>,
}

impl PaletteSearch {
    pub(crate) fn overlay_scroll(&self) -> ScrollHandle {
        self.overlay_scroll.clone()
    }

    /// Shows a like on the songs found.
    pub(crate) fn mark_liked(&mut self, id: &str, liked: bool) {
        let RemoteSearch::Ready(found) = &mut self.music else {
            return;
        };
        let best = match &mut found.top {
            Some(MusicSearchTop::Track(track)) => Some(&mut **track),
            _ => None,
        };
        for track in found.tracks.iter_mut().chain(best) {
            if track.id == id {
                track.is_liked = liked;
            }
        }
    }

    fn begin(&mut self, scope: SearchScope, search_remote: bool) -> u64 {
        self.generation += 1;
        self.scope = Some(scope);
        self.selected = None;
        self.steered = false;
        self.shown = None;
        self.restore_offset = None;
        self.music = RemoteSearch::asked(search_remote);
        self.albums = RemoteSearch::asked(search_remote && self.filter == ResultFilter::Albums);
        self.artists = RemoteSearch::asked(search_remote && self.filter == ResultFilter::Artists);
        self.videos = RemoteSearch::asked(search_remote && scope.hide_shorts.is_some());
        self.generation
    }

    fn apply(&mut self, response: SearchResponse) -> bool {
        match response {
            SearchResponse::Music(result) => self.music.complete(*result),
            SearchResponse::Albums(result) => self.albums.complete(result),
            SearchResponse::Artists(result) => self.artists.complete(result),
            SearchResponse::Videos(result) => self.videos.complete(result),
        }
    }

    /// The searches that still have to be asked.
    fn pending(&self) -> Vec<Source> {
        [
            (Source::Music, self.music.progress()),
            (Source::Albums, self.albums.progress()),
            (Source::Artists, self.artists.progress()),
            (Source::Videos, self.videos.progress()),
        ]
        .into_iter()
        .filter(|(_, progress)| *progress == Progress::Pending)
        .map(|(source, _)| source)
        .collect()
    }

    fn selected_action(&self) -> Option<&Action> {
        self.selected.as_ref().map(|(action, _)| action)
    }

    /// The listener moves the highlight to a row.
    fn steer_to(&mut self, action: Action, index: usize) {
        self.selected = Some((action, index));
        self.steered = true;
        self.restore_offset = None;
    }

    /// Narrows the rows already collected. The highlight returns to the top of the new list.
    /// Albums and artists are then also searched for on their own, once for each query. Returns
    /// that search if it has to be asked now.
    fn set_filter(&mut self, filter: ResultFilter) -> Option<Source> {
        if self.filter != filter {
            self.filter = filter;
            self.selected = None;
            self.steered = false;
            self.restore_offset = None;
        }
        if self.music.progress() == Progress::Idle {
            return None;
        }
        match filter {
            ResultFilter::Albums if self.albums.progress() == Progress::Idle => {
                self.albums = RemoteSearch::Pending;
                Some(Source::Albums)
            }
            ResultFilter::Artists if self.artists.progress() == Progress::Idle => {
                self.artists = RemoteSearch::Pending;
                Some(Source::Artists)
            }
            _ => None,
        }
    }

    /// How far the music and the video search behind a filter have come. One it does not use
    /// reads as idle.
    fn progress(&self, filter: ResultFilter) -> (Progress, Progress) {
        let music = self.music.progress();
        match filter {
            ResultFilter::All => (music, self.videos.progress()),
            ResultFilter::Songs | ResultFilter::Playlists => (music, Progress::Idle),
            ResultFilter::Albums => (music.with(self.albums.progress()), Progress::Idle),
            ResultFilter::Artists => (music.with(self.artists.progress()), Progress::Idle),
            ResultFilter::Videos => (Progress::Idle, self.videos.progress()),
            ResultFilter::Commands => (Progress::Idle, Progress::Idle),
        }
    }

    fn is_searching(&self, filter: ResultFilter) -> bool {
        matches!(
            self.progress(filter),
            (Progress::Pending, _) | (_, Progress::Pending)
        )
    }
}

/// The search page as the listener left it, or as a name opens it.
pub(crate) struct ShownSearch {
    query: String,
    search: PaletteSearch,
}

impl ShownSearch {
    pub(crate) fn mark_liked(&mut self, id: &str, liked: bool) {
        self.search.mark_liked(id, liked);
    }

    pub(crate) fn for_name(query: &str, filter: ResultFilter) -> Self {
        Self {
            query: query.trim().to_owned(),
            search: PaletteSearch {
                filter,
                resume: Some(Resume::Query),
                ..Default::default()
            },
        }
    }

    /// Takes the search out of the store. The store is left with an empty one.
    pub(crate) fn take(store: &mut AppStore) -> Self {
        let empty = PaletteSearch {
            generation: store.palette_search.generation + 1,
            ..Default::default()
        };
        let mut search = std::mem::replace(&mut store.palette_search, empty);
        search.resume = Some(Resume::Results);
        search.shown = None;
        Self {
            query: store.palette_query.clone(),
            search,
        }
    }

    pub(crate) fn put(self, store: &mut AppStore) {
        let generation = store.palette_search.generation + 1;
        store.palette_query = self.query;
        store.palette_search = PaletteSearch {
            generation,
            jobs: None,
            ..self.search
        };
    }
}

/// Dropping a task cancels it.
#[derive(Default)]
struct SearchJob {
    tasks: [Option<gpui::Task<()>>; 4],
}

fn is_current_search(store: &AppStore, generation: u64) -> bool {
    let search = &store.palette_search;
    search.generation == generation && SearchScope::active(store) == search.scope
}

fn apply_search_response(store: &mut AppStore, generation: u64, response: SearchResponse) -> bool {
    if !is_current_search(store, generation) {
        return false;
    }
    store.palette_search.apply(response)
}

fn start_search(
    store: &mut AppStore,
    jobs: &Entity<SearchJob>,
    scope: SearchScope,
    cx: &mut Context<UltraFastApp>,
) {
    let query = &store.palette_query;
    let search_remote = !query.is_empty() && links::classify(query).is_keywords();
    store.palette_search.begin(scope, search_remote);
    jobs.update(cx, |jobs, _| *jobs = SearchJob::default());
    ask_pending(store, jobs, Duration::from_millis(180), cx);
}

fn ask_pending(
    store: &AppStore,
    jobs: &Entity<SearchJob>,
    delay: Duration,
    cx: &mut Context<UltraFastApp>,
) {
    let sources = store.palette_search.pending();
    let tasks = sources
        .into_iter()
        .map(|source| (source, ask(store, source, delay, cx)))
        .collect::<Vec<_>>();
    jobs.update(cx, |jobs, _| {
        for (source, task) in tasks {
            jobs.tasks[source as usize] = Some(task);
        }
    });
}

fn ask(
    store: &AppStore,
    source: Source,
    delay: Duration,
    cx: &mut Context<UltraFastApp>,
) -> gpui::Task<()> {
    let query = store.palette_query.clone();
    let generation = store.palette_search.generation;
    let hide_shorts = store.config.hide_shorts;
    let runtime = store.runtime.clone();
    let backend = store.server_state.backend.clone();
    let timer = cx.background_executor().timer(delay);
    cx.spawn(async move |view, cx| {
        timer.await;
        if !view
            .update(cx, |app, _| is_current_search(&app.store, generation))
            .unwrap_or(false)
        {
            return;
        }

        let mut provider = JoinSet::new();
        provider.spawn_on(source.ask(backend, query, hide_shorts), &runtime);
        let Some(result) = provider.join_next().await else {
            return;
        };
        let response =
            result.unwrap_or_else(|error| source.failed(BackendError::internal(error.to_string())));
        let _ = view.update(cx, |app, cx| {
            if apply_search_response(&mut app.store, generation, response) {
                cx.notify();
            }
        });
    })
}

/// Lists under another chip.
fn choose_filter(app: &mut UltraFastApp, filter: ResultFilter, cx: &mut Context<UltraFastApp>) {
    let search = &mut app.store.palette_search;
    if let Some(jobs) = search.jobs.as_ref().and_then(WeakEntity::upgrade)
        && let Some(source) = search.set_filter(filter)
    {
        let task = ask(&app.store, source, Duration::ZERO, cx);
        jobs.update(cx, |jobs, _| jobs.tasks[source as usize] = Some(task));
    }
    cx.notify();
}

fn input(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Entity<InputState> {
    if let Some(input) = &app.store.palette_input {
        return input.clone();
    }
    let placeholder = app.store.tr(Text::SearchOrPaste);
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    cx.subscribe_in(&input, window, |app, input, event, window, cx| {
        let state = input.read(cx);
        if state.is_composing() {
            return;
        }
        match event {
            InputEvent::Change => {
                let query = state.value().trim().to_owned();
                if query == app.store.palette_query {
                    return;
                }
                app.store.palette_query = query;
                if let Some(scope) = SearchScope::active(&app.store)
                    && app.store.palette_search.scope == Some(scope)
                    && let Some(jobs) = app
                        .store
                        .palette_search
                        .jobs
                        .as_ref()
                        .and_then(WeakEntity::upgrade)
                {
                    start_search(&mut app.store, &jobs, scope, cx);
                } else {
                    let search = &mut app.store.palette_search;
                    *search = PaletteSearch {
                        generation: search.generation + 1,
                        ..Default::default()
                    };
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if let Some(action) = submitted_action(&app.store, state.value().as_ref()) {
                    execute(app, action, window, cx);
                }
            }
            _ => {}
        }
    })
    .detach();
    app.store.palette_input = Some(input.clone());
    input
}

fn plan_local_load(store: &AppStore) -> rows::LocalLoadPlan {
    store
        .playlist_search_keys
        .begin_local_load(!store.liked.is_empty() && !store.playlists.is_empty())
}

fn load_local(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let plan = plan_local_load(&app.store);
    if plan.is_empty() {
        return;
    }
    app.run_backend_with_err(
        move |backend| async move {
            let library_fut = async {
                if plan.library {
                    Some(tokio::join!(backend.list_liked(), backend.list_playlists()))
                } else {
                    None
                }
            };
            let history_fut = async {
                if plan.history {
                    Some(backend.history().await)
                } else {
                    None
                }
            };
            Ok(tokio::join!(library_fut, history_fut))
        },
        move |app, (library, history), _| {
            let library_ok = match library {
                Some((liked, playlists)) => {
                    let ok = liked.is_ok() && playlists.is_ok();
                    if let Ok(liked) = liked {
                        app.store.liked = liked;
                    }
                    if let Ok(playlists) = playlists {
                        app.store.playlists = playlists;
                    }
                    ok
                }
                None => false,
            };
            if let Some(Ok(history)) = history {
                app.store.history = history;
            }
            let populated = !app.store.liked.is_empty() && !app.store.playlists.is_empty();
            app.store
                .playlist_search_keys
                .finish_local_load(plan, library_ok || populated);
        },
        move |app, _| {
            app.store
                .playlist_search_keys
                .finish_local_load(plan, false);
        },
        cx,
    );
}

fn keyword_status(store: &AppStore, filter: ResultFilter, empty: bool) -> Option<&'static str> {
    use Progress::{Failed, Pending};
    let status = match store.palette_search.progress(filter) {
        (Pending, Pending) => store.t("Searching…", "検索中…"),
        (Pending, _) => store.t("Searching music…", "音楽を検索中…"),
        (_, Pending) => store.t("Searching YouTube…", "YouTube を検索中…"),
        (Failed, Failed) => store.t("Search is unavailable", "現在検索できません"),
        (Failed, _) => store.t("Music search is unavailable", "現在音楽を検索できません"),
        (_, Failed) => store.t(
            "YouTube search is unavailable",
            "現在 YouTube を検索できません",
        ),
        _ if empty => filter.empty_message(store),
        _ => return None,
    };
    Some(status)
}

/// Whether the best match is still on its way. Its place at the top is kept free, so the rows
/// under it stay where they are when it arrives.
fn top_awaited(store: &AppStore) -> bool {
    store.axis == AppAxis::Music
        && store.palette_search.music.progress() == Progress::Pending
        && filter_for(store, &links::classify(&store.palette_query)) == Some(ResultFilter::All)
}

/// Rows above the place of the best match.
fn rows_above_top(rows: &[ResultRow]) -> usize {
    rows.iter()
        .take_while(|row| matches!(row.section, Section::Quick | Section::Mine))
        .count()
}

/// Every section starts with its title, and the place kept for the best match is a child too.
fn scroll_to_row(scroll: &ScrollHandle, rows: &[ResultRow], index: usize, top_awaited: bool) {
    let sections = rows[..=index]
        .chunk_by(|a, b| a.section == b.section)
        .count();
    let kept = usize::from(top_awaited && index >= rows_above_top(rows));
    scroll.scroll_to_item(index + sections + kept);
}

fn status_for_query(store: &AppStore, query: &LinkQuery, empty: bool) -> Option<&'static str> {
    match query {
        LinkQuery::Unsupported(kind) => Some(unsupported_message(store, *kind)),
        LinkQuery::Keywords => {
            keyword_status(store, filter_for(store, query).unwrap_or_default(), empty)
        }
        _ => None,
    }
}

fn results(
    app: &mut UltraFastApp,
    scroll: &ScrollHandle,
    active: bool,
    query: &LinkQuery,
    rows: Vec<ResultRow>,
    has_more: bool,
    scale: f32,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let awaited = top_awaited(&app.store);
    let matched = steered_index(&app.store, &rows);
    let selected = highlighted(&app.store, &rows);
    if active {
        let search = &mut app.store.palette_search;
        search.shown = selected.map(|index| rows[index].action.clone());
        if let Some(offset) = search.restore_offset {
            if search.pending().is_empty() {
                scroll.set_offset(offset);
                search.restore_offset = None;
                search.selected = selected.map(|index| (rows[index].action.clone(), index));
            }
        } else if let (Some(index), Some((_, previous))) = (matched, search.selected.as_mut()) {
            if index != *previous {
                scroll_to_row(scroll, &rows, index, awaited);
                *previous = index;
            }
        } else {
            // Where the listener reads while more arrives stays in view.
            let starts = search.selected.is_none() || search.steered;
            if selected.is_some() && starts {
                scroll.scroll_to_item(0);
            }
            search.steered = false;
            search.selected = selected.map(|index| (rows[index].action.clone(), index));
        }
    }
    let status = status_for_query(&app.store, query, rows.is_empty());
    let style = result::Style {
        generation: app.store.palette_search.generation,
        active,
        scale,
    };
    let muted = cx.theme().muted_foreground;
    let heading = |section: Section| {
        div()
            .px_3()
            .pt_3()
            .pb_1()
            .text_xs()
            .text_color(muted)
            .child(section.title(&app.store))
    };
    let mut body = div()
        .id("command-results")
        .track_scroll(scroll)
        .size_full()
        .overflow_y_scroll()
        .p_2()
        .when(app.store.palette_open && active, |body| body.pr_4());
    let kept_place = awaited.then(|| rows_above_top(&rows));
    let count = rows.len();
    let mut section = None;
    for (index, row) in rows.into_iter().enumerate() {
        if kept_place == Some(index) {
            body = body.child(result::awaited_top(app, heading(Section::Top)));
        }
        if section != Some(row.section) {
            section = Some(row.section);
            body = body.child(heading(row.section));
        }
        body = body.child(result::row(app, row, Some(index) == selected, style, cx));
    }
    if kept_place == Some(count) {
        body = body.child(result::awaited_top(app, heading(Section::Top)));
    }
    let body = body.when_some(status, |body, status| {
        body.child(div().p_4().text_sm().text_color(muted).child(status))
    });
    let surface = super::settings::panel_surface(app, cx);
    let mut clear = surface;
    clear.a = 0.0;
    let more = has_more
        && (scroll.max_offset().y <= px(0.0)
            || scroll.max_offset().y + scroll.offset().y > px(1.0));
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(body)
        .when(more, |frame| {
            frame.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(space::XL))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(clear, 0.0),
                        linear_color_stop(surface, 1.0),
                    )),
            )
        })
        .when(app.store.palette_open && active, |frame| {
            frame.child(Scrollbar::vertical(scroll).mode(ScrollbarMode::Always))
        })
}

/// A key the search view answers while the caret stays in the search box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchKey {
    Select(SelectionStep),
    Filter { forward: bool },
}

impl SearchKey {
    /// Plain Up and Down move the highlight, and Ctrl+Tab steps through the filter chips. Every
    /// other key, plain Tab included, stays with the search box and the focus order.
    fn of(keystroke: &gpui::Keystroke) -> Option<Self> {
        let modifiers = keystroke.modifiers;
        if modifiers.alt || modifiers.platform {
            return None;
        }
        match (keystroke.key.as_str(), modifiers.control, modifiers.shift) {
            ("down", false, false) => Some(Self::Select(SelectionStep::Down)),
            ("up", false, false) => Some(Self::Select(SelectionStep::Up)),
            ("tab", true, back) => Some(Self::Filter { forward: !back }),
            _ => None,
        }
    }
}

/// Starts the search of a box that has just come on screen, or takes up the one a page had.
fn open_search(
    app: &mut UltraFastApp,
    jobs: &Entity<SearchJob>,
    scope: SearchScope,
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let search = &mut app.store.palette_search;
    let reopened = search
        .jobs
        .as_ref()
        .is_none_or(|job| job.entity_id() != jobs.entity_id());
    let resume = search.resume.take();
    if !reopened && resume.is_none() && search.scope == Some(scope) {
        return;
    }
    if let Some(previous) = search.jobs.replace(jobs.downgrade()) {
        let _ = previous.update(cx, |job, _| *job = SearchJob::default());
    }
    if resume.is_some() {
        let query = app.store.palette_query.clone();
        input.update(cx, |input, cx| input.set_value(query, window, cx));
    }
    let search = &mut app.store.palette_search;
    let same_sources = search.scope.is_some_and(|left| {
        SearchScope {
            surface: scope.surface,
            ..left
        } == scope
    });
    if resume == Some(Resume::Results) && same_sources {
        search.scope = Some(scope);
        ask_pending(&app.store, jobs, Duration::ZERO, cx);
        return;
    }
    let restoring = resume == Some(Resume::Results) || (!reopened && search.scope.is_some());
    let selected = restoring.then(|| search.selected.clone()).flatten();
    let offset = restoring.then(|| {
        if scope.surface == SearchSurface::Inline {
            navigation::page_scroll(app).offset()
        } else {
            app.store.palette_search.overlay_scroll.offset()
        }
    });
    if reopened && resume.is_none() {
        app.store.palette_search.filter = ResultFilter::All;
    }
    start_search(&mut app.store, jobs, scope, cx);
    let search = &mut app.store.palette_search;
    search.steered = selected.is_some();
    search.selected = selected;
    search.restore_offset = offset;
}

fn search_view(
    app: &mut UltraFastApp,
    input: &Entity<InputState>,
    inline: bool,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> SearchView {
    let show_input = !inline || !app.store.palette_open;
    if show_input && let Some(scope) = SearchScope::active(&app.store) {
        let key = if inline {
            "inline-search-job"
        } else {
            "palette-search-job"
        };
        let jobs = window.use_keyed_state(key, cx, |_, _| SearchJob::default());
        open_search(app, &jobs, scope, input, window, cx);
    }
    let query = links::classify(&app.store.palette_query);
    let Listing { rows, chips } = Listing::for_query(&app.store, query.clone());
    let key_input = input.clone();
    let border = cx.theme().border;
    let palette = app.active_palette();
    let glass = glass_mode(app).filter(|_| inline);
    let scroll = if inline {
        navigation::page_scroll(app)
    } else {
        app.store.palette_search.overlay_scroll()
    };
    let keyboard_scroll = scroll.clone();
    let scale = window.scale_factor();
    let awaited = top_awaited(&app.store);
    let status = status_for_query(&app.store, &query, rows.is_empty()).is_some();
    let desired = panel_height(&rows, &chips, awaited, status, f32::INFINITY);
    let height = panel_height(
        &rows,
        &chips,
        awaited,
        status,
        Bars::around(&app.store, window.viewport_size()).room(window.viewport_size().height.into()),
    );
    let has_more = desired > height + 0.01;
    let view = div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .when(glass.is_some(), |view| view.p_4().gap_3())
        .on_key_down(cx.listener(move |app, event: &gpui::KeyDownEvent, _, cx| {
            if !show_input || key_input.read(cx).is_composing() {
                return;
            }
            let Some(key) = SearchKey::of(&event.keystroke) else {
                return;
            };
            let Listing { rows, chips } = Listing::of(&app.store);
            match key {
                SearchKey::Select(step) => {
                    let awaited = top_awaited(&app.store);
                    let search = &mut app.store.palette_search;
                    let selected = selected_index(&rows, search.selected_action());
                    let Some(next) = step_selection(selected, rows.len(), step) else {
                        return;
                    };
                    search.steer_to(rows[next].action.clone(), next);
                    if next == 0 {
                        keyboard_scroll.scroll_to_item(0);
                    } else {
                        scroll_to_row(&keyboard_scroll, &rows, next, awaited);
                    }
                }
                SearchKey::Filter { forward } => {
                    let Some(next) = filter::neighbor(&chips, forward) else {
                        return;
                    };
                    choose_filter(app, next, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .when(show_input, |view| {
            view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py(px(space::M))
                    .pl(px(if inline { space::M } else { space::S }))
                    .pr(px(space::M))
                    .map(|header| match glass {
                        Some(mode) => glass_plate(header, mode, &palette, Surface::Chrome)
                            .rounded_xl()
                            .border_1()
                            .shadow(glass_bevel(mode).to_vec()),
                        None => header.border_b_1().border_color(if inline {
                            border
                        } else {
                            cx.theme().primary.opacity(0.55)
                        }),
                    })
                    .child(
                        div().flex_1().child(
                            Input::new(input)
                                .large()
                                .prefix(icon(IconName::Search))
                                .cleanable(true)
                                // In the panel it is the only field and has the caret.
                                .appearance(inline)
                                .aria_label(app.store.tr(Text::SearchOrPaste)),
                        ),
                    )
                    .when(!inline, |header| {
                        header.child(
                            Button::new("command-close")
                                .ghost()
                                .small()
                                .label("Esc")
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(ControlAction::CloseOverlay, window, cx)
                                })),
                        )
                    }),
            )
        })
        .when(show_input && !chips.is_empty(), |view| {
            view.child(filter::bar(app, &chips, cx))
        })
        .child(match glass {
            Some(mode) => {
                let frame = div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .rounded_xl()
                    .border_1();
                glass_plate(frame, mode, &palette, Surface::Overlay)
                    .overflow_hidden()
                    .child(results(
                        app, &scroll, show_input, &query, rows, has_more, scale, cx,
                    ))
                    .into_any_element()
            }
            None => results(app, &scroll, show_input, &query, rows, has_more, scale, cx)
                .into_any_element(),
        });
    SearchView { view, height }
}

fn push_result(
    used: &mut f32,
    previous: &mut Option<Section>,
    next: Section,
    height: f32,
    room: f32,
) -> bool {
    let title = if *previous == Some(next) {
        0.0
    } else {
        SECTION_HEIGHT
    };
    if *used + title + height > room + 0.01 {
        return false;
    }
    *used += title + height;
    *previous = Some(next);
    true
}

fn results_height(rows: &[ResultRow], awaited: bool, status: bool, room: f32) -> f32 {
    let kept = awaited.then(|| rows_above_top(rows));
    let mut used = RESULTS_PADDING;
    let mut section = None;
    for index in 0..=rows.len() {
        if kept == Some(index)
            && !push_result(&mut used, &mut section, Section::Top, result::TOP_ROW, room)
        {
            break;
        }
        let Some(row) = rows.get(index) else {
            break;
        };
        let height = if row.section == Section::Top {
            result::TOP_ROW
        } else {
            SLIM_ROW
        };
        if !push_result(&mut used, &mut section, row.section, height, room) {
            break;
        }
    }
    if status && used + STATUS_HEIGHT <= room + 0.01 {
        used += STATUS_HEIGHT;
    }
    used
}

fn panel_height(
    rows: &[ResultRow],
    chips: &[filter::Chip],
    awaited: bool,
    status: bool,
    available: f32,
) -> f32 {
    let fixed = SEARCH_HEADER
        + if chips.is_empty() {
            0.0
        } else {
            filter::FILTER_HEIGHT
        };
    let room = available.max(fixed + RESULTS_PADDING) - fixed;
    fixed + results_height(rows, awaited, status, room)
}

struct SearchView {
    view: Div,
    height: f32,
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = input(app, window, cx);
    let opener = window.use_keyed_state("command-palette-open", cx, |window, cx| {
        let input = input.clone();
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                // The last search is still there, and typing starts a new one.
                input.select_all(window, cx);
            });
        });
        false
    });
    if !*opener.read(cx) {
        opener.update(cx, |opened, _| *opened = true);
        load_local(app, cx);
    }
    let mut surface = super::settings::panel_surface(app, cx);
    surface.a = 1.0;
    let border = cx.theme().border;
    let palette = app.active_palette();
    let glass = glass_mode(app);
    let viewport = window.viewport_size();
    let width = if viewport.width >= px(1400.) {
        740.
    } else {
        680.
    };
    let search = search_view(app, &input, false, window, cx);
    let bars = Bars::around(&app.store, viewport);
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_start()
        .p(px(space::L))
        .pt(px(bars.top + space::L))
        .pb(px(bars.bottom + space::L))
        .child(super::settings::scrim("command-scrim", cx))
        .child(
            div()
                .occlude()
                .w(px(width))
                .max_w_full()
                .h(px(search.height))
                .max_h_full()
                .min_h_0()
                .rounded_xl()
                .border_1()
                .map(|panel| match glass {
                    Some(mode) => {
                        let mut shadows = vec![cast(gpui::black(), 0.4, 24.0, 60.0, -16.0)];
                        shadows.extend(glass_bevel(mode));
                        let fill = match mode {
                            rytm_core::GlassMode::Dark => 0x171a2c,
                            _ => 0xf8faff,
                        };
                        glass_plate(panel, mode, &palette, Surface::Overlay)
                            .bg(gpui::rgb(fill))
                            .shadow(shadows)
                    }
                    None => panel.border_color(border).bg(surface),
                })
                .overflow_hidden()
                .child(search.view),
        )
}

pub fn render_inline_search(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = input(app, window, cx);
    let local = window.use_keyed_state("inline-search-open", cx, |_, _| false);
    if !*local.read(cx) {
        local.update(cx, |opened, _| *opened = true);
        load_local(app, cx);
    }
    div()
        .id(ElementId::Name("inline-search".into()))
        .size_full()
        .child(search_view(app, &input, true, window, cx).view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Overlay;
    use rytm_core::{MusicShelfPlaylist, Playlist, WaveformSectionKind};

    pub(super) fn draw_highlight(store: &mut AppStore) {
        let rows = rows_for_store(store);
        let chosen = highlighted(store, &rows);
        store.palette_search.shown = chosen.map(|index| rows[index].action.clone());
        store.palette_search.selected = chosen.map(|index| (rows[index].action.clone(), index));
    }

    pub(super) fn search_status(store: &AppStore, empty: bool) -> Option<&'static str> {
        status_for_query(store, &links::classify(&store.palette_query), empty)
    }

    fn song_row(index: usize) -> ResultRow {
        ResultRow {
            section: Section::Songs,
            title: format!("Song {index}"),
            detail: String::new(),
            icon: IconName::Music,
            picture: None,
            duration_ms: 0,
            song: None,
            action: Action::Track(index.to_string()),
        }
    }

    #[test]
    fn the_panel_grows_with_whole_rows_and_stops_inside_the_window() {
        let chips = [filter::Chip {
            filter: ResultFilter::All,
            count: Some(0),
            active: true,
        }];
        assert_eq!(panel_height(&[], &chips, false, true, 668.), 176.);
        let rows = (0..6).map(song_row).collect::<Vec<_>>();
        assert_eq!(panel_height(&rows[..2], &[], false, false, 848.), 208.);
        assert_eq!(panel_height(&rows, &[], false, false, 848.), 400.);
        assert_eq!(panel_height(&rows, &[], false, false, 248.), 208.);
        let mut top = song_row(0);
        top.section = Section::Top;
        assert_eq!(panel_height(&[top], &[], false, false, 848.), 200.);

        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = false;
        store.palette_query = "https://youtu.be/AbCd0123-_Z?t=23".into();
        let one = Listing::of(&store);
        assert_eq!(
            panel_height(&one.rows, &one.chips, false, false, 668.),
            160.
        );
        store.config.youtube_axis_enabled = true;
        let two = Listing::of(&store);
        assert_eq!(
            panel_height(&two.rows, &two.chips, false, false, 668.),
            208.
        );
    }

    fn link_titles(store: &AppStore) -> Vec<String> {
        rows_for_store(store)
            .into_iter()
            .map(|row| row.title)
            .collect()
    }

    fn link_requests(store: &AppStore) -> Vec<PlayRequest> {
        rows_for_store(store)
            .into_iter()
            .map(|row| match row.action {
                Action::Link(video, axis) => video.request(axis),
                _ => panic!("a link query must only produce link rows"),
            })
            .collect()
    }

    #[test]
    fn video_links_offer_video_and_music_with_the_original_use_first() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;

        store.palette_query = "https://youtu.be/dQw4w9WgXcQ?si=TRACK&t=83".into();
        store.locale = Locale::En;
        assert_eq!(
            link_titles(&store),
            ["Play as video · 1:23", "Play as music · 1:23"]
        );
        store.locale = Locale::Ja;
        assert_eq!(
            link_titles(&store),
            ["動画で再生 · 1:23", "音楽で再生 · 1:23"]
        );

        store.palette_query = "https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s".into();
        assert_eq!(
            link_titles(&store),
            ["音楽で再生 · 1:02:03", "動画で再生 · 1:02:03"]
        );

        store.palette_query = "https://www.youtube.com/shorts/dQw4w9WgXcQ".into();
        assert_eq!(link_titles(&store), ["動画で再生", "音楽で再生"]);
    }

    #[test]
    fn music_is_the_only_choice_while_video_playback_is_off() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = false;
        for query in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=83",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=83",
            "https://www.youtube.com/embed/dQw4w9WgXcQ?start=83",
        ] {
            store.palette_query = query.into();
            assert_eq!(link_titles(&store), ["Play as music · 1:23"], "{query}");
            let requests = link_requests(&store);
            assert_eq!(requests[0].axis, Some(AppAxis::Music), "{query}");
            assert_eq!(requests[0].video_id.as_deref(), Some("dQw4w9WgXcQ"));
            assert_eq!(requests[0].position_ms, Some(83_000));
        }
    }

    #[test]
    fn each_choice_requests_the_bare_id_and_start_time_without_tracking_parameters() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        store.palette_query =
            "  HTTPS://YOUTU.BE/AbC-dEf_123?si=SECRET&utm_source=share&t=1m23s  ".into();
        let requests = link_requests(&store);
        let axes: Vec<_> = requests.iter().map(|request| request.axis).collect();
        assert_eq!(axes, [Some(AppAxis::YouTube), Some(AppAxis::Music)]);
        for request in &requests {
            assert_eq!(request.video_id.as_deref(), Some("AbC-dEf_123"));
            assert_eq!(request.position_ms, Some(83_000));
            assert!(request.track.is_none() && request.video.is_none());
        }
    }

    #[test]
    fn playlist_links_without_a_video_open_the_existing_playlist_flow() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        for enabled in [true, false] {
            store.config.youtube_axis_enabled = enabled;
            store.palette_query =
                "https://music.youtube.com/playlist?list=PL1234567890abcdef&si=abc".into();
            let rows = rows_for_store(&store);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].title, "Play playlist");
            assert!(matches!(
                &rows[0].action,
                Action::CloudPlaylist(id) if id == "PL1234567890abcdef"
            ));
        }
    }

    #[test]
    fn unsupported_links_get_a_friendly_message_in_both_languages_and_no_rows() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        let mut seen = std::collections::HashSet::new();
        for query in [
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "file:///etc/passwd",
            "https://www.youtube.com/@someone",
            "https://www.youtube.com/watch?v=short",
        ] {
            store.palette_query = query.into();
            assert!(rows_for_store(&store).is_empty(), "{query}");
            store.locale = Locale::En;
            let english = search_status(&store, true).unwrap();
            store.locale = Locale::Ja;
            let japanese = search_status(&store, true).unwrap();
            assert_ne!(english, japanese, "{query}");
            assert!(!japanese.is_ascii(), "{query}");
            assert_ne!(english, "No matches", "{query}");
            seen.insert(english);
        }
        assert_eq!(
            seen.len(),
            2,
            "unrelated and empty links explain themselves"
        );
    }

    #[test]
    fn keywords_are_not_mistaken_for_links() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;
        for query in ["dQw4w9WgXcQ", "youtube.com", "lofi hip hop", "theme"] {
            store.palette_query = query.into();
            assert!(links::classify(query).is_keywords(), "{query}");
            assert!(
                !rows_for_store(&store)
                    .iter()
                    .any(|row| matches!(row.action, Action::Link(..))),
                "{query}"
            );
            assert_ne!(
                search_status(&store, true),
                Some(unsupported_message(&store, Unsupported::Unrelated)),
                "{query}"
            );
        }
        store.palette_query = "theme".into();
        assert!(
            rows_for_store(&store)
                .iter()
                .any(|row| matches!(row.action, Action::Theme(_)))
        );
    }

    #[test]
    fn the_youtube_search_field_plays_official_links_as_video_and_searches_keywords() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;

        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&si=abc&t=83",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ#t=1m23s",
            "https://youtu.be/dQw4w9WgXcQ?t=83",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ?t=83",
            "https://www.youtube.com/embed/dQw4w9WgXcQ?start=83",
        ] {
            let VideoFieldAction::Play(video, axis) = video_field_action(&store, link) else {
                panic!("{link} should start playback");
            };
            let request = video.request(axis);
            assert_eq!(request.axis, Some(AppAxis::YouTube), "{link}");
            assert_eq!(request.video_id.as_deref(), Some("dQw4w9WgXcQ"), "{link}");
            assert_eq!(request.position_ms, Some(83_000), "{link}");
        }

        store.config.youtube_axis_enabled = false;
        let VideoFieldAction::Play(_, axis) =
            video_field_action(&store, "https://youtu.be/dQw4w9WgXcQ?t=83")
        else {
            panic!("a link still plays while video is off");
        };
        assert_eq!(axis, AppAxis::Music);

        assert!(matches!(
            video_field_action(&store, "https://www.youtube.com/playlist?list=PL1234567890abcdef"),
            VideoFieldAction::Playlist(id) if id == "PL1234567890abcdef"
        ));
        for link in [
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/",
        ] {
            assert!(
                matches!(
                    video_field_action(&store, link),
                    VideoFieldAction::Notice(_)
                ),
                "{link}"
            );
        }
        for keywords in ["", "lofi hip hop", "dQw4w9WgXcQ"] {
            assert!(
                matches!(
                    video_field_action(&store, keywords),
                    VideoFieldAction::Search
                ),
                "{keywords:?}"
            );
        }
    }

    #[test]
    fn enter_waits_for_a_drawn_result_and_rejects_stale_input() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "Open EQ".into();
        let scope = SearchScope::active(&store).unwrap();
        store.palette_search.begin(scope, true);
        assert_eq!(submitted_action(&store, " Open EQ "), None);
        draw_highlight(&mut store);
        assert!(matches!(
            submitted_action(&store, " Open EQ "),
            Some(Action::Control(ControlAction::Music(MusicView::Eq)))
        ));
        assert!(submitted_action(&store, "Open Library").is_none());
        store.palette_query = "https://youtu.be/AbCd0123-_Z?t=90".into();
        store.palette_search.begin(scope, false);
        assert_eq!(submitted_action(&store, &store.palette_query), None);
        draw_highlight(&mut store);
        assert!(matches!(
            submitted_action(&store, &store.palette_query),
            Some(Action::Link(_, AppAxis::YouTube))
        ));
        store.config.youtube_axis_enabled = false;
        assert!(submitted_action(&store, &store.palette_query).is_none());
        store.palette_open = false;
        store.music_view = MusicView::Home;
        assert!(submitted_action(&store, &store.palette_query).is_none());
    }

    #[test]
    fn result_keys_follow_the_album_when_another_provider_inserts_a_row() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.palette_query = "test123".into();
        store.palette_search.set_filter(ResultFilter::Albums);
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        let album = |id: &str| AlbumCard {
            id: id.into(),
            ..Default::default()
        };
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::Albums(Ok(vec![album("a")]))
        ));
        let a = rows_for_store(&store)[0].action.element_id();
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::music(Ok(MusicSearchResults {
                albums: vec![album("b")],
                ..Default::default()
            })),
        ));
        let rows = rows_for_store(&store);
        assert_ne!(rows[0].action.element_id(), a);
        assert_eq!(rows[1].action.element_id(), a);
    }

    #[test]
    fn album_and_artist_results_settle_after_switching_chips_twice() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        let album = store
            .palette_search
            .set_filter(ResultFilter::Albums)
            .unwrap();
        let artist = store
            .palette_search
            .set_filter(ResultFilter::Artists)
            .unwrap();
        assert_eq!(store.palette_search.set_filter(ResultFilter::Albums), None);
        let mut jobs = SearchJob::default();
        jobs.tasks[album as usize] = Some(gpui::Task::ready(()));
        jobs.tasks[artist as usize] = Some(gpui::Task::ready(()));
        assert!(jobs.tasks[album as usize].is_some() && jobs.tasks[artist as usize].is_some());
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::Albums(Ok(vec![AlbumCard {
                id: "album".into(),
                ..Default::default()
            }]))
        ));
        assert_eq!(
            rows_for_store(&store)[0].action,
            Action::Album("album".into())
        );
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::Artists(Ok(vec![ArtistCard {
                id: "artist".into(),
                ..Default::default()
            }]))
        ));
        assert_eq!(store.palette_search.set_filter(ResultFilter::Artists), None);
        assert_eq!(
            rows_for_store(&store)[0].action,
            Action::Artist("artist".into())
        );
    }

    #[test]
    fn an_answer_from_before_sign_out_does_not_fill_the_current_search() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        store.apply_auth_change(Default::default());
        assert!(!apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
    }

    #[test]
    fn enter_ignores_a_highlight_that_disappeared_before_repaint() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        store.palette_search.shown = Some(Action::Track("gone".into()));
        assert_eq!(submitted_action(&store, "test123"), None);
    }

    #[test]
    fn selection_stays_with_the_item_when_rows_shift() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);

        assert!(apply_search_response(
            &mut store,
            generation,
            video_response()
        ));
        let visible = rows_for_store(&store);
        assert_eq!(visible.len(), 1);
        assert!(matches!(visible[0].action, Action::Video(_)));
        draw_highlight(&mut store);

        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        let expanded = rows_for_store(&store);
        assert_eq!(expanded.len(), 2);
        assert!(matches!(expanded[0].action, Action::Track(_)));
        assert!(matches!(
            submitted_action(&store, "test123"),
            Some(Action::Video(_))
        ));
        let index = selected_index(&expanded, store.palette_search.selected_action());
        assert_eq!(index, Some(1));
        assert_eq!(
            step_selection(index, expanded.len(), SelectionStep::Up),
            Some(0)
        );
        assert_eq!(
            step_selection(index, expanded.len(), SelectionStep::Down),
            Some(1)
        );
        assert_eq!(
            selected_index(&expanded[..1], store.palette_search.selected_action()),
            None
        );
        assert_eq!(step_selection(None, 1, SelectionStep::Down), Some(0));
        assert_eq!(step_selection(None, 0, SelectionStep::Up), None);
    }

    pub(super) fn test_store() -> (tokio::runtime::Runtime, AppStore) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let backend = std::sync::Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let state = std::sync::Arc::new(rytm_server::ServerState::new(backend, "tok"));
        let cfg = crate::GpuiDesktopConfig {
            runtime: rt.handle().clone(),
            server_state: state,
            data_dir: std::env::temp_dir(),
            local_base_url: "http://127.0.0.1:0".into(),
            initial_axis: AppAxis::Music,
            initial_config: rytm_core::AppConfig::default(),
            initial_mini: false,
            no_tray: true,
            on_open_auth: std::sync::Arc::new(|_| {}),
            on_window_action: std::sync::Arc::new(|_| {}),
            on_drop_files: std::sync::Arc::new(|_| {}),
            stop_playback: std::sync::Arc::new(|| {}),
        };
        let store = AppStore::new(&cfg);
        (rt, store)
    }

    pub(super) fn music_response() -> SearchResponse {
        SearchResponse::music(Ok(MusicSearchResults {
            tracks: vec![Track {
                id: "song".into(),
                title: "A song".into(),
                ..Default::default()
            }],
            ..Default::default()
        }))
    }

    pub(super) fn video_response() -> SearchResponse {
        SearchResponse::Videos(Ok(vec![VideoItem {
            id: "video".into(),
            title: "A video".into(),
            channel: String::new(),
            channel_id: None,
            channel_avatar: None,
            duration_ms: 0,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        }]))
    }

    #[test]
    fn reopening_a_link_in_search_reuses_the_current_video_and_reveals_cinema() {
        let (_rt, mut store) = test_store();
        let SearchResponse::Videos(Ok(mut items)) = video_response() else {
            unreachable!()
        };
        let mut video = items.pop().unwrap();
        video.id = "aBcDef-1234".into();
        store.playback.current_video = Some(video.clone());
        for (axis, target) in [
            (AppAxis::Music, YtView::Search),
            (AppAxis::YouTube, YtView::Cinema),
        ] {
            store.yt_view = YtView::Search;
            let LinkQuery::Video(link) = links::classify("https://youtu.be/aBcDef-1234?t=0") else {
                panic!()
            };
            let request = prepare_link(&mut store, link.request(axis));
            assert_eq!(store.yt_view, target);
            assert_eq!(request.position_ms, Some(0));
            if axis == AppAxis::YouTube {
                assert_eq!(request.video.as_ref(), Some(&video));
                assert!(request.video_id.is_none());
            } else {
                assert!(request.video.is_none());
                assert_eq!(request.video_id.as_deref(), Some(video.id.as_str()));
            }
        }
    }

    #[test]
    fn filters_use_live_results_without_waiting_for_the_other_provider() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        store.axis = AppAxis::YouTube;
        let scope = SearchScope::active(&store).unwrap();
        store.palette_search.begin(scope, true);
        store.palette_search.set_filter(ResultFilter::Videos);
        store.palette_search.apply(video_response());
        assert_eq!(search_status(&store, false), None);
        store.palette_search.apply(music_response());
        let filtered = rows_for_store(&store);
        assert_eq!(filtered.len(), 1);
        assert!(matches!(filtered[0].action, Action::Video(_)));
        store.palette_search.set_filter(ResultFilter::Songs);
        assert!(matches!(rows_for_store(&store)[0].action, Action::Track(_)));
        store.palette_search.set_filter(ResultFilter::All);
        assert!(matches!(rows_for_store(&store)[0].action, Action::Video(_)));
    }

    #[test]
    fn music_appears_while_video_search_is_pending_and_survives_video_failure() {
        use crate::i18n::Locale;

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.music_view = MusicView::Search;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        assert!(scope.surface == SearchSurface::Inline);
        let generation = store.palette_search.begin(scope, true);
        assert_eq!(search_status(&store, true), Some("Searching…"));

        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        let rows = rows_for_store(&store);
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0].action, Action::Track(_)));
        assert_eq!(search_status(&store, false), Some("Searching YouTube…"));

        let error = SearchResponse::Videos(Err(BackendError::internal("test error")));
        assert!(apply_search_response(&mut store, generation, error));
        assert_eq!(rows_for_store(&store).len(), 1);
        assert_eq!(
            search_status(&store, false),
            Some("YouTube search is unavailable")
        );
        store.locale = Locale::Ja;
        assert_eq!(
            search_status(&store, false),
            Some("現在 YouTube を検索できません")
        );
    }

    #[test]
    fn closed_and_superseded_searches_cannot_publish_with_the_same_query() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = false;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        assert!(scope.hide_shorts.is_none());
        let before_close = store.palette_search.begin(scope, true);
        store.palette_open = false;
        assert!(!apply_search_response(
            &mut store,
            before_close,
            music_response()
        ));

        store.palette_open = true;
        let reopened = store.palette_search.begin(scope, true);
        assert!(!apply_search_response(
            &mut store,
            before_close,
            music_response()
        ));
        assert!(!apply_search_response(
            &mut store,
            reopened,
            video_response()
        ));
        assert!(rows_for_store(&store).is_empty());

        store.palette_query = "other test".into();
        let other = store.palette_search.begin(scope, true);
        store.palette_query = "test123".into();
        let current = store.palette_search.begin(scope, true);
        assert!(!apply_search_response(
            &mut store,
            reopened,
            music_response()
        ));
        assert!(!apply_search_response(&mut store, other, music_response()));
        assert!(apply_search_response(&mut store, current, music_response()));
        assert_eq!(rows_for_store(&store).len(), 1);
    }

    #[test]
    fn successful_empty_search_has_no_failure_message() {
        let (_rt, mut store) = test_store();
        store.locale = crate::i18n::Locale::En;
        store.palette_open = true;
        store.config.youtube_axis_enabled = false;
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::music(Ok(MusicSearchResults::default())),
        ));
        assert_eq!(search_status(&store, true), Some("No matches"));
    }

    /// What YouTube Music answers to an artist's name.
    fn full_response(top: Option<MusicSearchTop>) -> SearchResponse {
        let card = |id: &str| AlbumCard {
            id: id.into(),
            title: id.into(),
            ..Default::default()
        };
        let artist = |id: &str| ArtistCard {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        SearchResponse::music(Ok(MusicSearchResults {
            top,
            tracks: vec![Track {
                id: "song".into(),
                ..Default::default()
            }],
            albums: vec![card("album"), card("other-album")],
            artists: vec![artist("artist"), artist("other-artist")],
            playlists: vec![MusicShelfPlaylist {
                id: "list".into(),
                title: "List".into(),
                subtitle: None,
                thumbnail_url: String::new(),
            }],
            ..Default::default()
        }))
    }

    fn top_artist() -> Option<MusicSearchTop> {
        Some(MusicSearchTop::Artist(ArtistCard {
            id: "artist".into(),
            name: "ヨルシカ".into(),
            subtitle: Some("月間リスナー 300万人".into()),
            ..Default::default()
        }))
    }

    #[test]
    fn a_like_taken_back_is_gone_from_the_search_results_too() {
        let liked = |id: &str| Track {
            id: id.into(),
            is_liked: true,
            ..Default::default()
        };
        let best = Some(MusicSearchTop::Track(Box::new(liked("best"))));
        let (_rt, mut store) = answered(AppAxis::Music, best);
        store.mark_liked("song", true);
        let shown = |store: &AppStore, id: &str| find_track(store, id).unwrap().is_liked;
        assert!(shown(&store, "song") && shown(&store, "best"));
        store.mark_liked("song", false);
        store.mark_liked("best", false);
        assert!(!shown(&store, "song") && !shown(&store, "best"));
    }

    /// Searches for `test123` on `axis` and answers with everything.
    fn answered(axis: AppAxis, top: Option<MusicSearchTop>) -> (tokio::runtime::Runtime, AppStore) {
        let (rt, mut store) = test_store();
        store.palette_open = true;
        store.axis = axis;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        assert!(apply_search_response(
            &mut store,
            generation,
            full_response(top)
        ));
        assert!(apply_search_response(
            &mut store,
            generation,
            video_response()
        ));
        (rt, store)
    }

    fn sections(store: &AppStore) -> Vec<Section> {
        let mut sections: Vec<_> = rows_for_store(store)
            .iter()
            .map(|row| row.section)
            .collect();
        sections.dedup();
        sections
    }

    #[test]
    fn the_highlight_does_not_stay_on_the_other_side_because_that_answered_first() {
        for (axis, early, late) in [
            (
                AppAxis::Music,
                video_response(),
                full_response(top_artist()),
            ),
            (AppAxis::YouTube, full_response(None), video_response()),
        ] {
            let (_rt, mut store) = test_store();
            store.palette_open = true;
            store.axis = axis;
            store.config.youtube_axis_enabled = true;
            store.palette_query = "test123".into();
            let scope = SearchScope::active(&store).unwrap();
            let generation = store.palette_search.begin(scope, true);
            assert!(apply_search_response(&mut store, generation, early));
            draw_highlight(&mut store);
            let early = submitted_action(&store, "test123");
            assert!(early.is_some());

            assert!(apply_search_response(&mut store, generation, late));
            draw_highlight(&mut store);
            let best = rows_for_store(&store).remove(0).action;
            assert_eq!(submitted_action(&store, "test123"), Some(best), "{axis:?}");

            // A row that the listener went to keeps the highlight.
            store.palette_search.steer_to(early.clone().unwrap(), 0);
            draw_highlight(&mut store);
            assert_eq!(submitted_action(&store, "test123"), early, "{axis:?}");
        }
    }

    #[test]
    fn a_playlist_called_what_was_typed_comes_first_and_stays_there() {
        let named = |id: &str, name: &str| Playlist {
            id: id.into(),
            name: name.into(),
            description: None,
            cover_url: None,
            tracks: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.playlists = vec![named("other", "My test123"), named("mine", "Test123 Mix")];
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        let mine = Some(Action::LocalPlaylist("mine".into()));
        draw_highlight(&mut store);
        assert_eq!(submitted_action(&store, "test123"), mine);

        assert!(apply_search_response(
            &mut store,
            generation,
            full_response(top_artist())
        ));
        draw_highlight(&mut store);
        assert_eq!(submitted_action(&store, "test123"), mine);
        use Section::{Albums, Artists, Mine, Playlists, Songs, Top};
        let listed = sections(&store);
        assert_eq!(listed, [Mine, Top, Songs, Albums, Artists, Playlists]);
        let rows = rows_for_store(&store);
        let copies = rows.iter().filter(|row| Some(&row.action) == mine.as_ref());
        assert_eq!(copies.count(), 1);

        store.axis = AppAxis::YouTube;
        assert!(!sections(&store).contains(&Mine), "videos come first there");

        store.axis = AppAxis::Music;
        store.palette_query.clear();
        let rows = rows_for_store(&store);
        for id in ["other", "mine"] {
            let own = Action::LocalPlaylist(id.into());
            let listed = rows.iter().any(|row| row.action == own);
            assert!(listed, "{id} is missing before anything is typed");
        }
    }

    #[test]
    fn results_are_listed_best_match_first_then_by_kind() {
        use Section::{Albums, Artists, Playlists, Songs, Top, Videos};
        let (_rt, store) = answered(AppAxis::Music, top_artist());
        assert_eq!(
            sections(&store),
            [Top, Songs, Albums, Artists, Playlists, Videos]
        );
        let (_rt, store) = answered(AppAxis::YouTube, top_artist());
        assert_eq!(
            sections(&store),
            [Videos, Top, Songs, Albums, Artists, Playlists]
        );
        let (_rt, store) = answered(AppAxis::Music, None);
        assert_eq!(
            sections(&store),
            [Songs, Albums, Artists, Playlists, Videos]
        );
    }

    #[test]
    fn the_best_match_is_listed_once_and_first_under_its_own_chip() {
        let song = || Track {
            id: "song".into(),
            ..Default::default()
        };
        let album = || AlbumCard {
            id: "album".into(),
            ..Default::default()
        };
        for (top, action, chip, others) in [
            (
                top_artist(),
                Action::Artist("artist".into()),
                ResultFilter::Artists,
                1,
            ),
            (
                Some(MusicSearchTop::Album(album())),
                Action::Album("album".into()),
                ResultFilter::Albums,
                1,
            ),
            (
                Some(MusicSearchTop::Track(Box::new(song()))),
                Action::Track("song".into()),
                ResultFilter::Songs,
                0,
            ),
        ] {
            let (_rt, mut store) = answered(AppAxis::Music, top);
            let rows = rows_for_store(&store);
            assert_eq!(rows[0].action, action);
            assert_eq!(rows.iter().filter(|row| row.action == action).count(), 1);

            store.palette_search.set_filter(chip);
            let rows = rows_for_store(&store);
            assert_eq!(rows[0].action, action, "{chip:?}");
            assert_eq!(rows.len(), 1 + others, "{chip:?}");
            assert!(rows.iter().all(|row| row.section == action.section()));
        }
    }

    #[test]
    fn enter_opens_the_row_the_arrow_keys_stand_on() {
        let (_rt, mut store) = answered(AppAxis::Music, top_artist());
        let rows = rows_for_store(&store);
        let order: Vec<_> = rows.iter().map(|row| row.action.clone()).collect();
        let mut at = None;
        for expected in &order {
            at = step_selection(at, order.len(), SelectionStep::Down);
            let index = at.unwrap();
            store.palette_search.steer_to(order[index].clone(), index);
            draw_highlight(&mut store);
            assert_eq!(submitted_action(&store, "test123").as_ref(), Some(expected));
        }
        assert_eq!(order[0], Action::Artist("artist".into()));
        assert!(order.contains(&Action::Album("other-album".into())));
    }

    #[test]
    fn a_best_match_that_arrives_late_moves_no_row_and_no_choice_of_the_listener() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "test123".into();
        store.liked.push(Track {
            id: "liked".into(),
            title: "test123".into(),
            ..Default::default()
        });
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        let chosen = Action::Track("liked".into());
        draw_highlight(&mut store);
        assert_eq!(submitted_action(&store, "test123"), Some(chosen.clone()));
        assert!(top_awaited(&store), "its place is kept free");
        assert_eq!(rows_above_top(&rows_for_store(&store)), 0);

        apply_search_response(&mut store, generation, full_response(top_artist()));
        assert!(!top_awaited(&store));
        let best = &rows_for_store(&store)[0];
        assert_eq!(best.section, Section::Top);
        draw_highlight(&mut store);
        let first = Some(best.action.clone());
        assert_eq!(submitted_action(&store, "test123"), first);

        store.palette_search.steer_to(chosen.clone(), 0);
        draw_highlight(&mut store);
        assert_eq!(submitted_action(&store, "test123"), Some(chosen));

        store.axis = AppAxis::YouTube;
        store.palette_search.begin(scope, true);
        assert!(!top_awaited(&store), "videos come first there");
    }

    #[test]
    fn a_search_page_that_is_left_comes_back_with_its_results() {
        let (_rt, mut store) = answered(AppAxis::Music, top_artist());
        store.palette_search.set_filter(ResultFilter::Songs);
        store.palette_search.selected = Some((Action::Track("song".into()), 0));
        let before = store.palette_search.generation;
        let page = ShownSearch::take(&mut store);
        assert!(rows::albums(&store, true).next().is_none());

        store.palette_query = "something else".into();
        page.put(&mut store);
        let search = &store.palette_search;
        assert_eq!(store.palette_query, "test123");
        assert!(search.resume == Some(Resume::Results));
        assert!(search.generation > before, "late answers belong to nobody");
        assert_eq!(search.filter, ResultFilter::Songs);
        assert_eq!(
            search.selected_action(),
            Some(&Action::Track("song".into()))
        );
        assert_eq!(rows_for_store(&store).len(), 1);
    }

    #[test]
    fn a_saved_search_keeps_its_query_and_filter_across_language_changes() {
        let (_rt, mut store) = answered(AppAxis::Music, top_artist());
        store.palette_search.set_filter(ResultFilter::Songs);
        draw_highlight(&mut store);
        let page = ShownSearch::take(&mut store);
        let old = store.remote_context();
        let mut config = store.config.clone();
        config.locale = if store.locale == crate::i18n::Locale::Ja {
            "en"
        } else {
            "ja"
        }
        .into();
        store.set_config(config);
        page.put(&mut store);

        assert_eq!(store.palette_query, "test123");
        assert_eq!(store.palette_search.filter, ResultFilter::Songs);
        assert_eq!(
            store.palette_search.selected_action(),
            Some(&Action::Track("song".into()))
        );
        assert_eq!(store.palette_search.scope.unwrap().remote, old);
        assert_ne!(SearchScope::active(&store).unwrap().remote, old);
        assert_eq!(submitted_action(&store, "test123"), None);
    }

    #[test]
    fn a_search_left_half_way_is_asked_again() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.palette_query = "test123".into();
        let scope = SearchScope::active(&store).unwrap();
        let generation = store.palette_search.begin(scope, true);
        assert!(apply_search_response(
            &mut store,
            generation,
            video_response()
        ));
        ShownSearch::take(&mut store).put(&mut store);
        assert!(store.palette_search.resume == Some(Resume::Results));
        assert_eq!(store.palette_search.pending(), [Source::Music]);
        assert!(store.palette_search.videos.data().is_some());
    }

    #[test]
    fn quick_actions_match_english_and_japanese_drop_and_waveform_queries() {
        use crate::{i18n::Locale, state::IndexedWaveform};
        use rytm_core::{TrackWaveformMap, WaveformFxMode, WaveformSection, WaveformUpdate};

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;

        for query in ["drop", "サビ"] {
            store.palette_query = query.into();
            assert!(
                !rows_for_store(&store)
                    .iter()
                    .any(|row| matches!(row.action, Action::JumpToClimax)),
                "drop jump must stay hidden without climax timestamps for query {query}"
            );
        }

        store.playback.current_track = Some(Track {
            id: "track-plain".into(),
            ..Default::default()
        });
        store.waveform = Some(std::sync::Arc::new(IndexedWaveform::from_update(
            WaveformUpdate {
                track_id: "track-plain".into(),
                playback_epoch: None,
                map: TrackWaveformMap {
                    duration_ms: 120_000,
                    covered_ms: 120_000,
                    sections: vec![WaveformSection {
                        start_ms: 0,
                        end_ms: 30_000,
                        kind: WaveformSectionKind::Verse,
                        intensity: 120,
                    }],
                    peak_drop_ms: Some(59_000),
                    climax_ms: Some(60_000),
                    ..Default::default()
                },
            },
        )));
        store.palette_query = "drop".into();
        assert!(
            !rows_for_store(&store)
                .iter()
                .any(|row| matches!(row.action, Action::JumpToClimax)),
            "drop jump must stay hidden when waveform only contains non-climax sections"
        );

        store.playback.current_track.as_mut().unwrap().id = "track-climax".into();
        store.reset_clock(65_000);
        store.waveform = Some(std::sync::Arc::new(IndexedWaveform::from_update(
            WaveformUpdate {
                track_id: "track-climax".into(),
                playback_epoch: None,
                map: TrackWaveformMap {
                    duration_ms: 180_000,
                    covered_ms: 180_000,
                    sections: vec![WaveformSection {
                        start_ms: 64_000,
                        end_ms: 92_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 220,
                    }],
                    peak_drop_ms: Some(84_000),
                    climax_ms: Some(90_000),
                    ..Default::default()
                },
            },
        )));

        for (locale, expected_jump_title, expected_fx_title, mode, expected_fx_detail) in [
            (
                Locale::En,
                "Jump to Chorus",
                "Cycle waveform & particles",
                WaveformFxMode::Dynamic,
                "Dynamic",
            ),
            (
                Locale::Ja,
                "サビへジャンプ",
                "波形と粒子の演出を切り替え",
                WaveformFxMode::Subtle,
                "さりげなく",
            ),
            (
                Locale::En,
                "Jump to Chorus",
                "Cycle waveform & particles",
                WaveformFxMode::Off,
                "Off",
            ),
        ] {
            store.locale = locale;
            store.config.waveform_fx_mode = mode;

            for query in ["drop", "サビ"] {
                store.palette_query = query.into();
                let matched = rows_for_store(&store);
                let jump = matched
                    .iter()
                    .find(|row| matches!(row.action, Action::JumpToClimax))
                    .unwrap_or_else(|| panic!("expected JumpToClimax for query {query}"));
                assert_eq!(jump.title, expected_jump_title);
                assert_eq!(jump.detail, "1:04");
            }

            for query in [
                "waveform",
                "波形",
                "波形演出",
                "particles",
                "粒子",
                "光の粒",
            ] {
                store.palette_query = query.into();
                let matched = rows_for_store(&store);
                let fx = matched
                    .iter()
                    .find(|row| matches!(row.action, Action::CycleWaveformFx))
                    .unwrap_or_else(|| panic!("expected CycleWaveformFx for query {query}"));
                assert_eq!(fx.title, expected_fx_title);
                assert_eq!(fx.detail, expected_fx_detail);
            }
        }
    }

    #[test]
    fn hardware_setup_is_found_by_english_and_japanese_hardware_words() {
        use crate::i18n::Locale;

        let opens_setup = |row: &ResultRow| {
            matches!(
                row.action,
                Action::Control(ControlAction::Toggle(Overlay::HardwareSetup))
            )
        };
        let (_rt, mut store) = test_store();
        for (locale, title) in [
            (Locale::En, "Hardware & Sound Setup"),
            (Locale::Ja, "環境診断と音質セットアップ"),
        ] {
            store.locale = locale;
            for query in [
                "hardware",
                "dac",
                "bluetooth",
                "cuda",
                "音質",
                "環境診断",
                "排他",
            ] {
                store.palette_query = query.into();
                let matched = rows_for_store(&store);
                let row = matched
                    .iter()
                    .find(|row| opens_setup(row))
                    .unwrap_or_else(|| panic!("expected the setup row for query {query}"));
                assert_eq!(row.title, title);
            }
        }
        store.palette_query = "equalizer".into();
        assert!(!rows_for_store(&store).iter().any(opens_setup));
    }

    #[test]
    fn local_library_load_caches_library_and_refreshes_history_independently() {
        let (_rt, mut populated) = test_store();
        populated.liked.push(Track {
            id: "t1".into(),
            ..Default::default()
        });
        populated.playlists.push(Playlist {
            id: "p1".into(),
            name: "Mix".into(),
            description: None,
            cover_url: None,
            tracks: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
        });
        let first = plan_local_load(&populated);
        assert_eq!(
            first,
            rows::LocalLoadPlan {
                library: false,
                history: true,
            }
        );
        assert_eq!(
            plan_local_load(&populated),
            rows::LocalLoadPlan {
                library: false,
                history: false,
            }
        );
        populated
            .playlist_search_keys
            .finish_local_load(first, true);
        populated.liked.clear();
        populated.playlists.clear();
        assert_eq!(
            plan_local_load(&populated),
            rows::LocalLoadPlan {
                library: false,
                history: true,
            }
        );

        let (_rt, empty_user) = test_store();
        let initial = plan_local_load(&empty_user);
        assert_eq!(
            initial,
            rows::LocalLoadPlan {
                library: true,
                history: true,
            }
        );
        assert_eq!(
            plan_local_load(&empty_user),
            rows::LocalLoadPlan {
                library: false,
                history: false,
            }
        );
        empty_user
            .playlist_search_keys
            .finish_local_load(initial, false);
        let retry = plan_local_load(&empty_user);
        assert_eq!(
            retry,
            rows::LocalLoadPlan {
                library: true,
                history: true,
            }
        );
        empty_user
            .playlist_search_keys
            .finish_local_load(retry, true);
        assert_eq!(
            plan_local_load(&empty_user),
            rows::LocalLoadPlan {
                library: false,
                history: true,
            }
        );
    }
}
