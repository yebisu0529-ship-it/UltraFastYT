use gpui::prelude::FluentBuilder as _;
use std::{collections::HashSet, time::Duration};

use gpui::{
    AppContext, Context, Div, ElementId, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::{AppAxis, MusicSearchResults, Track, VideoItem, WaveformSectionKind};
use rytm_server::{BackendError, BackendResult, EnqueueRequest, PlayRequest};
use tokio::task::JoinSet;

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    glass::{Surface, cast, glass_bevel, glass_mode, glass_plate},
    i18n::Text,
    icons::{IconName, icon},
    state::{AppStore, LibraryTab, MusicView, YtView},
    theme::THEME_REGISTRY,
};

mod filter;
mod links;
use filter::ResultFilter;
use links::{LinkQuery, Unsupported, VideoLink};

#[derive(Clone, PartialEq)]
enum Action {
    Control(ControlAction),
    JumpToClimax,
    CycleWaveformFx,
    Track(String),
    Video(String),
    Link(VideoLink, AppAxis),
    Theme(&'static str),
    LocalPlaylist(String),
    CloudPlaylist(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Quick,
    Link,
    Music,
    Videos,
    Themes,
    Playlists,
}

impl Section {
    fn title(self, app: &UltraFastApp) -> &'static str {
        match self {
            Self::Quick => app.store.t("Quick Actions", "クイック操作"),
            Self::Link => app.store.t("Link", "リンク"),
            Self::Music => app.store.t("Music Tracks", "楽曲"),
            Self::Videos => app.store.t("YouTube Videos", "YouTube 動画"),
            Self::Themes => app.store.t("Themes", "テーマ"),
            Self::Playlists => app.store.t("Playlists", "プレイリスト"),
        }
    }
}

struct ResultRow {
    section: Section,
    title: String,
    detail: String,
    icon: IconName,
    action: Action,
}

impl ResultRow {
    fn new(
        section: Section,
        title: impl Into<String>,
        detail: impl Into<String>,
        icon: IconName,
        action: Action,
    ) -> Self {
        Self {
            section,
            title: title.into(),
            detail: detail.into(),
            icon,
            action,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionStep {
    Up,
    Down,
}

fn selected_index(rows: &[ResultRow], selected: Option<&Action>) -> Option<usize> {
    let selected = selected?;
    rows.iter().position(|row| &row.action == selected)
}

/// The row the list highlights and Enter runs: the chosen one while it is listed, else the first.
fn highlighted(rows: &[ResultRow], selected: Option<&Action>) -> Option<usize> {
    selected_index(rows, selected).or_else(|| (!rows.is_empty()).then_some(0))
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

fn is_match(query: &str, fields: &[&str]) -> bool {
    let text = fields.join(" ").to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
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

fn media_detail(name: &str, duration_ms: u64) -> String {
    if duration_ms == 0 {
        return name.to_owned();
    }
    let time = format_mmss(duration_ms);
    if name.is_empty() {
        time
    } else {
        format!("{time}  ·  {name}")
    }
}

fn matching_tracks<'a>(store: &'a AppStore, query: &'a str) -> impl Iterator<Item = &'a Track> {
    store
        .liked
        .iter()
        .chain(&store.history)
        .chain(&store.playback.queue.items)
        .chain(store.playlists.iter().flat_map(|playlist| &playlist.tracks))
        .filter(move |track| {
            is_match(
                query,
                &[
                    &track.title,
                    &track.artist,
                    track.album.as_deref().unwrap_or(""),
                ],
            )
        })
        .chain(
            store
                .palette_search
                .music
                .data()
                .into_iter()
                .flat_map(|data| &data.tracks),
        )
}

fn find_track(store: &AppStore, id: &str) -> Option<Track> {
    matching_tracks(store, &store.palette_query.to_lowercase())
        .find(|track| track.id == id)
        .cloned()
}

fn video_results(store: &AppStore) -> impl Iterator<Item = &VideoItem> {
    store
        .palette_search
        .videos
        .data()
        .filter(|_| store.config.youtube_axis_enabled)
        .into_iter()
        .flatten()
}

fn link_title(store: &AppStore, axis: AppAxis, position_ms: Option<u64>) -> String {
    let label = match axis {
        AppAxis::YouTube => store.t("Play as video", "動画で再生"),
        AppAxis::Music => store.t("Play as music", "音楽で再生"),
    };
    match position_ms {
        Some(ms) => format!("{label} · {}", format_mmss(ms)),
        None => label.to_owned(),
    }
}

fn link_rows(store: &AppStore, link: LinkQuery) -> Vec<ResultRow> {
    match link {
        LinkQuery::Keywords | LinkQuery::Unsupported(_) => Vec::new(),
        LinkQuery::Playlist(id) => vec![ResultRow::new(
            Section::Link,
            store.t("Play playlist", "プレイリストを再生"),
            &id,
            IconName::ListMusic,
            Action::CloudPlaylist(id.clone()),
        )],
        LinkQuery::Video(video) => video
            .axes(store.config.youtube_axis_enabled)
            .iter()
            .map(|&axis| {
                ResultRow::new(
                    Section::Link,
                    link_title(store, axis, video.position_ms),
                    match axis {
                        AppAxis::YouTube => "YouTube",
                        AppAxis::Music => "YouTube Music",
                    },
                    match axis {
                        AppAxis::YouTube => IconName::Play,
                        AppAxis::Music => IconName::Music,
                    },
                    Action::Link(video.clone(), axis),
                )
            })
            .collect(),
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

/// The filter a query lists under. Only a normal keyword search has one: an empty box and a
/// pasted link list all they have.
fn filter_for(store: &AppStore, link: &LinkQuery) -> Option<ResultFilter> {
    (link.is_keywords() && !store.palette_query.trim().is_empty())
        .then(|| ResultFilter::applied(store))
}

/// What a query puts on screen: its rows and, for a keyword search, the filter chips above them.
struct Listing {
    rows: Vec<ResultRow>,
    chips: Vec<filter::Chip>,
}

impl Listing {
    fn of(store: &AppStore) -> Self {
        Self::for_query(store, links::classify(&store.palette_query))
    }

    fn for_query(store: &AppStore, link: LinkQuery) -> Self {
        let filter = filter_for(store, &link);
        let mut rows = unfiltered_rows(store, link);
        let Some(filter) = filter else {
            return Self {
                rows,
                chips: Vec::new(),
            };
        };
        let chips = filter::chips(store, &rows);
        rows.retain(|row| filter.shows(row.section));
        Self { rows, chips }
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
    let mut rows = rows_for_store(store);
    let index = highlighted(&rows, search.selected_action())?;
    Some(rows.swap_remove(index).action)
}

fn unfiltered_rows(store: &AppStore, link: LinkQuery) -> Vec<ResultRow> {
    if !link.is_keywords() {
        return link_rows(store, link);
    }
    let query = store.palette_query.trim().to_lowercase();
    let mut results = Vec::new();
    let actions = [
        (
            "Open Player",
            "プレイヤーを開く",
            "player stage lyrics",
            IconName::Disc3,
            ControlAction::Music(MusicView::Stage),
        ),
        (
            "Open EQ",
            "EQ を開く",
            "equalizer audio",
            IconName::SlidersHorizontal,
            ControlAction::Music(MusicView::Eq),
        ),
        (
            "Open Library",
            "ライブラリを開く",
            "liked tracks",
            IconName::Library,
            ControlAction::Music(MusicView::Library),
        ),
        (
            "Open Settings",
            "設定を開く",
            "preferences",
            IconName::Settings,
            ControlAction::Toggle(Overlay::Settings),
        ),
        (
            "Open AI Copilot",
            "AI Copilot を開く",
            "codex",
            IconName::Sparkles,
            ControlAction::Toggle(Overlay::Copilot),
        ),
        (
            "Hardware & Sound Setup",
            "環境診断と音質セットアップ",
            "hardware audio dac exclusive bluetooth cuda gpu cpu sheetsage 音質 環境診断 セットアップ 排他",
            IconName::SlidersHorizontal,
            ControlAction::Toggle(Overlay::HardwareSetup),
        ),
        (
            "Talk-style Live Translate (PLaMo)",
            "Talk風Live翻訳 (PLaMo)",
            "talk line translate plamo labs 翻訳 ライブ翻訳",
            IconName::Sparkles,
            ControlAction::ToggleTalkTranslate,
        ),
    ];
    for (en, ja, keywords, icon, action) in actions {
        if is_match(&query, &[en, ja, keywords]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                "",
                icon,
                Action::Control(action),
            ));
        }
    }
    if let Some(target) = store.next_climax_jump() {
        let (en, ja) = if target.kind == WaveformSectionKind::Drop {
            ("Jump to Drop", "ドロップへジャンプ")
        } else {
            ("Jump to Chorus", "サビへジャンプ")
        };
        let keywords = "jump chorus drop climax hook peak seek サビ ドロップ クライマックス 盛り上がり ジャンプ";
        if is_match(&query, &[en, ja, keywords]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                format_mmss(target.start_ms),
                IconName::Zap,
                Action::JumpToClimax,
            ));
        }
    }
    {
        let en = "Cycle waveform & particles";
        let ja = "波形と粒子の演出を切り替え";
        let keywords = "cycle waveform fx mode animation motion dynamic subtle off cover particles \
                        波形演出モード切替 ジャケット カバー 粒子 光の粒";
        let (mode_en, mode_ja) =
            super::settings::waveform_fx_mode_labels(store.config.waveform_fx_mode);
        if is_match(&query, &[en, ja, keywords, mode_en, mode_ja]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                store.t(mode_en, mode_ja),
                IconName::Sparkles,
                Action::CycleWaveformFx,
            ));
        }
    }

    if !query.is_empty() {
        let media_start = results.len();
        let mut track_ids = HashSet::new();
        for track in matching_tracks(store, &query)
            .filter(|track| track_ids.insert(&track.id))
            .take(24)
        {
            results.push(ResultRow::new(
                Section::Music,
                &track.title,
                media_detail(&track.artist, track.duration_ms),
                IconName::Music,
                Action::Track(track.id.clone()),
            ));
        }
        let track_count = results.len() - media_start;
        let mut video_ids = HashSet::new();
        results.extend(
            video_results(store)
                .filter(|video| video_ids.insert(&video.id))
                .take(18)
                .map(|video| {
                    ResultRow::new(
                        Section::Videos,
                        &video.title,
                        media_detail(&video.channel, video.duration_ms),
                        IconName::Play,
                        Action::Video(video.id.clone()),
                    )
                }),
        );
        if store.axis == AppAxis::YouTube {
            results[media_start..].rotate_left(track_count);
        }
    }

    for theme in THEME_REGISTRY {
        if is_match(
            &query,
            &[theme.id, theme.name_en, theme.name_ja, "theme テーマ"],
        ) {
            results.push(ResultRow::new(
                Section::Themes,
                theme.name(store.locale),
                store.t("Switch theme", "テーマを切り替え"),
                IconName::Palette,
                Action::Theme(theme.id),
            ));
        }
    }
    for playlist in store
        .playlists
        .iter()
        .filter(|playlist| is_match(&query, &[&playlist.name, "playlist プレイリスト"]))
        .take(12)
    {
        results.push(ResultRow::new(
            Section::Playlists,
            &playlist.name,
            store.t("Local playlist", "ローカルプレイリスト"),
            IconName::ListMusic,
            Action::LocalPlaylist(playlist.id.clone()),
        ));
    }
    for playlist in store
        .palette_search
        .music
        .data()
        .into_iter()
        .flat_map(|data| &data.playlists)
        .take(12)
    {
        results.push(ResultRow::new(
            Section::Playlists,
            &playlist.title,
            playlist.subtitle.as_deref().unwrap_or("YouTube Music"),
            IconName::ListMusic,
            Action::CloudPlaylist(playlist.id.clone()),
        ));
    }
    results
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
        Action::Video(id) => {
            let video = video_results(&app.store)
                .find(|video| video.id == id)
                .cloned();
            if let Some(video) = video {
                super::cinema::play_video(app, video, None, window, cx);
            }
        }
        Action::Link(video, axis) => play_link(app, video.request(axis), window, cx),
        Action::Theme(theme) => {
            super::settings::change_config(app, cx, move |config| config.theme = theme.into())
        }
        Action::LocalPlaylist(id) => {
            app.store.selected_playlist = app
                .store
                .playlists
                .iter()
                .find(|playlist| playlist.id == id)
                .cloned();
            app.store.selected_playlist_id = Some(id);
            app.dispatch(ControlAction::LibraryTab(LibraryTab::Playlists), window, cx);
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
    app.window_focus.focus(window, cx);
    play_request(app, request, cx);
}

fn play_cloud_playlist(app: &UltraFastApp, id: String, cx: &mut Context<UltraFastApp>) {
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

fn queue_track(app: &UltraFastApp, id: &str, next: bool, cx: &mut Context<UltraFastApp>) {
    let Some(track) = find_track(&app.store, id) else {
        return;
    };
    let status = if next {
        app.store.t("Up next", "次に再生")
    } else {
        app.store.t("Added to queue", "キューに追加")
    };
    let message = format!("{status}: {}", track.title);
    app.run_backend(
        move |backend| async move {
            if next {
                backend.play_next(track).await
            } else {
                backend
                    .enqueue(EnqueueRequest {
                        tracks: vec![track],
                        play_now: Some(false),
                        ..Default::default()
                    })
                    .await
            }
        },
        move |app, _, _| app.store.toast("info", message),
        cx,
    );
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

impl<T> RemoteSearch<T> {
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

enum SearchResponse {
    Music(BackendResult<MusicSearchResults>),
    Videos(BackendResult<Vec<VideoItem>>),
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
    music: RemoteSearch<MusicSearchResults>,
    videos: RemoteSearch<Vec<VideoItem>>,
}

impl PaletteSearch {
    fn begin(&mut self, scope: SearchScope, search_remote: bool) -> u64 {
        self.generation += 1;
        self.scope = Some(scope);
        self.selected = None;
        self.music = if search_remote {
            RemoteSearch::Pending
        } else {
            RemoteSearch::Idle
        };
        self.videos = if search_remote && scope.hide_shorts.is_some() {
            RemoteSearch::Pending
        } else {
            RemoteSearch::Idle
        };
        self.generation
    }

    fn apply(&mut self, response: SearchResponse) -> bool {
        match response {
            SearchResponse::Music(result) => self.music.complete(result),
            SearchResponse::Videos(result) => self.videos.complete(result),
        }
    }

    fn selected_action(&self) -> Option<&Action> {
        self.selected.as_ref().map(|(action, _)| action)
    }

    /// Narrows the rows already collected. The highlight returns to the top of the new list.
    fn set_filter(&mut self, filter: ResultFilter) {
        if self.filter != filter {
            self.filter = filter;
            self.selected = None;
        }
    }

    /// The remote searches a filter lists results from. One it does not use reads as idle.
    fn sources(
        &self,
        filter: ResultFilter,
    ) -> (
        &RemoteSearch<MusicSearchResults>,
        &RemoteSearch<Vec<VideoItem>>,
    ) {
        match filter {
            ResultFilter::All => (&self.music, &self.videos),
            ResultFilter::Music | ResultFilter::Playlists => (&self.music, &RemoteSearch::Idle),
            ResultFilter::Videos => (&RemoteSearch::Idle, &self.videos),
            ResultFilter::Commands => (&RemoteSearch::Idle, &RemoteSearch::Idle),
        }
    }

    fn is_searching(&self, filter: ResultFilter) -> bool {
        matches!(
            self.sources(filter),
            (RemoteSearch::Pending, _) | (_, RemoteSearch::Pending)
        )
    }
}

#[derive(Default)]
struct SearchJob {
    task: Option<gpui::Task<()>>,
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
    let query = store.palette_query.clone();
    let search_remote = !query.is_empty() && links::classify(&query).is_keywords();
    let generation = store.palette_search.begin(scope, search_remote);
    let task = search_remote.then(|| {
        let runtime = store.runtime.clone();
        let backend = store.server_state.backend.clone();
        let timer = cx.background_executor().timer(Duration::from_millis(180));
        cx.spawn(async move |view, cx| {
            timer.await;
            if !view
                .update(cx, |app, _| is_current_search(&app.store, generation))
                .unwrap_or(false)
            {
                return;
            }

            let mut providers = JoinSet::new();
            let music = backend.clone();
            let music_query = query.clone();
            let music_job = providers.spawn_on(
                async move {
                    SearchResponse::Music(music.music_search(music_query, "all".into()).await)
                },
                &runtime,
            );
            if let Some(hide_shorts) = scope.hide_shorts {
                providers.spawn_on(
                    async move {
                        SearchResponse::Videos(backend.youtube_search(query, hide_shorts).await)
                    },
                    &runtime,
                );
            }

            while let Some(result) = providers.join_next().await {
                let response = result.unwrap_or_else(|error| {
                    let music_failed = error.id() == music_job.id();
                    let error = BackendError::internal(error.to_string());
                    if music_failed {
                        SearchResponse::Music(Err(error))
                    } else {
                        SearchResponse::Videos(Err(error))
                    }
                });
                let current = view.update(cx, |app, cx| {
                    let applied = apply_search_response(&mut app.store, generation, response);
                    if applied {
                        cx.notify();
                    }
                    applied
                });
                if !current.unwrap_or(false) {
                    return;
                }
            }
        })
    });
    jobs.update(cx, |jobs, _| jobs.task = task);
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

fn load_local(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        |backend| async move {
            Ok(tokio::join!(
                backend.list_liked(),
                backend.list_playlists(),
                backend.history()
            ))
        },
        |app, (liked, playlists, history), _| {
            if let Ok(liked) = liked {
                app.store.liked = liked;
            }
            if let Ok(playlists) = playlists {
                app.store.playlists = playlists;
            }
            if let Ok(history) = history {
                app.store.history = history;
            }
        },
        cx,
    );
}

fn keyword_status(store: &AppStore, filter: ResultFilter, empty: bool) -> Option<&'static str> {
    use RemoteSearch::{Failed, Pending};
    let status = match store.palette_search.sources(filter) {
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

fn scroll_to_row(scroll: &ScrollHandle, rows: &[ResultRow], index: usize) {
    let sections = rows[..=index]
        .chunk_by(|a, b| a.section == b.section)
        .count();
    scroll.scroll_to_item(index + sections);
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
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let chosen = app.store.palette_search.selected_action();
    let matched = selected_index(&rows, chosen);
    let selected = highlighted(&rows, chosen);
    if active {
        let selection = &mut app.store.palette_search.selected;
        if let (Some(index), Some((_, previous))) = (matched, selection.as_mut()) {
            if index != *previous {
                scroll_to_row(scroll, &rows, index);
                *previous = index;
            }
        } else {
            if selected.is_some() {
                scroll.scroll_to_item(0);
            }
            *selection = selected.map(|index| (rows[index].action.clone(), index));
        }
    }
    let generation = app.store.palette_search.generation;
    let status = status_for_query(&app.store, query, rows.is_empty());
    let mut body = div()
        .id("command-results")
        .track_scroll(scroll)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_2();
    let mut section = None;
    for (index, row) in rows.into_iter().enumerate() {
        if section != Some(row.section) {
            section = Some(row.section);
            body = body.child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(row.section.title(app)),
            );
        }
        let track_id = match &row.action {
            Action::Track(id) => Some(id.clone()),
            _ => None,
        };
        let mut item = div()
            .id(("command-result", index))
            .flex()
            .items_center()
            .pr_2()
            .rounded_md()
            .when(Some(index) == selected, |row| row.bg(theme.accent))
            .hover(|row| row.bg(theme.accent))
            .child(
                div()
                    .id("play-result")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py(super::settings::row_padding(app))
                    .cursor_pointer()
                    .child(icon(row.icon).small().when(
                        row.section == Section::Link && Some(index) == selected,
                        |icon| icon.text_color(gpui::rgb(app.active_palette().accent)),
                    ))
                    .child(div().flex_1().min_w_0().truncate().child(row.title))
                    .child(
                        div()
                            .max_w(px(200.))
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if row.section == Section::Link && Some(index) == selected {
                                "Enter  ↵".to_owned()
                            } else {
                                row.detail
                            }),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if active && is_current_search(&app.store, generation) {
                            execute(app, row.action.clone(), window, cx);
                        }
                    })),
            );
        if let Some(track_id) = track_id {
            for (next, id, name, label) in [
                (
                    true,
                    "queue-next",
                    IconName::CornerDownRight,
                    app.store.t("Play next", "次に再生"),
                ),
                (
                    false,
                    "queue-last",
                    IconName::ListPlus,
                    app.store.t("Add to end of queue", "キューの最後に追加"),
                ),
            ] {
                let track_id = track_id.clone();
                item = item.child(
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .icon(icon(name))
                        .accessibility_label(label)
                        .tooltip(label)
                        .on_click(
                            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                                if active && is_current_search(&app.store, generation) {
                                    queue_track(app, &track_id, next, cx);
                                    if !event.is_keyboard()
                                        && let Some(input) = &app.store.palette_input
                                    {
                                        input.read(cx).focus_handle(cx).focus(window, cx);
                                    }
                                }
                            }),
                        ),
                );
            }
        }
        body = body.child(item);
    }
    body.when_some(status, |body, status| {
        body.child(
            div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(status),
        )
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

fn search_view(
    app: &mut UltraFastApp,
    input: &Entity<InputState>,
    query: &LinkQuery,
    inline: bool,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let show_input = !inline || !app.store.palette_open;
    if show_input && let Some(scope) = SearchScope::active(&app.store) {
        let key = if inline {
            "inline-search-job"
        } else {
            "palette-search-job"
        };
        let jobs = window.use_keyed_state(key, cx, |_, _| SearchJob::default());
        let search = &mut app.store.palette_search;
        let reopened = search
            .jobs
            .as_ref()
            .is_none_or(|job| job.entity_id() != jobs.entity_id());
        if reopened || search.scope != Some(scope) {
            if let Some(previous) = search.jobs.replace(jobs.downgrade()) {
                let _ = previous.update(cx, |job, _| job.task = None);
            }
            if reopened {
                search.filter = ResultFilter::All;
            }
            start_search(&mut app.store, &jobs, scope, cx);
        }
    }
    let Listing { rows, chips } = Listing::for_query(&app.store, query.clone());
    let key_input = input.clone();
    let border = cx.theme().border;
    let palette = app.active_palette();
    let glass = glass_mode(app).filter(|_| inline);
    let scroll_key = if inline {
        "inline-search-scroll"
    } else {
        "palette-search-scroll"
    };
    let scroll = window
        .use_keyed_state(scroll_key, cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let keyboard_scroll = scroll.clone();
    div()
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
            let search = &mut app.store.palette_search;
            match key {
                SearchKey::Select(step) => {
                    let selected = selected_index(&rows, search.selected_action());
                    let Some(next) = step_selection(selected, rows.len(), step) else {
                        return;
                    };
                    search.selected = Some((rows[next].action.clone(), next));
                    scroll_to_row(&keyboard_scroll, &rows, next);
                }
                SearchKey::Filter { forward } => {
                    let Some(next) = filter::neighbor(&chips, forward) else {
                        return;
                    };
                    search.set_filter(next);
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
                    .p_3()
                    .map(|header| match glass {
                        Some(mode) => glass_plate(header, mode, &palette, Surface::Chrome)
                            .rounded_xl()
                            .border_1()
                            .shadow(glass_bevel(mode).to_vec()),
                        None => header.border_b_1().border_color(border),
                    })
                    .child(
                        div().flex_1().child(
                            Input::new(input)
                                .large()
                                .prefix(icon(IconName::Search))
                                .cleanable(true)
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
                    .child(results(app, &scroll, show_input, query, rows, cx))
                    .into_any_element()
            }
            None => results(app, &scroll, show_input, query, rows, cx).into_any_element(),
        })
}

fn panel_height(query: &LinkQuery, youtube: bool, padding: f32) -> f32 {
    let actions = match query {
        LinkQuery::Keywords => return 480.,
        LinkQuery::Unsupported(_) => return 160.,
        LinkQuery::Playlist(_) => 1,
        LinkQuery::Video(video) => video.axes(youtube).len(),
    };
    124. + (26. + padding * 2.) * actions as f32
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = input(app, window, cx);
    let focus = input.read(cx).focus_handle(cx);
    let opener = window.use_keyed_state("command-palette-open", cx, |window, cx| {
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        false
    });
    if !*opener.read(cx) {
        opener.update(cx, |opened, _| *opened = true);
        load_local(app, cx);
    }
    let surface = super::settings::panel_surface(app, cx);
    let border = cx.theme().border;
    let palette = app.active_palette();
    let glass = glass_mode(app);
    let query = links::classify(&app.store.palette_query);
    let height = panel_height(
        &query,
        app.store.config.youtube_axis_enabled,
        super::settings::row_padding(app).into(),
    );
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_start()
        .pt_12()
        .px_4()
        .child(super::settings::scrim("command-scrim", cx))
        .child(
            div()
                .occlude()
                .w(px(680.))
                .max_w_full()
                .h(px(height))
                .max_h_full()
                .min_h_0()
                .rounded_xl()
                .border_1()
                .map(|panel| match glass {
                    Some(mode) => {
                        let mut shadows = vec![cast(gpui::black(), 0.4, 24.0, 60.0, -16.0)];
                        shadows.extend(glass_bevel(mode));
                        glass_plate(panel, mode, &palette, Surface::Overlay).shadow(shadows)
                    }
                    None => panel.border_color(border).bg(surface),
                })
                .overflow_hidden()
                .child(search_view(app, &input, &query, false, window, cx)),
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
    let query = links::classify(&app.store.palette_query);
    div()
        .id(ElementId::Name("inline-search".into()))
        .size_full()
        .child(search_view(app, &input, &query, true, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn search_status(store: &AppStore, empty: bool) -> Option<&'static str> {
        status_for_query(store, &links::classify(&store.palette_query), empty)
    }

    #[test]
    fn link_panel_fits_only_the_available_actions_and_keeps_keyword_space() {
        let link = links::classify("https://youtu.be/AbCd0123-_Z?t=23");
        let playlist = links::classify("https://youtube.com/playlist?list=PL1234567890abcdef");
        let one = panel_height(&link, false, 8.);
        let two = panel_height(&link, true, 8.);
        assert_eq!(one, panel_height(&playlist, true, 8.));
        assert!(two > one && two < 240.);
        assert!(two < panel_height(&link, true, 12.));
        assert_eq!(panel_height(&LinkQuery::Keywords, true, 8.), 480.);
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
        let mut seen = HashSet::new();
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
    fn enter_before_render_uses_the_current_query_and_rejects_stale_input() {
        let (_rt, mut store) = test_store();
        store.palette_open = true;
        store.config.youtube_axis_enabled = true;
        store.palette_query = "Open EQ".into();
        let scope = SearchScope::active(&store).unwrap();
        store.palette_search.begin(scope, true);
        assert!(matches!(
            submitted_action(&store, " Open EQ "),
            Some(Action::Control(ControlAction::Music(MusicView::Eq)))
        ));
        assert!(submitted_action(&store, "Open Library").is_none());
        store.palette_query = "https://youtu.be/AbCd0123-_Z?t=90".into();
        store.palette_search.begin(scope, false);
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
        store.palette_search.selected = Some((visible[0].action.clone(), 0));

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
        SearchResponse::Music(Ok(MusicSearchResults {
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
        store.palette_search.set_filter(ResultFilter::Music);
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
            SearchResponse::Music(Ok(MusicSearchResults::default())),
        ));
        assert_eq!(search_status(&store, true), Some("No matches"));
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
}
