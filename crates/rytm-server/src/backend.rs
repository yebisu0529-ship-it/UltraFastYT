//! Backend abstraction for `rytm-server`.
//!
//! [`RytmBackend`] is a single async trait covering every operation of the API contract in
//! `docs/API_CONTRACT.md`. The HTTP layer in this crate speaks only to this trait, which is
//! what lets `rytm-server` compile and test 100% independently during Wave 1 (with
//! [`crate::MockBackend`]) while Wave 2 implements the trait over `rytm_innertube`,
//! `rytm_audio`, `rytm_db` and `rytm_services`.
//!
//! All methods take owned parameters and return boxed futures (no `async-trait` dependency),
//! so implementors only ever need `Send + Sync + 'static` state.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use rytm_core::{ApplyHardwareSetupRequest, HardwareDiagnosis};
use rytm_core::{
    AccountStatus, AdaptivePalette, AlbumPage, AppAxis, AppConfig, ApprovePlaylistProposalRequest,
    ApprovePlaylistProposalResponse, ArtistPage, AudioDeviceInfo, CacheSummary, CatalogCard, CatalogMore, ChannelSubscription,
    ChannelVideosPage, ChordChartUpdate, DiscoveryFeed, EqSettings, HiddenRecommendation,
    ListeningStats, LyricsBundle, MusicChartsData, MusicHomeData, MusicHomeSection, MusicSearchResults,
    MusicShelfPlaylist, PlaybackSnapshot, Playlist, PlaylistProposal, PopularMix,
    ProposePlaylistRequest, QueueState, SheetSageStatus, SleepTimerStatus, SponsorSegment,
    TalkTranslateRequest, TalkTranslateResponse, TalkTranslateStatus, Track, UpdateStatus,
    VideoDetails, VideoItem, VideoProgressItem, VideoStreamCatalog, WaveformUpdate, YouTubeComment,
    YouTubeHomeData,
};
use serde::{Deserialize, Serialize};

/// Boxed, `Send` future returned by every [`RytmBackend`] operation.
pub type BoxedFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Result alias used throughout the backend trait.
pub type BackendResult<T> = Result<T, BackendError>;

/// Errors a backend can produce, mapped onto HTTP status codes by the router.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The YouTube (`ryt`) axis is compiled out or disabled in config -> HTTP 403.
    #[error("youtube_axis_disabled")]
    YoutubeDisabled,
    /// A requested resource does not exist -> HTTP 404.
    #[error("not found: {0}")]
    NotFound(String),
    /// Malformed request against the backend -> HTTP 400.
    #[error("bad request: {0}")]
    BadRequest(String),
    /// An upstream (YouTube/Invidious) fetch failed -> HTTP 502.
    #[error("upstream error: {0}")]
    Upstream(String),
    /// Anything else -> HTTP 500.
    #[error("internal error: {0}")]
    Internal(String),
}

impl BackendError {
    /// Shorthand for [`BackendError::NotFound`].
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound(what.into())
    }

    /// Shorthand for [`BackendError::BadRequest`].
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::BadRequest(message.into())
    }

    /// Shorthand for [`BackendError::Internal`].
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }
}

impl axum::response::IntoResponse for BackendError {
    fn into_response(self) -> axum::response::Response {
        use axum::{Json, http::StatusCode};

        let status = match &self {
            Self::YoutubeDisabled => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        // The contract pins the exact body for the YouTube-axis-disabled case.
        let error = match &self {
            Self::YoutubeDisabled => "youtube_axis_disabled".to_string(),
            other => other.to_string(),
        };
        (status, Json(serde_json::json!({ "error": error }))).into_response()
    }
}

/// Resolved playback URL for one media item, produced by [`RytmBackend::resolve_stream`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamResolution {
    /// Direct upstream media URL (googlevideo, Invidious proxy, or local file URL).
    pub url: String,
    /// MIME type of the container, e.g. `audio/mp4`, `audio/webm`, `video/mp4`.
    pub mime_type: String,
    /// Total size in bytes when the upstream advertises it.
    pub content_length: Option<u64>,
    /// Nominal bitrate in bits per second.
    pub bitrate: u64,
    /// Primary codec, e.g. `aac`, `opus`, `h264`.
    pub codec: String,
    /// `true` for the video (`ryt`) axis, `false` for audio (`rytm`).
    pub is_video: bool,
    /// Selected YouTube format `itag`, if known.
    #[serde(default)]
    pub itag: Option<u32>,
    /// `true` when the resolved URL is an HLS manifest rather than a direct byte stream.
    #[serde(default)]
    pub is_hls: bool,
    /// Upstream `User-Agent` header required when proxying this stream URL.
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// Current audio output device selection and available hardware endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AudioOutputState {
    pub active_device: String,
    pub exclusive_active: bool,
    pub devices: Vec<AudioDeviceInfo>,
}

/// One FFT frame delivered over `/ws` as `WsEvent::Spectrum`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectrumFrame {
    /// 64 normalized band magnitudes in `[0.0, 1.0]`.
    pub bands: Vec<f32>,
    /// Peak band magnitude.
    pub peak: f32,
    /// Playback position the frame corresponds to.
    pub position_ms: u64,
}

/// Body of `POST /api/auth/sign-in` — result of the official YouTube Music login flow.
///
/// `mode` is `"webview"` when an isolated WebView2 login window was opened (desktop builds)
/// and `"web_hint"` when the caller is only handed a URL to open (`--web` / headless builds).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignInResponse {
    /// Whether the official account session is usable after the flow returned.
    pub ok: bool,
    /// How the flow was carried out: `"webview"` or `"web_hint"`.
    pub mode: String,
    /// Human-readable status the UI can surface directly.
    pub message: String,
}

/// Body of `POST /api/player/play`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PlayRequest {
    /// Track to play on the music axis.
    pub track: Option<Track>,
    /// Video item to play on the YouTube axis.
    pub video: Option<VideoItem>,
    /// Play by id only (backend resolves the item itself).
    pub video_id: Option<String>,
    /// Force an axis; defaults are derived from what was supplied.
    pub axis: Option<AppAxis>,
    /// Start position in milliseconds.
    pub position_ms: Option<u64>,
    /// Append to the queue instead of replacing it.
    pub append_queue: Option<bool>,
}

/// Body of `POST /api/player/queue`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EnqueueRequest {
    /// Tracks appended to the queue.
    pub tracks: Vec<Track>,
    /// Jump to the first appended track immediately.
    pub play_now: Option<bool>,
    /// With `play_now`, the position in `tracks` that plays first. The tracks before it stay
    /// in the queue as already passed.
    #[serde(default)]
    pub start_index: Option<usize>,
    /// Toggle shuffle.
    pub shuffle: Option<bool>,
    /// Override repeat mode.
    pub repeat: Option<rytm_core::RepeatMode>,
    /// Toggle radio autoplay.
    pub autoplay_radio: Option<bool>,
    /// With `play_now`, what [`RytmBackend::begin_pick`] gave out at the click. When the
    /// listener has picked something else since, nothing changes.
    #[serde(skip)]
    pub pick: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct SyncPositionRequest {
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub buffered_ms: Option<u64>,
    pub is_playing: Option<bool>,
}

/// Playlist export container formats supported by `GET /api/library/playlists/:id/export`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Extended M3U playlist (`audio/x-mpegurl`).
    M3u8,
    /// The raw playlist serialized as JSON (`application/json`).
    Json,
}

impl ExportFormat {
    /// Canonical query/extension string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::M3u8 => "m3u8",
            Self::Json => "json",
        }
    }

    /// Content type used for the export download.
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::M3u8 => "audio/x-mpegurl",
            Self::Json => "application/json",
        }
    }
}

impl std::str::FromStr for ExportFormat {
    type Err = BackendError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "m3u8" | "m3u" => Ok(Self::M3u8),
            "json" => Ok(Self::Json),
            other => Err(BackendError::bad_request(format!(
                "unknown export format: {other}"
            ))),
        }
    }
}

/// Every operation `docs/API_CONTRACT.md` exposes, expressed once, transport-free.
///
/// # Wave 2 note
/// Implement this trait for a struct that owns the real engines (e.g. `Arc<rytm_innertube::Client>`,
/// `Arc<rytm_audio::Player>`, `Arc<rytm_db::Database>`), wrap it in `Arc<dyn RytmBackend>` and hand
/// it to [`crate::ServerState::new`] — no changes to `rytm-server` are required.
pub trait RytmBackend: Send + Sync + 'static {
    fn app_version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }

    fn update_status(&self) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    fn update_check(
        &self,
        _include_prereleases: Option<bool>,
    ) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    fn update_apply(
        &self,
        _version: Option<String>,
        _include_prereleases: Option<bool>,
    ) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    // ---------------------------------------------------------------- health & settings
    /// Current process RAM usage in MiB (surfaced by `/api/health`).
    fn ram_mb(&self) -> BoxedFut<'_, BackendResult<f32>>;
    /// Whether the binary was compiled with the `rustyoutube` feature.
    fn rustyoutube_compiled(&self) -> BoxedFut<'_, BackendResult<bool>>;
    /// Whether this shell can change the playback engine without restarting.
    fn can_switch_audio_engine(&self) -> bool {
        false
    }
    /// Load the persisted [`AppConfig`].
    fn get_config(&self) -> BoxedFut<'_, BackendResult<AppConfig>>;
    /// `POST /api/system/logs/open` -> shows the folder with the log files in the file manager.
    fn open_log_folder(&self) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    fn hardware_diagnosis(&self) -> BoxedFut<'_, BackendResult<HardwareDiagnosis>>;

    fn apply_hardware_setup(
        &self,
        req: ApplyHardwareSetupRequest,
    ) -> BoxedFut<'_, BackendResult<AppConfig>>;
    /// Persist and return a new [`AppConfig`].
    fn update_config(&self, config: AppConfig) -> BoxedFut<'_, BackendResult<AppConfig>>;

    // ------------------------------------------------- theme / wallpaper & axis switching
    /// `POST /api/theme/wallpaper` (raw bytes) — store wallpaper bytes with their MIME type.
    ///
    /// Returns a source descriptor for the stored wallpaper (e.g. `"memory"` for an
    /// in-memory store, a file path for a disk-backed one).
    fn save_wallpaper_bytes(
        &self,
        bytes: Vec<u8>,
        content_type: String,
    ) -> BoxedFut<'_, BackendResult<String>> {
        let _ = (bytes, content_type);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/theme/wallpaper` (`{"path": ...}`) — import a wallpaper from a local
    /// file path. Returns the source descriptor (typically the resolved path).
    fn save_wallpaper_from_path(&self, path: String) -> BoxedFut<'_, BackendResult<String>> {
        let _ = path;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/theme/wallpaper` — the stored wallpaper bytes plus their full
    /// `Content-Type` value.
    fn load_wallpaper(&self) -> BoxedFut<'_, BackendResult<(Vec<u8>, String)>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `DELETE /api/theme/wallpaper` — remove the stored wallpaper (idempotent).
    fn delete_wallpaper(&self) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/axis` — switch the active [`AppAxis`] without otherwise touching
    /// playback state.
    fn switch_axis(&self, axis: AppAxis) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        let _ = axis;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    // ------------------------------------------- official YouTube Music account & cloud library
    /// `GET /api/auth/status` -> current official YouTube Music account state.
    fn auth_status(&self) -> BoxedFut<'_, BackendResult<AccountStatus>>;
    /// `POST /api/auth/sign-in` -> starts the official sign-in flow.
    fn auth_sign_in(&self) -> BoxedFut<'_, BackendResult<SignInResponse>>;
    /// `POST /api/auth/sign-out` -> clears the stored session; returns the signed-out status.
    fn auth_sign_out(&self) -> BoxedFut<'_, BackendResult<AccountStatus>>;
    /// `GET /api/music/cloud/liked` -> tracks liked on the official account.
    fn music_cloud_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>>;
    /// `GET /api/music/cloud/playlists` -> cloud shelf playlists of the official account.
    fn music_cloud_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<MusicShelfPlaylist>>>;
    /// `GET /api/music/cloud/history` -> official account watch history.
    fn music_cloud_history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>>;

    // ---------------------------------------------------------------- music axis
    /// `GET /api/music/home` payload.
    fn music_home(&self) -> BoxedFut<'_, BackendResult<MusicHomeData>>;

    fn hidden_recommendations(&self) -> BoxedFut<'_, BackendResult<Vec<HiddenRecommendation>>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    fn set_recommendation_hidden(
        &self,
        _track: HiddenRecommendation,
        _hidden: bool,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/music/charts?country=..` payload.
    fn music_charts(&self, country: String) -> BoxedFut<'_, BackendResult<MusicChartsData>>;
    /// `GET /api/music/charts?country=..&genre=..&genre_params=..` payload.
    fn music_genre_charts(
        &self,
        country: String,
        genre: String,
        genre_params: Option<String>,
    ) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        let _ = (genre, genre_params);
        self.music_charts(country)
    }
    /// `GET /api/music/search?q=..&filter=..` payload.
    fn music_search(
        &self,
        query: String,
        filter: String,
    ) -> BoxedFut<'_, BackendResult<MusicSearchResults>>;
    /// `GET /api/music/radio/:id` -> radio tracks seeded from the given media id.
    fn music_radio(&self, id: String) -> BoxedFut<'_, BackendResult<Vec<Track>>>;
    /// `GET /api/music/playlist/:id` payload.
    fn music_playlist(&self, id: String) -> BoxedFut<'_, BackendResult<Playlist>>;
    /// `GET /api/music/artist?id=..&name=..`. A name without an ID opens the best match.
    fn music_artist(
        &self,
        id: Option<String>,
        name: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ArtistPage>> {
        let _ = (id, name);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/music/artist/releases?id=..&params=..` -> the rest of an artist shelf.
    fn music_artist_releases(
        &self,
        more: CatalogMore,
    ) -> BoxedFut<'_, BackendResult<Vec<CatalogCard>>> {
        let _ = more;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/music/album/:id` payload (`MPREb_…`).
    fn music_album(&self, id: String) -> BoxedFut<'_, BackendResult<AlbumPage>> {
        let _ = id;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/music/home/personal` -> shelves built from what was heard on this device.
    fn music_home_personal(&self) -> BoxedFut<'_, BackendResult<Vec<MusicHomeSection>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// The listener just picked something that has to be loaded before it can play. Handing
    /// the pick on in [`EnqueueRequest::pick`] keeps a slow answer from replacing something
    /// they picked later. Whatever plays at once counts as a pick by itself.
    fn begin_pick(&self) -> u64 {
        0
    }
    /// `POST /api/player/radio` -> plays the track and lets similar music follow it.
    fn start_radio(&self, track: Track) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        let _ = track;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `PUT /api/player/autoplay` -> saves whether similar music follows the queue.
    fn set_autoplay(&self, on: bool) -> BoxedFut<'_, BackendResult<QueueState>> {
        let _ = on;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/music/palette/:id?url=..` -> adaptive palette derived from artwork.
    fn palette_for_url(
        &self,
        id: String,
        url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<AdaptivePalette>>;
    /// `GET /api/music/discover?mode=..&mood=..&new_artists_only=..&reroll=..`.
    fn music_discover(
        &self,
        mode: String,
        mood: Option<String>,
        new_artists_only: bool,
        reroll: u64,
    ) -> BoxedFut<'_, BackendResult<DiscoveryFeed>> {
        let _ = (mood, new_artists_only, reroll);
        Box::pin(async move {
            Ok(DiscoveryFeed {
                mode,
                ..Default::default()
            })
        })
    }
    /// `GET /api/music/mixes?mood=..&country=..`.
    fn music_mixes(
        &self,
        mood: Option<String>,
        country: String,
    ) -> BoxedFut<'_, BackendResult<Vec<PopularMix>>> {
        let _ = (mood, country);
        Box::pin(async { Ok(Vec::new()) })
    }

    // ---------------------------------------------------------------- youtube axis
    /// `GET /api/youtube/search?q=..&hide_shorts=..`.
    fn youtube_search(
        &self,
        query: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>>;
    /// `GET /api/youtube/video/:id`.
    fn youtube_video(&self, id: String) -> BoxedFut<'_, BackendResult<VideoDetails>>;
    /// `GET /api/youtube/subscriptions`.
    fn youtube_subscriptions(&self) -> BoxedFut<'_, BackendResult<Vec<ChannelSubscription>>>;
    /// `POST /api/youtube/subscriptions` (upsert) returning the stored subscription.
    fn youtube_subscribe(
        &self,
        channel_id: String,
        name: String,
        avatar_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ChannelSubscription>>;
    /// `DELETE /api/youtube/subscriptions/:channel_id` (idempotent).
    fn youtube_unsubscribe(&self, channel_id: String) -> BoxedFut<'_, BackendResult<()>>;
    /// `GET /api/youtube/subscriptions/feed`.
    fn youtube_feed(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>>;
    /// `GET /api/youtube/watch-later`.
    fn youtube_watch_later(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>>;
    /// `POST /api/youtube/watch-later`.
    fn youtube_add_watch_later(&self, item: VideoItem) -> BoxedFut<'_, BackendResult<()>>;
    /// `DELETE /api/youtube/watch-later/:id` (idempotent).
    fn youtube_remove_watch_later(&self, id: String) -> BoxedFut<'_, BackendResult<()>>;
    /// `GET /api/youtube/home`.
    fn youtube_home(&self, hide_shorts: bool) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        let _ = hide_shorts;
        Box::pin(async { Ok(YouTubeHomeData::default()) })
    }
    /// `GET /api/youtube/home?continuation=..` — fetch the next home page for a
    /// continuation token previously handed out by [`RytmBackend::youtube_home`].
    fn youtube_home_continuation(
        &self,
        token: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        let _ = (token, hide_shorts);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/youtube/streams/:id`.
    fn youtube_streams(&self, id: String) -> BoxedFut<'_, BackendResult<VideoStreamCatalog>> {
        Box::pin(async move {
            Ok(VideoStreamCatalog {
                video_id: id,
                ..Default::default()
            })
        })
    }
    /// `GET /api/youtube/captions/:id?lang=..`.
    fn youtube_captions(
        &self,
        id: String,
        lang: Option<String>,
    ) -> BoxedFut<'_, BackendResult<String>> {
        let _ = (id, lang);
        Box::pin(async { Ok("WEBVTT\n\n".to_string()) })
    }
    /// `GET /api/youtube/talk-translate/status`.
    fn youtube_talk_translate_status(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/youtube/talk-translate/start`.
    fn youtube_talk_translate_start(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/youtube/talk-translate/stop`.
    fn youtube_talk_translate_stop(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/youtube/talk-translate/translate`.
    fn youtube_talk_translate(
        &self,
        req: TalkTranslateRequest,
    ) -> BoxedFut<'_, BackendResult<TalkTranslateResponse>> {
        let _ = req;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/youtube/comments/:id?limit=..`.
    fn youtube_comments(
        &self,
        id: String,
        limit: usize,
    ) -> BoxedFut<'_, BackendResult<Vec<YouTubeComment>>> {
        let _ = (id, limit);
        Box::pin(async { Ok(Vec::new()) })
    }
    /// `GET /api/youtube/channel/:channel_id/videos`.
    fn youtube_channel_videos(
        &self,
        channel_id: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<ChannelVideosPage>> {
        let _ = hide_shorts;
        Box::pin(async move {
            Ok(ChannelVideosPage {
                channel_id,
                ..Default::default()
            })
        })
    }
    /// Local resume items, most recently watched first.
    fn youtube_continue_watching(&self) -> BoxedFut<'_, BackendResult<Vec<(VideoItem, u64)>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// `GET /api/youtube/progress`.
    fn youtube_list_progress(&self) -> BoxedFut<'_, BackendResult<Vec<VideoProgressItem>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// `POST /api/youtube/progress`.
    fn youtube_save_progress(
        &self,
        video_id: String,
        position_ms: u64,
        duration_ms: u64,
    ) -> BoxedFut<'_, BackendResult<Option<VideoProgressItem>>> {
        let _ = (video_id, position_ms, duration_ms);
        Box::pin(async { Ok(None) })
    }

    // ---------------------------------------------------------------- audio output devices
    /// `GET /api/audio/devices`.
    fn audio_devices(&self) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        Box::pin(async { Ok(AudioOutputState::default()) })
    }
    /// `POST /api/audio/retry`. Retry a missing output without editing the saved preference.
    fn retry_audio_output(&self) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        self.audio_devices()
    }
    /// `POST /api/audio/output`.
    fn set_audio_output(
        &self,
        device_id: Option<String>,
        exclusive: bool,
    ) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        let _ = (device_id, exclusive);
        Box::pin(async { Ok(AudioOutputState::default()) })
    }

    // ---------------------------------------------------------------- player / queue / handoff
    /// `GET /api/player/state`.
    fn snapshot(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;

    fn copilot_snapshot(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async { Err(BackendError::not_found("Copilot readings are unavailable")) })
    }
    /// `POST /api/player/play`.
    fn play(&self, request: PlayRequest) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/pause`.
    fn pause(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// Pauses only while `video_id` is the video in the player, and returns the player as it
    /// is afterwards. The check and the pause are one step. A caller that reads the player
    /// first and pauses second can pause the video that started in between.
    fn pause_video(&self, video_id: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/resume`.
    fn resume(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/next`.
    fn next(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/prev`.
    fn prev(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/queue/jump` — jump playback to `index` in the existing queue.
    fn play_queue_index(&self, index: usize) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        self.play_queue_index_at(index, None)
    }
    fn play_queue_index_at(
        &self,
        _index: usize,
        _revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async { Err(BackendError::internal("play_queue_index unsupported")) })
    }
    /// `POST /api/player/seek`.
    fn seek(&self, position_ms: u64) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    fn sync_position(&self, request: SyncPositionRequest) -> BoxedFut<'_, BackendResult<()>> {
        let _ = request;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/player/volume` — `None` fields keep their current value.
    fn set_volume(
        &self,
        volume: Option<f32>,
        muted: Option<bool>,
        playback_rate: Option<f32>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/eq`.
    fn set_eq(&self, eq: EqSettings) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `POST /api/player/ab-loop` — `clear` removes the loop.
    fn set_ab_loop(
        &self,
        a_ms: Option<u64>,
        b_ms: Option<u64>,
        clear: bool,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// `GET /api/player/queue`.
    fn get_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>>;
    /// `POST /api/player/queue`.
    fn enqueue(&self, request: EnqueueRequest) -> BoxedFut<'_, BackendResult<QueueState>>;
    fn play_next(&self, track: Track) -> BoxedFut<'_, BackendResult<QueueState>> {
        let _ = track;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `PUT /api/player/queue` — move the item at `from_index` to `to_index`.
    fn reorder_queue(
        &self,
        from_index: usize,
        to_index: usize,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        self.reorder_queue_at(from_index, to_index, None)
    }
    fn reorder_queue_at(
        &self,
        _from_index: usize,
        _to_index: usize,
        _revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async { Err(BackendError::not_found("reorder_queue unsupported")) })
    }
    /// `DELETE /api/player/queue/:index`.
    fn remove_queue_item(&self, index: usize) -> BoxedFut<'_, BackendResult<QueueState>> {
        self.remove_queue_item_at(index, None)
    }
    /// A revision guards an index from a stale list, even for duplicate song IDs.
    fn remove_queue_item_at(
        &self,
        index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        let _ = (index, revision);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/player/queue/undo` — restore the latest removal without changing playback.
    fn undo_queue_removal(&self, revision: u64) -> BoxedFut<'_, BackendResult<QueueState>> {
        let _ = revision;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `DELETE /api/player/queue` — drop every queued item and clear `current_index`.
    fn clear_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/handoff` — move playback between the music and YouTube axes.
    fn handoff(
        &self,
        to_axis: AppAxis,
        media_id: Option<String>,
        position_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>>;
    /// One spectrum frame; polled by `/ws` while playback is running.
    fn spectrum(&self) -> BoxedFut<'_, BackendResult<SpectrumFrame>>;
    /// Whether this backend pushes `WsEvent::Spectrum` frames itself.
    fn broadcasts_spectrum(&self) -> bool {
        false
    }
    /// `POST /api/player/prefetch`.
    fn prefetch_media(&self, id: String, is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        let _ = (id, is_video);
        Box::pin(async { Ok(()) })
    }
    /// `POST /api/player/video-ended`.
    fn video_ended(
        &self,
        media_id: String,
        sync_epoch: u64,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        let _ = (media_id, sync_epoch);
        Box::pin(async move { self.snapshot().await })
    }
    /// `GET /api/player/sleep-timer`.
    fn sleep_timer_status(&self) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        Box::pin(async { Ok(SleepTimerStatus::default()) })
    }
    /// `POST /api/player/sleep-timer`.
    fn set_sleep_timer(
        &self,
        mode: String,
        minutes: Option<u32>,
    ) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        let _ = (mode, minutes);
        Box::pin(async { Ok(SleepTimerStatus::default()) })
    }
    /// `POST /api/player/play-file`.
    fn play_local_file(&self, path: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        let _ = path;
        Box::pin(async {
            Err(BackendError::bad_request(
                "local file playback not implemented",
            ))
        })
    }

    // ---------------------------------------------------------------- library / services / cache
    /// `GET /api/library/liked`.
    fn list_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>>;
    /// `POST /api/library/liked` — returns the new liked state of the track.
    fn toggle_like(&self, track: Track) -> BoxedFut<'_, BackendResult<bool>>;
    /// `POST /api/library/liked` with `liked` — likes the track or takes the like away,
    /// whatever another client did in the meantime.
    fn set_liked(&self, track: Track, liked: bool) -> BoxedFut<'_, BackendResult<()>>;
    /// `GET /api/library/playlists`.
    fn list_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<Playlist>>>;
    /// `POST /api/library/playlists`.
    fn create_playlist(
        &self,
        name: String,
        description: Option<String>,
        tracks: Vec<Track>,
    ) -> BoxedFut<'_, BackendResult<Playlist>>;
    /// `POST /api/library/playlists/:id/tracks`.
    fn add_playlist_track(
        &self,
        playlist_id: String,
        track: Track,
    ) -> BoxedFut<'_, BackendResult<Playlist>>;
    /// `DELETE /api/library/playlists/:id/tracks/:track_id?place=..` — remove one track from
    /// a playlist and return the updated playlist. `place` counts from the top and tells
    /// copies of one song apart. When another song is there by now, the answer is
    /// `playlist_changed` and nothing is removed.
    fn remove_playlist_track(
        &self,
        playlist_id: String,
        track_id: String,
        place: Option<usize>,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        let _ = (playlist_id, track_id, place);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `DELETE /api/library/playlists/:id`.
    fn delete_playlist(&self, playlist_id: String) -> BoxedFut<'_, BackendResult<()>>;
    /// `GET /api/library/playlists/:id/export?format=..` -> rendered document.
    fn export_playlist(
        &self,
        playlist_id: String,
        format: ExportFormat,
    ) -> BoxedFut<'_, BackendResult<String>>;
    /// `GET /api/library/history`.
    fn history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>>;
    /// `GET /api/library/stats`.
    fn stats(&self) -> BoxedFut<'_, BackendResult<ListeningStats>>;
    /// `GET /api/library/cache`.
    fn cache_summary(&self) -> BoxedFut<'_, BackendResult<CacheSummary>>;
    /// `DELETE /api/library/cache` — evicts everything and reports the emptied cache.
    fn clear_cache(&self) -> BoxedFut<'_, BackendResult<CacheSummary>>;
    /// `GET /api/lyrics/:id?title=..&artist=..&duration_ms=..`.
    fn lyrics(
        &self,
        id: String,
        title: Option<String>,
        artist: Option<String>,
        duration_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>>;
    /// `GET /api/lyrics/:id?refresh=true&title=..&artist=..&duration_ms=..`.
    fn refresh_lyrics(
        &self,
        id: String,
        title: Option<String>,
        artist: Option<String>,
        duration_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        self.lyrics(id, title, artist, duration_ms)
    }
    /// `PUT /api/lyrics/:id/instrumental`.
    fn set_lyrics_instrumental(
        &self,
        _track_id: String,
        _instrumental: bool,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/lyrics/:id/offset`.
    fn get_lyrics_offset(&self, _track_id: String) -> BoxedFut<'_, BackendResult<i64>> {
        Box::pin(async { Ok(0) })
    }
    /// `PUT /api/lyrics/:id/offset`.
    fn set_lyrics_offset(
        &self,
        _track_id: String,
        _offset_ms: i64,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async { Ok(()) })
    }
    /// `GET /api/tracks/{id}/waveform` — return the precomputed waveform map for `track_id`, if any.
    fn track_waveform(
        &self,
        _track_id: String,
    ) -> BoxedFut<'_, BackendResult<Option<WaveformUpdate>>> {
        Box::pin(async { Ok(None) })
    }
    /// `GET /api/tracks/{id}/chord-chart?transcribe=..`.
    fn track_chord_chart(
        &self,
        _track_id: String,
        _transcribe: bool,
    ) -> BoxedFut<'_, BackendResult<Option<ChordChartUpdate>>> {
        Box::pin(async { Ok(None) })
    }
    /// `GET /api/sheetsage/status`.
    fn sheetsage_status(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/sheetsage/start`.
    fn sheetsage_start(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/sheetsage/stop`.
    fn sheetsage_stop(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/sponsorblock/:id?axis=..`.
    fn sponsorblock(
        &self,
        id: String,
        axis: Option<AppAxis>,
    ) -> BoxedFut<'_, BackendResult<Vec<SponsorSegment>>>;
    /// Resolve the playable URL for `/api/stream/{audio,video}/:id`.
    fn resolve_stream(
        &self,
        id: String,
        is_video: bool,
    ) -> BoxedFut<'_, BackendResult<StreamResolution>>;
    /// Resolve the playable URL with optional `itag` / `max_height` constraints.
    fn resolve_stream_ex(
        &self,
        id: String,
        is_video: bool,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> BoxedFut<'_, BackendResult<StreamResolution>> {
        let _ = (itag, max_height);
        self.resolve_stream(id, is_video)
    }
    /// Invalidate any cached stream resolution for `id` (used for 403/410 self-healing).
    fn invalidate_stream(&self, id: String, is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        let _ = (id, is_video);
        Box::pin(async { Ok(()) })
    }
    /// Cached audio path or, for a local ID, the active browser source opened by the user.
    fn get_cached_audio_path(&self, id: String) -> BoxedFut<'_, Option<PathBuf>>;
    /// Write-through cache: persist downloaded audio bytes and return the stored path.
    fn store_cached_audio(
        &self,
        id: String,
        mime_type: String,
        bytes: Vec<u8>,
    ) -> BoxedFut<'_, BackendResult<PathBuf>>;

    // ---------------------------------------------------------------- cloud playlists
    /// `POST /api/library/cloud-playlists` — create a cloud playlist on the official account.
    fn create_cloud_playlist(
        &self,
        title: String,
        description: String,
        privacy: String,
        video_ids: Vec<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = (title, description, privacy, video_ids);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/library/cloud-playlists/:id/tracks` — append tracks to a cloud playlist.
    fn add_cloud_playlist_tracks(
        &self,
        playlist_id: String,
        video_ids: Vec<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = (playlist_id, video_ids);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `DELETE /api/library/cloud-playlists/:id/tracks/:video_id` — remove one track from a cloud playlist.
    fn remove_cloud_playlist_track(
        &self,
        playlist_id: String,
        video_id: String,
        set_video_id: Option<String>,
    ) -> BoxedFut<'_, BackendResult<()>> {
        let _ = (playlist_id, video_id, set_video_id);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    // ---------------------------------------------------------------- AI assistant & credentials
    fn ai_action(
        &self,
        _request: rytm_core::copilot::ActionRequest,
    ) -> BoxedFut<'_, BackendResult<rytm_core::copilot::ActionReply>> {
        Box::pin(async { Err(BackendError::not_found("Copilot actions are unavailable")) })
    }

    fn ai_eq(
        &self,
        _request: rytm_core::copilot::EqRequest,
    ) -> BoxedFut<'_, BackendResult<rytm_core::copilot::EqReceipt>> {
        Box::pin(async { Err(BackendError::not_found("Copilot EQ is unavailable")) })
    }

    /// `GET /api/ai/config` — return current AI provider configuration.
    fn ai_get_config(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `PUT /api/ai/config` — update AI provider configuration.
    fn ai_update_config(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = body;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ai/credentials` — persist provider credentials.
    fn ai_save_credentials(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = body;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `DELETE /api/ai/credentials` — clear stored provider credentials.
    fn ai_clear_credentials(
        &self,
        provider: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = provider;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ai/oauth/start` — begin an OAuth flow for an AI provider.
    fn ai_start_oauth(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = body;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ai/run` — run an AI prompt against the current backend/UI.
    fn ai_run(
        &self,
        prompt: String,
        run_id: Option<String>,
        provider: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = (prompt, run_id, provider);
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    fn ai_cancel(&self, run_id: Option<String>) -> BoxedFut<'_, BackendResult<bool>> {
        let _ = run_id;
        Box::pin(async { Ok(false) })
    }
    /// `POST /api/ai/test` — run a non-billing live connection probe for the active AI provider.
    fn ai_test_connection(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `GET /api/ai/ollama/models` — probe a local Ollama server and list installed models.
    fn ai_list_ollama_models(
        &self,
        base_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = base_url;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ai/propose-playlist` — resolve a curated playlist proposal and emit an interactive Copilot card.
    fn ai_propose_playlist(
        &self,
        req: ProposePlaylistRequest,
    ) -> BoxedFut<'_, BackendResult<PlaylistProposal>> {
        let _ = req;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ai/approve-playlist` — persist a user-approved playlist proposal and optionally start playback.
    fn ai_approve_playlist(
        &self,
        req: ApprovePlaylistProposalRequest,
    ) -> BoxedFut<'_, BackendResult<ApprovePlaylistProposalResponse>> {
        let _ = req;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }

    // ---------------------------------------------------------------- UI command bridge & MCP
    /// `POST /api/ui/command` — dispatch a remote UI action and return the execution/ack payload.
    fn ui_execute_command(
        &self,
        action: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        let _ = action;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /api/ui/command-result` — deliver the renderer's result for a prior UI command.
    fn ui_submit_command_result(
        &self,
        result: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<()>> {
        let _ = result;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
    /// `POST /mcp` — handle one JSON-RPC 2.0 request (returns `None` for notifications).
    fn mcp_handle_rpc(
        &self,
        req: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<Option<serde_json::Value>>> {
        let _ = req;
        Box::pin(async { Err(BackendError::not_found("not implemented")) })
    }
}
