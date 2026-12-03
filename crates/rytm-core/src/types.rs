use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppAxis {
    #[default]
    Music,
    #[serde(rename = "youtube", alias = "you_tube")]
    YouTube,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaSource {
    #[default]
    #[serde(rename = "youtube_music", alias = "you_tube_music")]
    YouTubeMusic,
    #[serde(rename = "youtube", alias = "you_tube")]
    YouTube,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub duration_ms: u64,
    pub thumbnail_url: String,
    pub is_explicit: bool,
    pub is_liked: bool,
    pub is_cached: bool,
    pub source: MediaSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Chapter {
    pub title: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VideoItem {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: Option<String>,
    pub channel_avatar: Option<String>,
    pub duration_ms: u64,
    pub view_count_text: Option<String>,
    pub published_text: Option<String>,
    pub thumbnail_url: String,
    pub description: Option<String>,
    pub is_short: bool,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub cover_url: Option<String>,
    pub tracks: Vec<Track>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct QueueState {
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub autoplay_radio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Loading,
    Playing,
    Paused,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptivePalette {
    pub ambient_primary: String,
    pub ambient_secondary: String,
    pub accent_luminous: String,
    pub surface_tint: String,
    pub is_light_art: bool,
}

impl Default for AdaptivePalette {
    fn default() -> Self {
        Self {
            ambient_primary: "oklch(0.28 0.09 285)".to_string(),
            ambient_secondary: "oklch(0.22 0.07 25)".to_string(),
            accent_luminous: "oklch(0.76 0.16 62)".to_string(),
            surface_tint: "oklch(0.16 0.03 280)".to_string(),
            is_light_art: false,
        }
    }
}

pub const EQ_FREQUENCIES_HZ: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

fn default_true() -> bool {
    true
}

fn default_crossfeed() -> String {
    "off".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EqSettings {
    pub enabled: bool,
    pub preset: String,
    pub bands_db: [f32; 10],
    pub loudness_norm: bool,
    pub crossfade_secs: f32,
    pub bass_boost: f32,
    #[serde(default)]
    pub pure_direct: bool,
    #[serde(default = "default_true")]
    pub true_peak_limiter: bool,
    #[serde(default = "default_true")]
    pub auto_headroom: bool,
    #[serde(default = "default_crossfeed")]
    pub crossfeed: String,
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            preset: "Flat".to_string(),
            bands_db: [0.0; 10],
            loudness_norm: true,
            crossfade_secs: 0.0,
            bass_boost: 0.0,
            pure_direct: false,
            true_peak_limiter: true,
            auto_headroom: true,
            crossfeed: "off".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaybackSnapshot {
    pub axis: AppAxis,
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub current_video: Option<VideoItem>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub buffered_ms: u64,
    pub volume: f32,
    pub muted: bool,
    pub playback_rate: f32,
    pub ab_loop: Option<(u64, u64)>,
    pub audio_engine: String,
    pub codec_info: String,
    pub cache_hit: bool,
    pub ram_mb: f32,
    pub palette: AdaptivePalette,
    pub eq: EqSettings,
    pub queue: QueueState,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            axis: AppAxis::Music,
            status: PlaybackStatus::Stopped,
            current_track: None,
            current_video: None,
            position_ms: 0,
            duration_ms: 0,
            buffered_ms: 0,
            volume: 0.85,
            muted: false,
            playback_rate: 1.0,
            ab_loop: None,
            audio_engine: "rust-cpal-symphonia".to_string(),
            codec_info: "Idle".to_string(),
            cache_hit: false,
            ram_mb: 0.0,
            palette: AdaptivePalette::default(),
            eq: EqSettings::default(),
            queue: QueueState::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub end_ms: Option<u64>,
    pub text: String,
    pub translation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsBundle {
    pub track_id: String,
    pub synced: bool,
    pub source: String,
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SponsorSegment {
    pub uuid: String,
    pub category: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub action_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChannelSubscription {
    pub channel_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub subscribed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistCount {
    pub artist: String,
    pub play_count: u64,
    pub total_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TrackCount {
    pub track: Track,
    pub play_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DailyListenCount {
    pub date: String,
    pub play_count: u64,
    pub total_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ListeningStats {
    pub total_plays: u64,
    pub total_listen_ms: u64,
    pub top_artists: Vec<ArtistCount>,
    pub top_tracks: Vec<TrackCount>,
    pub daily_counts: Vec<DailyListenCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffPayload {
    pub from_axis: AppAxis,
    pub to_axis: AppAxis,
    pub media_id: String,
    pub position_ms: u64,
    pub was_playing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    pub locale: String,
    pub theme: String,
    pub youtube_axis_enabled: bool,
    pub audio_engine: String,
    pub audio_quality: String,
    pub invidious_url: Option<String>,
    pub yt_dlp_path: Option<String>,
    pub cookies_path: Option<String>,
    pub sponsorblock_music_skip: bool,
    pub sponsorblock_video_categories: Vec<String>,
    pub discord_rpc_enabled: bool,
    pub tray_hibernate_webview: bool,
    pub cache_max_mb: u64,
    pub eq: EqSettings,
    pub hide_shorts: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            locale: "auto".to_string(),
            theme: "obsidian-vinyl".to_string(),
            youtube_axis_enabled: cfg!(feature = "rustyoutube") || true,
            audio_engine: "native".to_string(),
            audio_quality: "high".to_string(),
            invidious_url: None,
            yt_dlp_path: None,
            cookies_path: None,
            sponsorblock_music_skip: true,
            sponsorblock_video_categories: vec![
                "sponsor".to_string(),
                "selfpromo".to_string(),
                "interaction".to_string(),
                "intro".to_string(),
                "outro".to_string(),
            ],
            discord_rpc_enabled: true,
            tray_hibernate_webview: true,
            cache_max_mb: 2048,
            eq: EqSettings::default(),
            hide_shorts: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum WsEvent {
    State(PlaybackSnapshot),
    Spectrum {
        bands: Vec<f32>,
        peak: f32,
        position_ms: u64,
    },
    Toast {
        level: String,
        message: String,
    },
    Handoff(HandoffPayload),
    SponsorSkipped {
        category: String,
        saved_ms: u64,
    },
    Auth(AccountStatus),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountStatus {
    pub signed_in: bool,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub is_premium: bool,
    pub auth_source: String,
}

impl Default for AccountStatus {
    fn default() -> Self {
        Self {
            signed_in: false,
            name: None,
            handle: None,
            email: None,
            avatar_url: None,
            is_premium: false,
            auth_source: "none".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MusicHomeSection {
    pub title: String,
    pub items: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MusicShelfPlaylist {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub thumbnail_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MusicHomeData {
    pub quick_picks: Vec<Track>,
    pub sections: Vec<MusicHomeSection>,
    pub featured_playlists: Vec<MusicShelfPlaylist>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MusicChartsData {
    pub country: String,
    pub top_tracks: Vec<Track>,
    pub trending_videos: Vec<Track>,
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MusicSearchResults {
    pub query: String,
    pub tracks: Vec<Track>,
    pub playlists: Vec<MusicShelfPlaylist>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VideoDetails {
    pub video: VideoItem,
    pub related: Vec<VideoItem>,
    pub has_music_counterpart: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheSummary {
    pub entry_count: usize,
    pub total_bytes: u64,
    pub max_bytes: u64,
    pub cache_dir: String,
}
