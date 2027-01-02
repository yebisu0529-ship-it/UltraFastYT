//! What a search lists, in the order it is shown. The keyboard walks the same order.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

use rytm_core::{
    AlbumCard, AppAxis, ArtistCard, MusicSearchResults, MusicSearchTop, Playlist, Track, VideoItem,
    WaveformSectionKind,
};

use super::{
    filter::{self, ResultFilter},
    format_mmss,
    links::{self, LinkQuery, VideoLink},
};
use crate::{
    app::{ControlAction, Overlay},
    icons::IconName,
    state::{AppStore, MusicView},
    theme::THEME_REGISTRY,
    views::catalog::subtitle,
};

/// Songs listed at most, from this device and from YouTube Music.
const SONGS: usize = 24;
const VIDEOS: usize = 18;
const OWN_PLAYLISTS: usize = 3;
const PLAYLISTS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    Control(ControlAction),
    JumpToClimax,
    CycleWaveformFx,
    Track(String),
    Artist(String),
    Album(String),
    Video(String),
    Link(VideoLink, AppAxis),
    Theme(&'static str),
    LocalPlaylist(String),
    CloudPlaylist(String),
}

impl Action {
    pub(super) fn element_id(&self) -> gpui::ElementId {
        format!("command-result-{self:?}").into()
    }

    /// The section a result belongs to, also when it is shown as the top result.
    pub(super) fn section(&self) -> Section {
        match self {
            Self::Control(_) | Self::JumpToClimax | Self::CycleWaveformFx => Section::Quick,
            Self::Link(..) => Section::Link,
            Self::Track(_) => Section::Songs,
            Self::Album(_) => Section::Albums,
            Self::Artist(_) => Section::Artists,
            Self::LocalPlaylist(_) | Self::CloudPlaylist(_) => Section::Playlists,
            Self::Video(_) => Section::Videos,
            Self::Theme(_) => Section::Themes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Quick,
    Link,
    /// Playlists on this device that are called what was typed.
    Mine,
    /// YouTube Music's own best match.
    Top,
    Songs,
    Albums,
    Artists,
    Playlists,
    Videos,
    Themes,
}

impl Section {
    pub(super) fn title(self, store: &AppStore) -> &'static str {
        match self {
            Self::Quick => store.t("Quick Actions", "クイック操作"),
            Self::Link => store.t("Link", "リンク"),
            Self::Mine => store.t("Your playlists", "あなたのプレイリスト"),
            Self::Top => store.t("Top result", "上位の検索結果"),
            Self::Songs => store.t("Songs", "曲"),
            Self::Albums => store.t("Albums", "アルバム"),
            Self::Artists => store.t("Artists", "アーティスト"),
            Self::Playlists => store.t("Playlists", "プレイリスト"),
            Self::Videos => store.t("YouTube Videos", "YouTube 動画"),
            Self::Themes => store.t("Themes", "テーマ"),
        }
    }
}

pub(super) struct ResultRow {
    pub(super) section: Section,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) icon: IconName,
    /// The address of a cover or portrait. `None` for a row that is no media.
    pub(super) picture: Option<String>,
    pub(super) duration_ms: u64,
    /// The song behind the row, for its artists and its menu.
    pub(super) song: Option<Track>,
    pub(super) action: Action,
}

impl ResultRow {
    fn new(
        title: impl Into<String>,
        detail: impl Into<String>,
        icon: IconName,
        action: Action,
    ) -> Self {
        Self {
            section: action.section(),
            title: title.into(),
            detail: detail.into(),
            icon,
            picture: None,
            duration_ms: 0,
            song: None,
            action,
        }
    }

    fn song(track: &Track) -> Self {
        Self {
            picture: Some(track.thumbnail_url.clone()),
            duration_ms: track.duration_ms,
            song: Some(track.clone()),
            ..Self::new(
                &track.title,
                &track.artist,
                IconName::Music,
                Action::Track(track.id.clone()),
            )
        }
    }

    fn own_playlist(playlist: &Playlist, store: &AppStore) -> Self {
        Self {
            picture: playlist
                .cover_url
                .clone()
                .or_else(|| Some(playlist.tracks.first()?.thumbnail_url.clone())),
            ..Self::new(
                &playlist.name,
                store.t("On this device", "端末のプレイリスト"),
                IconName::ListMusic,
                Action::LocalPlaylist(playlist.id.clone()),
            )
        }
    }

    fn artist(card: &ArtistCard, store: &AppStore) -> Self {
        let kind = store.t("Artist", "アーティスト");
        let facts = card.subtitle.as_deref().map(subtitle).unwrap_or_default();
        Self {
            picture: Some(card.thumbnail_url.clone()),
            ..Self::new(
                &card.name,
                if facts.is_empty() { kind } else { &facts },
                IconName::UserRound,
                Action::Artist(card.id.clone()),
            )
        }
    }

    fn album(card: &AlbumCard, store: &AppStore) -> Self {
        let kind = card
            .release_kind
            .as_deref()
            .unwrap_or(store.t("Album", "アルバム"));
        let detail = [
            card.artist.as_deref().unwrap_or_default(),
            kind,
            card.year.as_deref().unwrap_or_default(),
        ];
        Self {
            picture: Some(card.thumbnail_url.clone()),
            ..Self::new(
                &card.title,
                joined(&detail),
                IconName::DiscAlbum,
                Action::Album(card.id.clone()),
            )
        }
    }

    fn video(video: &VideoItem) -> Self {
        Self {
            picture: Some(video.thumbnail_url.clone()),
            duration_ms: video.duration_ms,
            ..Self::new(
                &video.title,
                &video.channel,
                IconName::Play,
                Action::Video(video.id.clone()),
            )
        }
    }
}

/// Joins what is known and leaves out what is not.
fn joined(parts: &[&str]) -> String {
    let known: Vec<_> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    known.join(" · ")
}

/// What a query puts on screen: its rows and, for a keyword search, the filter chips above them.
pub(super) struct Listing {
    pub(super) rows: Vec<ResultRow>,
    pub(super) chips: Vec<filter::Chip>,
}

impl Listing {
    pub(super) fn of(store: &AppStore) -> Self {
        Self::for_query(store, links::classify(&store.palette_query))
    }

    pub(super) fn for_query(store: &AppStore, link: LinkQuery) -> Self {
        let filter = filter_for(store, &link);
        let mut rows = rows_for_link(store, link);
        let Some(filter) = filter else {
            return Self {
                rows,
                chips: Vec::new(),
            };
        };
        let chips = filter::chips(store, &rows);
        match filter {
            ResultFilter::All => {}
            ResultFilter::Albums => {
                rows = albums(store, true)
                    .map(|card| ResultRow::album(card, store))
                    .collect();
            }
            ResultFilter::Artists => {
                rows = artists(store, true)
                    .map(|card| ResultRow::artist(card, store))
                    .collect();
            }
            _ => {
                rows.retain(|row| filter.shows(row.action.section()));
                for row in &mut rows {
                    row.section = row.action.section();
                }
            }
        }
        Self { rows, chips }
    }
}

/// The filter a query lists under. Only a normal keyword search has one: an empty box and a
/// pasted link list all they have.
pub(super) fn filter_for(store: &AppStore, link: &LinkQuery) -> Option<ResultFilter> {
    (link.is_keywords() && !store.palette_query.trim().is_empty())
        .then(|| ResultFilter::applied(store))
}

pub(super) fn is_match(query: &str, fields: &[&str]) -> bool {
    matches_key(query, &fields.join(" ").to_lowercase())
}

fn matches_key(query: &str, key: &str) -> bool {
    query.split_whitespace().all(|word| key.contains(word))
}

fn track_fields(track: &Track) -> [&str; 3] {
    [
        &track.title,
        &track.artist,
        track.album.as_deref().unwrap_or(""),
    ]
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct LocalLoadPlan {
    pub(super) library: bool,
    pub(super) history: bool,
}

impl LocalLoadPlan {
    pub(super) fn is_empty(self) -> bool {
        !self.library && !self.history
    }
}

#[derive(Default)]
pub(crate) struct PlaylistSearchKeys {
    playlists: RefCell<Rc<PlaylistKeys>>,
    liked: RefCell<Rc<TrackKeys>>,
    history: RefCell<Rc<TrackKeys>>,
    queue: RefCell<Rc<TrackKeys>>,
    library_loaded: Cell<bool>,
    library_loading: Cell<bool>,
    history_loading: Cell<bool>,
}

#[derive(Default)]
struct PlaylistKeys {
    playlists: Vec<PlaylistKey>,
    tracks: Vec<String>,
}

#[derive(Default)]
struct TrackKeys {
    len: usize,
    fingerprint: u64,
    texts: Vec<String>,
}

struct PlaylistKey {
    id: String,
    updated_at: String,
    name: String,
    lower_name: String,
    track_count: usize,
    text: String,
}

fn mix_track_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let step = |hash: u64, word: u64| (hash.rotate_left(5) ^ word).wrapping_mul(K);
    let (chunks, tail) = bytes.as_chunks::<8>();
    for &word in chunks {
        hash = step(hash, u64::from_le_bytes(word));
    }
    for &byte in tail {
        hash = step(hash, u64::from(byte));
    }
    step(hash, bytes.len() as u64)
}

fn tracks_fingerprint(tracks: &[Track]) -> u64 {
    tracks.iter().fold(tracks.len() as u64, |hash, track| {
        let hash = mix_track_bytes(hash, track.id.as_bytes());
        let hash = mix_track_bytes(hash, track.title.as_bytes());
        let hash = mix_track_bytes(hash, track.artist.as_bytes());
        mix_track_bytes(hash, track.album.as_deref().unwrap_or("").as_bytes())
    })
}

fn for_track_slice(slot: &RefCell<Rc<TrackKeys>>, tracks: &[Track]) -> Rc<TrackKeys> {
    let fingerprint = tracks_fingerprint(tracks);
    let mut keys = slot.borrow_mut();
    if keys.len != tracks.len() || keys.fingerprint != fingerprint {
        *keys = Rc::new(TrackKeys {
            len: tracks.len(),
            fingerprint,
            texts: tracks
                .iter()
                .map(|track| track_fields(track).join(" ").to_lowercase())
                .collect(),
        });
    }
    Rc::clone(&keys)
}

impl PlaylistSearchKeys {
    pub(super) fn begin_local_load(&self, has_liked_and_playlists: bool) -> LocalLoadPlan {
        if has_liked_and_playlists {
            self.library_loaded.set(true);
        }
        let library = !self.library_loaded.get() && !self.library_loading.get();
        if library {
            self.library_loading.set(true);
        }
        let history = !self.history_loading.get();
        if history {
            self.history_loading.set(true);
        }
        LocalLoadPlan { library, history }
    }

    pub(super) fn finish_local_load(&self, plan: LocalLoadPlan, library_succeeded: bool) {
        if plan.library {
            self.library_loading.set(false);
            if library_succeeded {
                self.library_loaded.set(true);
            }
        }
        if plan.history {
            self.history_loading.set(false);
        }
    }

    fn for_library(&self, library: &[Playlist]) -> Rc<PlaylistKeys> {
        let mut keys = self.playlists.borrow_mut();
        let same_revision = keys.playlists.len() == library.len()
            && keys.playlists.iter().zip(library).all(|(key, playlist)| {
                key.id == playlist.id
                    && key.updated_at == playlist.updated_at
                    && key.name == playlist.name
                    && key.track_count == playlist.tracks.len()
            });
        if !same_revision {
            *keys = Rc::new(PlaylistKeys {
                playlists: library
                    .iter()
                    .map(|playlist| {
                        let lower_name = playlist.name.to_lowercase();
                        let text = format!("{lower_name} playlist プレイリスト");
                        PlaylistKey {
                            id: playlist.id.clone(),
                            updated_at: playlist.updated_at.clone(),
                            name: playlist.name.clone(),
                            lower_name,
                            track_count: playlist.tracks.len(),
                            text,
                        }
                    })
                    .collect(),
                tracks: library
                    .iter()
                    .flat_map(|playlist| &playlist.tracks)
                    .map(|track| track_fields(track).join(" ").to_lowercase())
                    .collect(),
            });
        }
        keys.clone()
    }

    fn for_liked(&self, liked: &[Track]) -> Rc<TrackKeys> {
        for_track_slice(&self.liked, liked)
    }

    fn for_history(&self, history: &[Track]) -> Rc<TrackKeys> {
        for_track_slice(&self.history, history)
    }

    fn for_queue(&self, queue: &[Track]) -> Rc<TrackKeys> {
        for_track_slice(&self.queue, queue)
    }
}

fn found(store: &AppStore) -> Option<&MusicSearchResults> {
    store.palette_search.music.data()
}

fn top_song(store: &AppStore) -> Option<&Track> {
    match found(store)?.top.as_ref()? {
        MusicSearchTop::Track(track) => Some(track),
        _ => None,
    }
}

/// Matched again on every draw, so the search looks at the latest songs only.
const HISTORY_SEARCHED: usize = 100;

fn matching_tracks<'a>(store: &'a AppStore, query: &'a str) -> impl Iterator<Item = &'a Track> {
    let keys = store.playlist_search_keys.for_library(&store.playlists);
    let liked_keys = store.playlist_search_keys.for_liked(&store.liked);
    let history_slice = &store.history[..store.history.len().min(HISTORY_SEARCHED)];
    let history_keys = store.playlist_search_keys.for_history(history_slice);
    let queue_keys = store
        .playlist_search_keys
        .for_queue(&store.playback.queue.items);
    let liked_tracks = store
        .liked
        .iter()
        .enumerate()
        .filter(move |(index, _)| matches_key(query, &liked_keys.texts[*index]))
        .map(|(_, track)| track);
    let history_tracks = history_slice
        .iter()
        .enumerate()
        .filter(move |(index, _)| matches_key(query, &history_keys.texts[*index]))
        .map(|(_, track)| track);
    let queue_tracks = store
        .playback
        .queue
        .items
        .iter()
        .enumerate()
        .filter(move |(index, _)| matches_key(query, &queue_keys.texts[*index]))
        .map(|(_, track)| track);
    let playlist_tracks = store
        .playlists
        .iter()
        .flat_map(|playlist| &playlist.tracks)
        .enumerate()
        .filter(move |(index, _)| matches_key(query, &keys.tracks[*index]))
        .map(|(_, track)| track);
    liked_tracks
        .chain(history_tracks)
        .chain(queue_tracks)
        .chain(playlist_tracks)
        .chain(found(store).into_iter().flat_map(|found| &found.tracks))
}

pub(super) fn find_track(store: &AppStore, id: &str) -> Option<Track> {
    let query = store.palette_query.to_lowercase();
    top_song(store)
        .into_iter()
        .chain(matching_tracks(store, &query))
        .find(|track| track.id == id)
        .cloned()
}

/// The albums found, best match first. `whole` adds what the search for albums alone found.
pub(super) fn albums(store: &AppStore, whole: bool) -> impl Iterator<Item = &AlbumCard> {
    let mut seen = HashSet::new();
    let found = found(store);
    let best = found.and_then(|found| match &found.top {
        Some(MusicSearchTop::Album(card)) => Some(card),
        _ => None,
    });
    let more = store.palette_search.albums.data().filter(|_| whole);
    best.into_iter()
        .chain(found.into_iter().flat_map(|found| &found.albums))
        .chain(more.into_iter().flatten())
        .filter(move |card| seen.insert(card.id.as_str()))
}

/// The artists found, best match first. `whole` adds what the search for artists alone found.
pub(super) fn artists(store: &AppStore, whole: bool) -> impl Iterator<Item = &ArtistCard> {
    let mut seen = HashSet::new();
    let found = found(store);
    let best = found.and_then(|found| match &found.top {
        Some(MusicSearchTop::Artist(card)) => Some(card),
        _ => None,
    });
    let more = store.palette_search.artists.data().filter(|_| whole);
    best.into_iter()
        .chain(found.into_iter().flat_map(|found| &found.artists))
        .chain(more.into_iter().flatten())
        .filter(move |card| seen.insert(card.id.as_str()))
}

pub(super) fn video_results(store: &AppStore) -> impl Iterator<Item = &VideoItem> {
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
        LinkQuery::Playlist(id) => vec![ResultRow {
            section: Section::Link,
            ..ResultRow::new(
                store.t("Play playlist", "プレイリストを再生"),
                &id,
                IconName::ListMusic,
                Action::CloudPlaylist(id.clone()),
            )
        }],
        LinkQuery::Video(video) => video
            .axes(store.config.youtube_axis_enabled)
            .iter()
            .map(|&axis| {
                ResultRow::new(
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

/// Every row of a query, before a filter narrows them.
fn rows_for_link(store: &AppStore, link: LinkQuery) -> Vec<ResultRow> {
    if !link.is_keywords() {
        return link_rows(store, link);
    }
    let query = store.palette_query.trim().to_lowercase();
    let mut rows = commands(store, &query);
    if query.is_empty() {
        rows.extend(playlists(store, &query));
        rows.extend(themes(store, &query));
        return rows;
    }
    let videos = {
        let mut seen = HashSet::new();
        video_results(store)
            .filter(|video| seen.insert(&video.id))
            .take(VIDEOS)
            .map(ResultRow::video)
            .collect::<Vec<_>>()
    };
    if store.axis == AppAxis::YouTube {
        rows.extend(videos);
        rows.extend(music(store, &query));
    } else {
        rows.extend(own_playlists(store, &query).map(|playlist| ResultRow {
            section: Section::Mine,
            ..ResultRow::own_playlist(playlist, store)
        }));
        rows.extend(music(store, &query));
        rows.extend(videos);
    }
    rows.extend(themes(store, &query));
    rows
}

fn music(store: &AppStore, query: &str) -> Vec<ResultRow> {
    let top = found(store)
        .and_then(|found| found.top.as_ref())
        .map(|top| ResultRow {
            section: Section::Top,
            ..match top {
                MusicSearchTop::Artist(card) => ResultRow::artist(card, store),
                MusicSearchTop::Album(card) => ResultRow::album(card, store),
                MusicSearchTop::Track(track) => ResultRow::song(track),
            }
        });
    let best = top.as_ref().map(|row| row.action.clone());
    let other = |row: &ResultRow| Some(&row.action) != best.as_ref();

    let mut seen = HashSet::new();
    let songs = matching_tracks(store, query)
        .filter(|track| seen.insert(&track.id))
        .take(SONGS)
        .map(ResultRow::song)
        .filter(other);
    let mut rows: Vec<_> = songs.collect();
    rows.extend(
        albums(store, false)
            .map(|card| ResultRow::album(card, store))
            .filter(other),
    );
    rows.extend(
        artists(store, false)
            .map(|card| ResultRow::artist(card, store))
            .filter(other),
    );
    rows.extend(playlists(store, query));
    rows.splice(0..0, top);
    rows
}

/// Playlists on this device whose name begins with the query. The listener knows them by name,
/// so on the music side they come before everything that has to be searched for.
fn own_playlists<'a>(store: &'a AppStore, query: &'a str) -> impl Iterator<Item = &'a Playlist> {
    let first = store.axis == AppAxis::Music && !query.is_empty();
    let keys = store.playlist_search_keys.for_library(&store.playlists);
    store
        .playlists
        .iter()
        .enumerate()
        .filter(move |(index, _)| first && keys.playlists[*index].lower_name.starts_with(query))
        .map(|(_, playlist)| playlist)
        .take(OWN_PLAYLISTS)
}

fn playlists(store: &AppStore, query: &str) -> Vec<ResultRow> {
    let keys = store.playlist_search_keys.for_library(&store.playlists);
    let first: HashSet<_> = own_playlists(store, query).map(|own| &own.id).collect();
    let local = store
        .playlists
        .iter()
        .zip(&keys.playlists)
        .filter(|(playlist, key)| matches_key(query, &key.text) && !first.contains(&playlist.id))
        .map(|(playlist, _)| playlist)
        .take(PLAYLISTS)
        .map(|playlist| ResultRow::own_playlist(playlist, store));
    let cloud = found(store)
        .into_iter()
        .flat_map(|found| &found.playlists)
        .take(PLAYLISTS)
        .map(|playlist| ResultRow {
            picture: Some(playlist.thumbnail_url.clone()),
            ..ResultRow::new(
                &playlist.title,
                playlist
                    .subtitle
                    .as_deref()
                    .map_or_else(|| "YouTube Music".to_owned(), subtitle),
                IconName::ListMusic,
                Action::CloudPlaylist(playlist.id.clone()),
            )
        });
    local.chain(cloud).collect()
}

fn themes(store: &AppStore, query: &str) -> Vec<ResultRow> {
    THEME_REGISTRY
        .iter()
        .filter(|theme| {
            is_match(
                query,
                &[theme.id, theme.name_en, theme.name_ja, "theme テーマ"],
            )
        })
        .map(|theme| {
            ResultRow::new(
                theme.name(store.locale),
                store.t("Switch theme", "テーマを切り替え"),
                IconName::Palette,
                Action::Theme(theme.id),
            )
        })
        .collect()
}

fn commands(store: &AppStore, query: &str) -> Vec<ResultRow> {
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
            IconName::Bot,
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
            IconName::Languages,
            ControlAction::ToggleTalkTranslate,
        ),
    ];
    let mut rows: Vec<_> = actions
        .into_iter()
        .filter(|(en, ja, keywords, ..)| is_match(query, &[en, ja, keywords]))
        .map(|(en, ja, _, icon, action)| {
            ResultRow::new(store.t(en, ja), "", icon, Action::Control(action))
        })
        .collect();
    if let Some(target) = store.next_climax_jump() {
        let (en, ja) = if target.kind == WaveformSectionKind::Drop {
            ("Jump to Drop", "ドロップへジャンプ")
        } else {
            ("Jump to Chorus", "サビへジャンプ")
        };
        let keywords = "jump chorus drop climax hook peak seek サビ ドロップ クライマックス 盛り上がり ジャンプ";
        if is_match(query, &[en, ja, keywords]) {
            rows.push(ResultRow::new(
                store.t(en, ja),
                format_mmss(target.start_ms),
                IconName::FastForward,
                Action::JumpToClimax,
            ));
        }
    }
    let (en, ja) = ("Cycle waveform & particles", "波形と粒子の演出を切り替え");
    let keywords = "cycle waveform fx mode animation motion dynamic subtle off cover particles \
                    波形演出モード切替 ジャケット カバー 粒子 光の粒";
    let (mode_en, mode_ja) =
        crate::views::settings::waveform_fx_mode_labels(store.config.waveform_fx_mode);
    if is_match(query, &[en, ja, keywords, mode_en, mode_ja]) {
        rows.push(ResultRow::new(
            store.t(en, ja),
            store.t(mode_en, mode_ja),
            IconName::AudioWaveform,
            Action::CycleWaveformFx,
        ));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_search_reuses_prepared_text_until_the_library_changes() {
        let (_runtime, mut store) = crate::state::tests::test_store();
        store.playlists.push(Playlist {
            id: "list".into(),
            name: "Library".into(),
            description: None,
            cover_url: None,
            tracks: (0..1000)
                .map(|index| Track {
                    id: index.to_string(),
                    title: "A Song".into(),
                    ..Default::default()
                })
                .collect(),
            created_at: "first".into(),
            updated_at: "first".into(),
        });
        let keys = store.playlist_search_keys.for_library(&store.playlists);
        assert_eq!(matching_tracks(&store, "absent").count(), 0);
        assert!(Rc::ptr_eq(
            &keys,
            &store.playlist_search_keys.for_library(&store.playlists)
        ));

        store.playlists[0].updated_at = "second".into();
        store.playlists[0].tracks[999].title = "New Song".into();
        assert_eq!(
            matching_tracks(&store, "new song").next().unwrap().id,
            "999"
        );
        assert!(!Rc::ptr_eq(
            &keys,
            &store.playlist_search_keys.for_library(&store.playlists)
        ));
    }

    #[test]
    fn liked_and_history_search_keys_memoize_across_steady_frames_and_cap_history_window() {
        let (_runtime, mut store) = crate::state::tests::test_store();
        store.liked = (0..10_000)
            .map(|index| Track {
                id: format!("liked-{index}"),
                title: format!("Liked Song {index}"),
                artist: "YOASOBI".into(),
                album: Some("THE BOOK".into()),
                ..Default::default()
            })
            .collect();
        store.history = (0..150)
            .map(|index| Track {
                id: format!("hist-{index}"),
                title: format!("History Track {index}"),
                artist: "Yorushika".into(),
                ..Default::default()
            })
            .collect();

        let liked_first = store.playlist_search_keys.for_liked(&store.liked);
        let history_first = store
            .playlist_search_keys
            .for_history(&store.history[..HISTORY_SEARCHED]);
        assert_eq!(
            matching_tracks(&store, "yoasobi 9999").next().unwrap().id,
            "liked-9999"
        );
        assert_eq!(
            matching_tracks(&store, "yorushika 99").next().unwrap().id,
            "hist-99"
        );
        assert!(matching_tracks(&store, "yorushika 120").next().is_none());
        assert!(Rc::ptr_eq(
            &liked_first,
            &store.playlist_search_keys.for_liked(&store.liked)
        ));
        assert!(Rc::ptr_eq(
            &history_first,
            &store
                .playlist_search_keys
                .for_history(&store.history[..HISTORY_SEARCHED])
        ));

        store.liked[0].is_cached = true;
        assert!(Rc::ptr_eq(
            &liked_first,
            &store.playlist_search_keys.for_liked(&store.liked)
        ));

        store.liked[5_000].title = "Unique Midnight Anthem".into();
        assert_eq!(
            matching_tracks(&store, "midnight anthem")
                .next()
                .unwrap()
                .id,
            "liked-5000"
        );
        assert!(!Rc::ptr_eq(
            &liked_first,
            &store.playlist_search_keys.for_liked(&store.liked)
        ));
    }
}
