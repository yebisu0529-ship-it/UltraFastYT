//! In-memory [`RytmBackend`] used by router tests and as a zero-dependency development
//! backend. State lives behind a `parking_lot::Mutex`; every mutating player operation
//! optionally broadcasts a `WsEvent::State` when [`MockBackend::events`] is wired up.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use parking_lot::Mutex;
use rytm_core::{ApplyHardwareSetupRequest, HardwareDiagnosis};
use rytm_core::{
    AccountStatus, AdaptivePalette, AppAxis, AppConfig, ApprovePlaylistProposalRequest,
    ApprovePlaylistProposalResponse, ArtistCount, AudioDeviceInfo, CacheSummary, CaptionTrack,
    ChannelSubscription, ChannelVideosPage, CinemaVideoMode, DailyListenCount, DiscoveryFeed,
    DiscoveryTrack, HiddenRecommendation, ListeningStats, LyricLine, LyricsBundle, MediaSource,
    MusicChartsData, MusicGenreChip, MusicHomeData, MusicHomeSection, MusicSearchResults,
    MusicShelfPlaylist, PlaybackSnapshot, PlaybackStatus, Playlist, PlaylistPlace, PlaylistProposal,
    PlaylistProposalTarget, PopularMix, ProposePlaylistRequest, QueueState, SleepTimerStatus,
    SponsorSegment, TalkTranslateRequest, TalkTranslateResponse, TalkTranslateStatus, Track,
    TrackCount, TrackWaveformMap, VideoDetails, VideoFormatInfo, VideoItem, VideoProgressItem,
    VideoStreamCatalog, WAVEFORM_VERSION, WaveformSection, WaveformSectionKind, WaveformUpdate,
    WsEvent, YouTubeComment, YouTubeHomeData, YouTubeSection,
};
use rytm_core::{
    AlbumCard, AlbumPage, AlbumTrack, ArtistCard, ArtistPage, ArtistRef, ArtistShelf, CatalogCard,
    CatalogMore, MusicSearchTop,
};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::backend::{
    AudioOutputState, BackendError, BackendResult, BoxedFut, EnqueueRequest, ExportFormat,
    PlayRequest, RytmBackend, SignInResponse, SpectrumFrame, StreamResolution, SyncPositionRequest,
};

/// One locally cached audio file tracked by the mock.
#[derive(Debug, Clone)]
struct CachedEntry {
    path: PathBuf,
    #[allow(dead_code)]
    mime: String,
    size: u64,
}

/// One in-memory cloud playlist tracked by [`MockBackend`].
#[derive(Debug, Clone)]
struct MockCloudPlaylist {
    id: String,
    title: String,
    subtitle: Option<String>,
    thumbnail_url: String,
    tracks: Vec<(String, String)>,
}

/// In-memory AI provider configuration and credential state for [`MockBackend`].
#[derive(Debug, Clone)]
struct MockAiState {
    provider: String,
    model: String,
    base_url: Option<String>,
    has_credentials: bool,
    oauth_connected: bool,
}

impl Default for MockAiState {
    fn default() -> Self {
        Self {
            provider: "openai_oauth".to_string(),
            model: "gpt-5.4".to_string(),
            base_url: None,
            has_credentials: false,
            oauth_connected: false,
        }
    }
}

impl MockAiState {
    fn is_connected(&self) -> bool {
        self.has_credentials || self.oauth_connected || self.provider == "ollama"
    }

    fn to_json(&self) -> Value {
        json!({
            "provider": self.provider,
            "model": self.model,
            "base_url": self.base_url,
            "has_credentials": self.has_credentials,
            "oauth_connected": self.oauth_connected,
            "connected": self.is_connected(),
        })
    }

    fn apply_fields(&mut self, body: &Value) {
        if let Some(provider) = body.get("provider").and_then(Value::as_str) {
            let trimmed = provider.trim();
            if !trimmed.is_empty() {
                self.provider = trimmed.to_string();
            }
        }
        if let Some(model) = body.get("model").and_then(Value::as_str) {
            let trimmed = model.trim();
            if !trimmed.is_empty() {
                self.model = trimmed.to_string();
            }
        }
        if let Some(base_url) = body.get("base_url") {
            self.base_url = base_url
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }
}

fn default_mock_cloud_playlists() -> Vec<MockCloudPlaylist> {
    vec![
        MockCloudPlaylist {
            id: "pl-cloud-focus".to_string(),
            title: "Focus Flow".to_string(),
            subtitle: Some("Cloud · Instrumental beats".to_string()),
            thumbnail_url: "https://i.ytimg.com/vi/pl-cloud-focus/hqdefault.jpg".to_string(),
            tracks: vec![("t1".to_string(), "set-t1".to_string())],
        },
        MockCloudPlaylist {
            id: "pl-cloud-late".to_string(),
            title: "Late Night Mix".to_string(),
            subtitle: None,
            thumbnail_url: "https://i.ytimg.com/vi/pl-cloud-late/hqdefault.jpg".to_string(),
            tracks: Vec::new(),
        },
    ]
}

/// Mutable mock state.
struct Inner {
    config: AppConfig,
    account: AccountStatus,
    player: rytm_core::state::PlayerEngineState,
    picks: u64,
    snapshot: PlaybackSnapshot,
    liked: Vec<Track>,
    hidden_recommendations: Vec<HiddenRecommendation>,
    playlists: Vec<Playlist>,
    cloud_playlists: Vec<MockCloudPlaylist>,
    history: Vec<Track>,
    watch_later: Vec<VideoItem>,
    subscriptions: Vec<ChannelSubscription>,
    cache_index: HashMap<String, CachedEntry>,
    devices: Vec<AudioDeviceInfo>,
    active_device: String,
    exclusive_active: bool,
    invalidated_streams: Vec<(String, bool)>,
    video_progress: HashMap<String, VideoProgressItem>,
    sleep_timer: SleepTimerStatus,
    wallpaper: Option<(Vec<u8>, String)>,
    ai: MockAiState,
    ui_command_results: Vec<Value>,
    lyrics_offsets: HashMap<String, i64>,
    instrumental_tracks: std::collections::HashSet<String>,
    sheetsage_running: bool,
}

impl Inner {
    fn sync_snapshot(&mut self) -> PlaybackSnapshot {
        self.snapshot = self.player.snapshot_with_neighbors();
        self.snapshot.clone()
    }
}

fn default_mock_devices() -> Vec<AudioDeviceInfo> {
    vec![
        AudioDeviceInfo {
            id: "default".to_string(),
            name: "System Default Output".to_string(),
            is_default: true,
            supported_rates: vec![44_100, 48_000, 96_000],
            supports_exclusive: false,
            device_kind: "system".to_string(),
            interface_kind: "wasapi".to_string(),
            mix_rate_hz: 48_000,
            mix_channels: 2,
        },
        AudioDeviceInfo {
            id: "wasapi-dac".to_string(),
            name: "Reference USB DAC (WASAPI)".to_string(),
            is_default: false,
            supported_rates: vec![44_100, 48_000, 96_000, 192_000],
            supports_exclusive: true,
            device_kind: "dac".to_string(),
            interface_kind: "usb".to_string(),
            mix_rate_hz: 48_000,
            mix_channels: 2,
        },
    ]
}

/// Rich in-memory [`RytmBackend`] — deterministic, network-free, fully inspectable.
pub struct MockBackend {
    inner: Mutex<Inner>,
    cache_dir: PathBuf,
    /// When set, mutating player operations broadcast `WsEvent`s through this channel.
    pub events: Option<broadcast::Sender<WsEvent>>,
    /// Value returned by [`RytmBackend::ram_mb`].
    pub ram_mb: f32,
    /// Value returned by [`RytmBackend::rustyoutube_compiled`].
    pub rustyoutube_compiled: bool,
    /// Base URL the streaming proxy is pointed at (tests point this at a stub upstream).
    pub upstream_base: String,
    /// Advertised `content_length` for resolved streams (`0` = unknown).
    pub stream_content_length: u64,
}

impl MockBackend {
    /// Create a mock whose cache writes land in `cache_dir`.
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                config: AppConfig {
                    hardware_setup_completed: true,
                    ..AppConfig::default()
                },
                account: AccountStatus::default(),
                player: {
                    let mut player = rytm_core::state::PlayerEngineState::new(1);
                    player.set_autoplay_radio(true);
                    player
                },
                picks: 0,
                snapshot: PlaybackSnapshot::default(),
                liked: Vec::new(),
                hidden_recommendations: Vec::new(),
                playlists: Vec::new(),
                cloud_playlists: default_mock_cloud_playlists(),
                history: Vec::new(),
                watch_later: Vec::new(),
                subscriptions: Vec::new(),
                cache_index: HashMap::new(),
                devices: default_mock_devices(),
                active_device: "default".to_string(),
                exclusive_active: false,
                invalidated_streams: Vec::new(),
                video_progress: HashMap::new(),
                sleep_timer: SleepTimerStatus {
                    active: false,
                    mode: "off".to_string(),
                    minutes: None,
                    remaining_ms: 0,
                    fading: false,
                    fired: false,
                },
                wallpaper: None,
                ai: MockAiState::default(),
                ui_command_results: Vec::new(),
                lyrics_offsets: HashMap::new(),
                instrumental_tracks: Default::default(),
                sheetsage_running: false,
            }),
            cache_dir: cache_dir.into(),
            events: None,
            ram_mb: 42.5,
            rustyoutube_compiled: true,
            upstream_base: String::new(),
            stream_content_length: 0,
        }
    }

    /// Canonical demo tracks used across the mock's music endpoints.
    pub fn seed_tracks() -> Vec<Track> {
        vec![
            Track {
                id: "t1".to_string(),
                title: "Neon Rainfall".to_string(),
                artist: "Luna Waves".to_string(),
                artist_id: Some("ar-luna".to_string()),
                artists: Vec::new(),
                album: Some("Midnight Drive".to_string()),
                album_id: Some("al-midnight".to_string()),
                duration_ms: 184_000,
                thumbnail_url: "https://i.ytimg.com/vi/t1/hqdefault.jpg".to_string(),
                is_explicit: false,
                is_liked: false,
                is_cached: false,
                source: MediaSource::YouTubeMusic,
                local_path: None,
            },
            Track {
                id: "t2".to_string(),
                title: "Glass Corridor".to_string(),
                artist: "Ivory Static".to_string(),
                artist_id: Some("ar-ivory".to_string()),
                artists: Vec::new(),
                album: Some("Signal Bloom".to_string()),
                album_id: Some("al-signal".to_string()),
                duration_ms: 201_000,
                thumbnail_url: "https://i.ytimg.com/vi/t2/hqdefault.jpg".to_string(),
                is_explicit: true,
                is_liked: false,
                is_cached: false,
                source: MediaSource::YouTubeMusic,
                local_path: None,
            },
            Track {
                id: "t3".to_string(),
                title: "Velvet Machine".to_string(),
                artist: "Nova Club".to_string(),
                artist_id: Some("ar-nova".to_string()),
                artists: Vec::new(),
                album: None,
                album_id: None,
                duration_ms: 172_500,
                thumbnail_url: "https://i.ytimg.com/vi/t3/hqdefault.jpg".to_string(),
                is_explicit: false,
                is_liked: false,
                is_cached: false,
                source: MediaSource::YouTubeMusic,
                local_path: None,
            },
            Track {
                id: "t4".to_string(),
                title: "Live at Sumida Triphony".to_string(),
                artist: "Nova Club".to_string(),
                artist_id: Some("ar-nova".to_string()),
                artists: Vec::new(),
                album: None,
                album_id: None,
                duration_ms: 1_240_000,
                thumbnail_url: "https://i.ytimg.com/vi/t4/hqdefault.jpg".to_string(),
                is_explicit: false,
                is_liked: false,
                is_cached: false,
                source: MediaSource::YouTube,
                local_path: None,
            },
        ]
    }

    fn with_inner<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        f(&mut self.inner.lock())
    }

    fn emit(&self, event: WsEvent) {
        if let Some(sender) = &self.events {
            let _ = sender.send(event);
        }
    }

    fn emit_state(&self, snapshot: &PlaybackSnapshot) {
        self.emit(WsEvent::State(snapshot.clone()));
    }
}

impl MockBackend {
    /// The artists behind the demo songs.
    fn demo_artists() -> Vec<ArtistCard> {
        let mut artists: Vec<ArtistCard> = Vec::new();
        for track in Self::seed_tracks() {
            let Some(id) = track.artist_id else { continue };
            if !artists.iter().any(|artist| artist.id == id) {
                artists.push(ArtistCard {
                    id,
                    name: track.artist,
                    subtitle: Some("12K monthly listeners".to_string()),
                    thumbnail_url: track.thumbnail_url,
                });
            }
        }
        artists
    }

    /// The albums behind the demo songs.
    fn demo_albums() -> Vec<AlbumCard> {
        Self::seed_tracks()
            .into_iter()
            .filter_map(|track| {
                Some(AlbumCard {
                    id: track.album_id?,
                    title: track.album?,
                    artist: Some(track.artist),
                    artist_id: track.artist_id,
                    year: Some("2026".to_string()),
                    release_kind: Some("Album".to_string()),
                    thumbnail_url: track.thumbnail_url,
                })
            })
            .collect()
    }

    fn demo_releases(artist_id: &str) -> Vec<CatalogCard> {
        Self::demo_albums()
            .into_iter()
            .filter(|album| album.artist_id.as_deref() == Some(artist_id))
            .map(CatalogCard::Album)
            .collect()
    }
}

/// Fine enough to tell two changes of a playlist apart, as the library does.
fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn stub_track(id: &str) -> Track {
    Track {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "Unknown Artist".to_string(),
        artist_id: None,
        artists: Vec::new(),
        album: None,
        album_id: None,
        duration_ms: 180_000,
        thumbnail_url: String::new(),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTubeMusic,
        local_path: None,
    }
}

fn stub_video(id: &str) -> VideoItem {
    VideoItem {
        id: id.to_string(),
        title: format!("Video {id}"),
        channel: "Unknown Channel".to_string(),
        channel_id: None,
        channel_avatar: None,
        duration_ms: 300_000,
        view_count_text: None,
        published_text: None,
        thumbnail_url: String::new(),
        description: None,
        is_short: false,
        chapters: Vec::new(),
    }
}

fn apply_play(inner: &mut Inner, request: PlayRequest) {
    let wants_video = request.video.is_some() || request.video_id.is_some();
    let axis = request.axis.unwrap_or(if wants_video {
        AppAxis::YouTube
    } else {
        AppAxis::Music
    });

    let track = request.track;
    let mut video = request.video;
    if track.is_none() && video.is_none() {
        if let Some(video_id) = request.video_id.as_deref() {
            video = Some(stub_video(video_id));
        }
    }

    let append = request.append_queue.unwrap_or(false);
    if let Some(t) = track.as_ref() {
        if append {
            let existing = inner
                .player
                .snapshot
                .queue
                .items
                .iter()
                .position(|item| item.id == t.id);
            let index = match existing {
                Some(pos) => pos,
                None => inner.player.enqueue(t.clone()),
            };
            inner.player.jump_to_index(index);
        } else {
            inner.player.replace_queue(vec![t.clone()], 0);
        }
        inner.history.push(t.clone());
    } else if let Some(v) = video.as_ref() {
        inner.player.clear_queue();
        inner.player.play_video(v.clone());
    }

    inner.player.snapshot.axis = axis;
    inner.player.snapshot.current_track = track;
    inner.player.snapshot.current_video = video;
    inner.player.snapshot.position_ms = request.position_ms.unwrap_or(0);
    inner.player.set_status(PlaybackStatus::Playing);
    inner.player.snapshot.codec_info = if axis == AppAxis::YouTube {
        "h264 (mp4)".to_string()
    } else {
        "aac (mp4)".to_string()
    };
    if axis == AppAxis::YouTube {
        inner.player.snapshot.sync_epoch = inner.player.snapshot.sync_epoch.saturating_add(1);
        inner.player.snapshot.video_mode = Some(if inner.config.video_sync_native_audio {
            CinemaVideoMode::SyncedNative
        } else {
            CinemaVideoMode::MuxedBrowser
        });
        inner.player.snapshot.audio_media_id = inner
            .player
            .snapshot
            .current_video
            .as_ref()
            .map(|v| v.id.clone());
    } else {
        inner.player.snapshot.video_mode = None;
        inner.player.snapshot.audio_media_id = inner
            .player
            .snapshot
            .current_track
            .as_ref()
            .map(|t| t.id.clone());
    }
    inner.player.snapshot.cache_hit = false;
    inner.sync_snapshot();
}

fn apply_pause(inner: &mut Inner) {
    inner.player.set_status(PlaybackStatus::Paused);
    inner.sync_snapshot();
}

fn apply_resume(inner: &mut Inner) {
    inner.player.set_status(PlaybackStatus::Playing);
    inner.sync_snapshot();
}

fn apply_next(inner: &mut Inner) {
    if inner.player.queue_len() == 0 {
        inner.player.clear_queue();
        inner.sync_snapshot();
        return;
    }

    match inner.player.advance_next_user() {
        rytm_core::state::NextOutcome::Advanced(track)
        | rytm_core::state::NextOutcome::Restarted(track) => {
            inner.player.set_status(PlaybackStatus::Playing);
            inner.history.push(track);
        }
        rytm_core::state::NextOutcome::Stopped => {
            inner.player.set_status(PlaybackStatus::Stopped);
        }
    }
    inner.sync_snapshot();
}

fn apply_prev(inner: &mut Inner) {
    if inner.player.queue_len() == 0 {
        inner.player.clear_queue();
        inner.sync_snapshot();
        return;
    }

    match inner.player.prev() {
        rytm_core::state::Advance::Advanced | rytm_core::state::Advance::Restarted => {
            inner.player.set_status(PlaybackStatus::Playing);
            if let Some(track) = inner.player.snapshot.current_track.clone() {
                inner.history.push(track);
            }
        }
        rytm_core::state::Advance::Stopped => {
            inner.player.set_status(PlaybackStatus::Stopped);
        }
    }
    inner.sync_snapshot();
}

fn apply_enqueue(inner: &mut Inner, request: EnqueueRequest) {
    if let Some(shuffle) = request.shuffle {
        inner.player.set_shuffle(shuffle);
    }
    if let Some(repeat) = request.repeat {
        inner.player.set_repeat(repeat);
    }
    if let Some(autoplay) = request.autoplay_radio {
        apply_autoplay(inner, autoplay);
    }
    if !request.tracks.is_empty() {
        if request.play_now == Some(true) {
            let start = request
                .start_index
                .unwrap_or_else(|| inner.player.opening_index(request.tracks.len()));
            if let Some(track) = inner.player.replace_queue(request.tracks, start) {
                inner.player.set_status(PlaybackStatus::Playing);
                inner.history.push(track);
            }
        } else {
            for t in request.tracks {
                inner.player.enqueue(t);
            }
        }
    }
    inner.sync_snapshot();
}

fn apply_autoplay(inner: &mut Inner, on: bool) {
    inner.config.autoplay_radio = on;
    inner.player.set_autoplay_radio(on);
    inner.sync_snapshot();
}

fn apply_reorder(inner: &mut Inner, from: usize, to: usize) -> Result<(), BackendError> {
    let len = inner.player.queue_len();
    if from >= len || to >= len {
        return Err(BackendError::bad_request(format!(
            "queue index out of range (len {len})"
        )));
    }
    if from != to {
        inner.player.reorder_queue(from, to);
    }
    inner.sync_snapshot();
    Ok(())
}

fn apply_remove(inner: &mut Inner, index: usize) -> Result<(), BackendError> {
    let len = inner.player.queue_len();
    if !inner.player.remove_queue_item(index) {
        return Err(BackendError::bad_request(format!(
            "queue index out of range (len {len})"
        )));
    }
    inner.sync_snapshot();
    Ok(())
}

fn apply_handoff(
    inner: &mut Inner,
    to_axis: AppAxis,
    media_id: Option<String>,
    position_ms: Option<u64>,
) -> rytm_core::HandoffPayload {
    let from_axis = inner.player.snapshot.axis;
    let was_playing = matches!(inner.player.snapshot.status, PlaybackStatus::Playing);

    inner.player.snapshot.axis = to_axis;
    match media_id.as_deref() {
        Some(id) if to_axis == AppAxis::YouTube => {
            let video = stub_video(id);
            inner.player.clear_queue();
            inner.player.play_video(video);
        }
        Some(id) => {
            let track = stub_track(id);
            inner.player.snapshot.duration_ms = track.duration_ms;
            inner.player.snapshot.current_track = Some(track);
            inner.player.snapshot.current_video = None;
        }
        None => {}
    }

    let position = position_ms.unwrap_or(0);
    inner.player.snapshot.position_ms = position;
    inner.player.set_status(if was_playing {
        PlaybackStatus::Playing
    } else {
        PlaybackStatus::Paused
    });
    inner.sync_snapshot();

    rytm_core::HandoffPayload {
        from_axis,
        to_axis,
        media_id: media_id.unwrap_or_default(),
        position_ms: position,
        was_playing,
    }
}

fn render_m3u8(playlist: &Playlist) -> String {
    let mut out = String::from("#EXTM3U\n");
    out.push_str("#PLAYLIST:");
    out.push_str(&playlist.name);
    out.push('\n');
    for track in &playlist.tracks {
        out.push_str(&format!(
            "#EXTINF:{},{} - {}\n",
            track.duration_ms, track.artist, track.title
        ));
        out.push_str(&format!("https://music.youtube.com/watch?v={}\n", track.id));
    }
    out
}

fn sanitize_cache_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Normalises a wallpaper `Content-Type` header down to its bare lowercase MIME type.
fn normalize_wallpaper_mime(content_type: &str) -> String {
    let base = content_type.split(';').next().unwrap_or("").trim();
    if base.is_empty() {
        "application/octet-stream".to_string()
    } else {
        base.to_ascii_lowercase()
    }
}

/// MIME type guessed for a wallpaper image file from its extension.
fn wallpaper_mime_for_path(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    mime_guess::from_ext(&ext)
        .first_or_octet_stream()
        .to_string()
}

/// File extension used by the mock cache for a given MIME type.
fn ext_for_mime(mime_type: &str) -> &'static str {
    let base = mime_type.split(';').next().unwrap_or("").trim();
    match base {
        "audio/mp4" | "audio/x-m4a" | "audio/mp4a-latm" => "m4a",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/webm" => "weba",
        "video/webm" => "webm",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "video/mp4" => "mp4",
        _ => "bin",
    }
}

fn migrate_legacy_theme(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "obsidian-vinyl" => "studio-noir".to_string(),
        "kyoto-paper" => "kyoto-washi".to_string(),
        "oled-pure" => "oled-ink".to_string(),
        "phosphor-studio" => "amber-tape".to_string(),
        _ => raw.to_string(),
    }
}

fn mock_waveform_fixture(track_id: String, duration_ms: u64) -> WaveformUpdate {
    const BIN_COUNT: usize = 120;
    const BPM: f32 = 128.0;
    const BEAT_OFFSET_MS: u32 = 240;

    let duration_ms = duration_ms.max(12_000);
    let bin_width_ms = (duration_ms / BIN_COUNT as u64).max(1);
    let seed = track_id
        .bytes()
        .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(u64::from(b)));
    let phase = (seed % 360) as f32 * (std::f32::consts::TAU / 360.0);

    let mut peaks = Vec::with_capacity(BIN_COUNT);
    let mut low = Vec::with_capacity(BIN_COUNT);
    let mut mid = Vec::with_capacity(BIN_COUNT);
    let mut high = Vec::with_capacity(BIN_COUNT);
    let mut vocal = Vec::with_capacity(BIN_COUNT);

    for i in 0..BIN_COUNT {
        let frac = i as f32 / BIN_COUNT as f32;
        let envelope = if frac < 0.15 {
            0.30 + (frac / 0.15) * 0.22
        } else if frac < 0.40 {
            0.54 + ((frac - 0.15) / 0.25) * 0.14
        } else if frac < 0.65 {
            0.76 + ((frac - 0.40) / 0.25) * 0.12
        } else if frac < 0.85 {
            0.92 + ((frac - 0.65) / 0.20) * 0.06
        } else {
            0.52 - ((frac - 0.85) / 0.15) * 0.26
        };

        let pulse = 0.86 + 0.14 * (frac * 24.0 * std::f32::consts::TAU + phase).sin();
        let l = (envelope
            * (0.78 + 0.18 * (frac * 12.0 * std::f32::consts::TAU + phase).cos())
            * 255.0)
            .clamp(0.0, 255.0) as u8;
        let m = (envelope
            * (0.72 + 0.16 * (frac * 17.0 * std::f32::consts::TAU + phase * 1.3).sin())
            * 255.0)
            .clamp(0.0, 255.0) as u8;
        let h = (envelope
            * (0.58 + 0.20 * (frac * 29.0 * std::f32::consts::TAU + phase * 0.7).cos())
            * 255.0)
            .clamp(0.0, 255.0) as u8;
        let v_weight = if (0.15..0.85).contains(&frac) {
            0.82
        } else {
            0.30
        };
        let v = (envelope
            * v_weight
            * (0.80 + 0.20 * (frac * 9.0 * std::f32::consts::TAU + phase * 0.5).sin())
            * 255.0)
            .clamp(0.0, 255.0) as u8;
        let p = ((envelope * pulse * 255.0).clamp(0.0, 255.0) as u8)
            .max(l)
            .max(m)
            .max(h)
            .max(v);

        peaks.push(p);
        low.push(l);
        mid.push(m);
        high.push(h);
        vocal.push(v);
    }

    let beat_interval_ms = 60_000.0 / BPM;
    let mut beat_times_ms = Vec::new();
    let mut beat_idx = 0u32;
    loop {
        let t_ms = f64::from(BEAT_OFFSET_MS) + f64::from(beat_idx) * f64::from(beat_interval_ms);
        let t_u64 = t_ms.round() as u64;
        if t_u64 > duration_ms {
            break;
        }
        if let Ok(t_u32) = u32::try_from(t_u64) {
            beat_times_ms.push(t_u32);
        }
        beat_idx += 1;
    }

    let t15 = duration_ms * 15 / 100;
    let t40 = duration_ms * 40 / 100;
    let t65 = duration_ms * 65 / 100;
    let t85 = duration_ms * 85 / 100;
    let sections = vec![
        WaveformSection {
            start_ms: 0,
            end_ms: t15,
            kind: WaveformSectionKind::Intro,
            intensity: 92,
        },
        WaveformSection {
            start_ms: t15,
            end_ms: t40,
            kind: WaveformSectionKind::Verse,
            intensity: 146,
        },
        WaveformSection {
            start_ms: t40,
            end_ms: t65,
            kind: WaveformSectionKind::Chorus,
            intensity: 212,
        },
        WaveformSection {
            start_ms: t65,
            end_ms: t85,
            kind: WaveformSectionKind::Drop,
            intensity: 244,
        },
        WaveformSection {
            start_ms: t85,
            end_ms: duration_ms,
            kind: WaveformSectionKind::Outro,
            intensity: 104,
        },
    ];

    let dynamic_range_db = 7.5 + (seed % 30) as f32 * 0.1;

    let mut update = WaveformUpdate {
        track_id,
        playback_epoch: None,
        map: TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 1,
            duration_ms,
            covered_ms: duration_ms,
            bin_width_ms,
            is_complete: true,
            peaks,
            low,
            mid,
            high,
            vocal,
            bpm: Some(BPM),
            beat_offset_ms: BEAT_OFFSET_MS,
            beat_times_ms,
            sections,
            peak_drop_ms: Some(t65),
            climax_ms: Some(duration_ms * 74 / 100),
            dynamic_range_db: Some(dynamic_range_db),
        },
    };
    update.sanitize_for_wire();
    update
}

impl RytmBackend for MockBackend {
    fn ram_mb(&self) -> BoxedFut<'_, BackendResult<f32>> {
        Box::pin(async move { Ok(self.ram_mb) })
    }

    fn rustyoutube_compiled(&self) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async move { Ok(self.rustyoutube_compiled) })
    }

    fn get_config(&self) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.config.clone())) })
    }

    fn hardware_diagnosis(&self) -> BoxedFut<'_, BackendResult<HardwareDiagnosis>> {
        Box::pin(async move {
            let status = self.sheetsage_status().await?;
            let (devices, pinned) = self.with_inner(|inner| {
                (inner.devices.clone(), inner.config.audio_output_device.clone())
            });
            let mut diag = rytm_core::build_hardware_diagnosis(
                "windows".into(), "x86_64".into(), Some("Mock CPU".into()),
                8, 16_384, Some(20_480), Vec::new(), devices, pinned.as_deref(), status,
            );
            diag.sheetsage_status.install_hint = diag.sheetsage_install_commands
                .command_for(diag.recommended_sheetsage_tier).to_owned();
            Ok(diag)
        })
    }

    fn apply_hardware_setup(
        &self,
        req: ApplyHardwareSetupRequest,
    ) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                let pinned = inner.config.audio_output_device.as_deref();
                let active = rytm_core::hardware::active_audio_device(&inner.devices, pinned);
                if !req.holds_for(active) {
                    return Err(BackendError::bad_request("output_changed"));
                }
                req.apply_to(&mut inner.config);
                rytm_core::config::sanitize_config(&mut inner.config);
                if !inner.config.sheetsage.enabled {
                    inner.sheetsage_running = false;
                }
                Ok(inner.config.clone())
            })
        })
    }

    fn update_config(&self, mut config: AppConfig) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async move {
            if !config.sheetsage.endpoint.trim().is_empty()
                && rytm_core::config::parse_sheetsage_loopback_endpoint(&config.sheetsage.endpoint)
                    .is_none()
            {
                return Err(BackendError::bad_request("invalid SheetSage2 loopback endpoint"));
            }
            config.theme = migrate_legacy_theme(&config.theme);
            rytm_core::config::sanitize_config(&mut config);
            Ok(self.with_inner(|inner| {
                let prev = &inner.config;
                if config.audio_profile == prev.audio_profile
                    && (config.wasapi_exclusive != prev.wasapi_exclusive
                        || config.eq.pure_direct != prev.eq.pure_direct)
                {
                    config.audio_profile = None;
                }
                if !config.sheetsage.enabled
                    || config.sheetsage.endpoint != prev.sheetsage.endpoint
                    || config.sheetsage.threads != prev.sheetsage.threads
                {
                    inner.sheetsage_running = false;
                }
                inner.config = config.clone();
                config.clone()
            }))
        })
    }

    // ------------------------------------------- theme / wallpaper & axis switching

    fn save_wallpaper_bytes(
        &self,
        bytes: Vec<u8>,
        content_type: String,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            if bytes.is_empty() {
                return Err(BackendError::bad_request("empty wallpaper"));
            }
            let mime = normalize_wallpaper_mime(&content_type);
            self.with_inner(|inner| {
                inner.wallpaper = Some((bytes, mime));
            });
            Ok("memory".to_string())
        })
    }

    fn save_wallpaper_from_path(&self, path: String) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            let trimmed = path.trim().to_string();
            if trimmed.is_empty() {
                return Err(BackendError::bad_request("empty wallpaper path"));
            }
            let file = Path::new(&trimmed);
            let bytes = match std::fs::read(file) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(BackendError::not_found(format!("wallpaper file {trimmed}")));
                }
                Err(error) => {
                    return Err(BackendError::internal(format!(
                        "wallpaper read failed: {error}"
                    )));
                }
            };
            if bytes.is_empty() {
                return Err(BackendError::bad_request("wallpaper file is empty"));
            }
            let mime = wallpaper_mime_for_path(file);
            self.with_inner(|inner| {
                inner.wallpaper = Some((bytes, mime));
            });
            Ok(trimmed)
        })
    }

    fn load_wallpaper(&self) -> BoxedFut<'_, BackendResult<(Vec<u8>, String)>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner
                    .wallpaper
                    .clone()
                    .ok_or_else(|| BackendError::not_found("no wallpaper stored"))
            })
        })
    }

    fn delete_wallpaper(&self) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| inner.wallpaper = None);
            Ok(())
        })
    }

    fn switch_axis(&self, axis: AppAxis) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                // Axis switching only retargets the UI: position, status and the loaded
                // media are left exactly as they were.
                inner.player.snapshot.axis = axis;
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    // ------------------------------------------- official YouTube Music account & cloud library

    fn auth_status(&self) -> BoxedFut<'_, BackendResult<AccountStatus>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.account.clone())) })
    }

    fn auth_sign_in(&self) -> BoxedFut<'_, BackendResult<SignInResponse>> {
        Box::pin(async move {
            let status = self.with_inner(|inner| {
                inner.account = AccountStatus {
                    signed_in: true,
                    name: Some("Mock Listener".to_string()),
                    handle: Some("@mock_listener".to_string()),
                    email: Some("mock.listener@users.noreply.youtube.com".to_string()),
                    avatar_url: Some("https://i.ytimg.com/mock/avatar.jpg".to_string()),
                    is_premium: false,
                    auth_source: "mock".to_string(),
                };
                inner.account.clone()
            });
            self.emit(WsEvent::Auth(status.clone()));
            Ok(SignInResponse {
                ok: true,
                mode: "webview".to_string(),
                message: "Mock official YouTube Music sign-in completed".to_string(),
            })
        })
    }

    fn auth_sign_out(&self) -> BoxedFut<'_, BackendResult<AccountStatus>> {
        Box::pin(async move {
            let status = self.with_inner(|inner| {
                inner.account = AccountStatus::default();
                inner.account.clone()
            });
            self.emit(WsEvent::Auth(status.clone()));
            Ok(status)
        })
    }

    fn music_cloud_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { Ok(Self::seed_tracks()) })
    }

    fn music_cloud_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<MusicShelfPlaylist>>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                inner
                    .cloud_playlists
                    .iter()
                    .map(|pl| MusicShelfPlaylist {
                        id: pl.id.clone(),
                        title: pl.title.clone(),
                        subtitle: pl.subtitle.clone(),
                        thumbnail_url: pl.thumbnail_url.clone(),
                    })
                    .collect()
            }))
        })
    }

    fn music_cloud_history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            Ok((0..3)
                .map(|i| {
                    let mut track = stub_track(&format!("cloud-history-{i}"));
                    track.title = format!("Cloud history pick {i}");
                    track
                })
                .collect())
        })
    }

    fn music_home(&self) -> BoxedFut<'_, BackendResult<MusicHomeData>> {
        Box::pin(async move {
            let seeds = Self::seed_tracks();
            let mut home = MusicHomeData {
                quick_picks: seeds.iter().take(3).cloned().collect(),
                sections: vec![MusicHomeSection {
                    title: "Made for you".to_string(),
                    items: seeds.iter().skip(1).cloned().collect(),
                }],
                featured_playlists: vec![MusicShelfPlaylist {
                    id: "pl-focus".to_string(),
                    title: "Focus Flow".to_string(),
                    subtitle: Some("Instrumental beats".to_string()),
                    thumbnail_url: "https://i.ytimg.com/vi/pl-focus/hqdefault.jpg".to_string(),
                }],
            };
            let inner = self.inner.lock();
            home.retain_recommendations(|t| {
                !inner
                    .hidden_recommendations
                    .iter()
                    .any(|item| item.id == t.id)
            });
            Ok(home)
        })
    }

    fn music_home_personal(&self) -> BoxedFut<'_, BackendResult<Vec<MusicHomeSection>>> {
        Box::pin(async move {
            let items = self.inner.lock().history.clone();
            Ok((!items.is_empty())
                .then(|| MusicHomeSection {
                    title: "Listen again".to_string(),
                    items,
                })
                .into_iter()
                .collect())
        })
    }

    fn hidden_recommendations(&self) -> BoxedFut<'_, BackendResult<Vec<HiddenRecommendation>>> {
        Box::pin(async move { Ok(self.inner.lock().hidden_recommendations.clone()) })
    }

    fn set_recommendation_hidden(
        &self,
        track: HiddenRecommendation,
        hidden: bool,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let track = track
                .normalized()
                .ok_or_else(|| BackendError::bad_request("invalid recommendation ID"))?;
            let mut inner = self.inner.lock();
            let items = &mut inner.hidden_recommendations;
            match (hidden, items.iter().position(|t| t.id == track.id)) {
                (true, None) => items.insert(0, track.clone()),
                (false, Some(index)) => {
                    items.remove(index);
                }
                _ => return Ok(()),
            }
            self.emit(WsEvent::RecommendationChanged { track, hidden });
            Ok(())
        })
    }

    fn music_charts(&self, country: String) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        Box::pin(async move {
            let seeds = Self::seed_tracks();
            let genres = vec![
                "pop".to_string(),
                "rock".to_string(),
                "electronic".to_string(),
            ];
            let genre_items = genres
                .iter()
                .map(|g| MusicGenreChip {
                    label: g.clone(),
                    params: Some(format!("mock_{g}")),
                })
                .collect();
            Ok(MusicChartsData {
                country,
                genre: None,
                top_tracks: seeds.clone(),
                trending_videos: seeds,
                genres,
                genre_items,
            })
        })
    }

    fn music_genre_charts(
        &self,
        country: String,
        genre: String,
        _genre_params: Option<String>,
    ) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        Box::pin(async move {
            let mut data = self.music_charts(country).await?;
            data.genre = Some(genre);
            Ok(data)
        })
    }

    fn music_search(
        &self,
        query: String,
        filter: String,
    ) -> BoxedFut<'_, BackendResult<MusicSearchResults>> {
        Box::pin(async move {
            let q = query.to_lowercase();
            let mut tracks: Vec<Track> = Self::seed_tracks()
                .into_iter()
                .filter(|track| {
                    q.is_empty()
                        || track.title.to_lowercase().contains(&q)
                        || track.artist.to_lowercase().contains(&q)
                })
                .collect();
            match filter.as_str() {
                "songs" | "songs_videos" => {}
                "videos" => tracks.retain(|track| track.source == MediaSource::YouTube),
                _ => {}
            }
            let mut artists = Vec::new();
            let mut albums = Vec::new();
            if matches!(filter.as_str(), "all" | "artists") {
                artists = Self::demo_artists();
                artists.retain(|artist| artist.name.to_lowercase().contains(&q));
            }
            if matches!(filter.as_str(), "all" | "albums") {
                albums = Self::demo_albums();
                albums.retain(|album| album.title.to_lowercase().contains(&q));
            }
            if matches!(filter.as_str(), "artists" | "albums") {
                tracks.clear();
            }
            let top = (filter == "all" && !q.is_empty() && !artists.is_empty())
                .then(|| MusicSearchTop::Artist(artists.remove(0)));
            let playlists = if matches!(filter.as_str(), "all" | "playlists") {
                vec![MusicShelfPlaylist {
                    id: "pl-focus".to_string(),
                    title: "Focus Flow".to_string(),
                    subtitle: None,
                    thumbnail_url: "https://i.ytimg.com/vi/pl-focus/hqdefault.jpg".to_string(),
                }]
            } else {
                Vec::new()
            };
            Ok(MusicSearchResults {
                query,
                tracks,
                playlists,
                top,
                artists,
                albums,
            })
        })
    }

    fn music_artist(
        &self,
        id: Option<String>,
        name: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ArtistPage>> {
        Box::pin(async move {
            let artist = Self::demo_artists()
                .into_iter()
                .find(|artist| match &id {
                    Some(id) => artist.id == *id,
                    None => name
                        .as_deref()
                        .is_some_and(|name| artist.name.eq_ignore_ascii_case(name)),
                })
                .ok_or_else(|| BackendError::not_found("artist"))?;
            let top_tracks = Self::seed_tracks()
                .into_iter()
                .filter(|track| track.artist_id.as_deref() == Some(artist.id.as_str()))
                .collect();
            let releases = Self::demo_releases(&artist.id);
            let shelves = if releases.is_empty() {
                Vec::new()
            } else {
                vec![ArtistShelf {
                    title: "Albums".to_string(),
                    items: releases,
                    more: None,
                }]
            };
            Ok(ArtistPage {
                radio_id: Some(format!("RDEM{}", artist.id)),
                id: artist.id,
                name: artist.name,
                thumbnail_url: artist.thumbnail_url,
                audience: artist.subtitle,
                top_tracks,
                shelves,
                ..Default::default()
            })
        })
    }

    fn music_artist_releases(
        &self,
        more: CatalogMore,
    ) -> BoxedFut<'_, BackendResult<Vec<CatalogCard>>> {
        Box::pin(async move {
            let releases = Self::demo_releases(&more.id);
            if releases.is_empty() {
                return Err(BackendError::not_found("releases"));
            }
            Ok(releases)
        })
    }

    fn music_album(&self, id: String) -> BoxedFut<'_, BackendResult<AlbumPage>> {
        Box::pin(async move {
            let album = Self::demo_albums()
                .into_iter()
                .find(|album| album.id == id)
                .ok_or_else(|| BackendError::not_found(format!("album {id}")))?;
            let mut songs: Vec<Track> = Self::seed_tracks()
                .into_iter()
                .filter(|track| track.album_id.as_deref() == Some(id.as_str()))
                .collect();
            // One row the listener cannot play, so pages can show it greyed out.
            let mut locked = stub_track(&format!("{id}-bonus"));
            locked.title = "Bonus Track".to_string();
            songs.push(locked);
            let tracks = songs
                .into_iter()
                .enumerate()
                .map(|(index, track)| AlbumTrack {
                    number: index as u32 + 1,
                    playable: !track.id.ends_with("-bonus"),
                    track,
                })
                .collect();
            let artist = album.artist.unwrap_or_default();
            Ok(AlbumPage {
                id: album.id,
                title: album.title,
                artists: vec![ArtistRef {
                    name: artist.clone(),
                    id: album.artist_id.clone(),
                }],
                artist,
                artist_id: album.artist_id,
                year: album.year,
                release_kind: album.release_kind,
                thumbnail_url: album.thumbnail_url,
                tracks,
                ..Default::default()
            })
        })
    }

    fn music_radio(&self, id: String) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            Ok((0..5)
                .map(|i| {
                    let mut track = stub_track(&format!("radio-{id}-{i}"));
                    track.title = format!("Radio pick {i} for {id}");
                    track
                })
                .collect())
        })
    }

    fn music_playlist(&self, id: String) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            let local = self.with_inner(|inner| {
                inner
                    .playlists
                    .iter()
                    .find(|playlist| playlist.id == id)
                    .cloned()
            });
            if let Some(playlist) = local {
                return Ok(playlist);
            }
            Ok(Playlist {
                id: id.clone(),
                name: format!("Playlist {id}"),
                description: None,
                cover_url: None,
                tracks: Self::seed_tracks(),
                created_at: now_iso(),
                updated_at: now_iso(),
            })
        })
    }

    fn palette_for_url(
        &self,
        id: String,
        _url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<AdaptivePalette>> {
        Box::pin(async move {
            let hue = id.bytes().map(|b| b as u32).sum::<u32>() % 360;
            Ok(AdaptivePalette {
                ambient_primary: format!("oklch(0.28 0.09 {hue})"),
                ambient_secondary: format!("oklch(0.22 0.07 {})", (hue + 300) % 360),
                accent_luminous: format!("oklch(0.76 0.16 {})", (hue + 40) % 360),
                surface_tint: format!("oklch(0.16 0.03 {})", (hue + 280) % 360),
                is_light_art: hue % 2 == 0,
            })
        })
    }

    fn music_discover(
        &self,
        mode: String,
        mood: Option<String>,
        new_artists_only: bool,
        reroll: u64,
    ) -> BoxedFut<'_, BackendResult<DiscoveryFeed>> {
        Box::pin(async move {
            let seeds = Self::seed_tracks();
            let (excluded_known_count, known_ids) = self.with_inner(|inner| {
                let known: std::collections::HashSet<String> = inner
                    .history
                    .iter()
                    .map(|t| t.id.clone())
                    .chain(inner.liked.iter().map(|t| t.id.clone()))
                    .collect();
                (known.len(), known)
            });

            let mut catalog = vec![
                DiscoveryTrack {
                    track: Track {
                        id: "disc-1".to_string(),
                        title: "Midnight Harbour".to_string(),
                        artist: "Kuroshio Echo".to_string(),
                        artist_id: Some("ar-kuroshio".to_string()),
                        artists: Vec::new(),
                        album: Some("Harbour Lights".to_string()),
                        album_id: None,
                        duration_ms: 214_000,
                        thumbnail_url: "https://i.ytimg.com/vi/disc-1/hqdefault.jpg".to_string(),
                        is_explicit: false,
                        is_liked: false,
                        is_cached: false,
                        source: MediaSource::YouTubeMusic,
                        local_path: None,
                    },
                    reason: "Unheard pick matching your nocturnal synth affinity".to_string(),
                    is_new_artist: true,
                    seed_label: Some("Neon Rainfall".to_string()),
                },
                DiscoveryTrack {
                    track: Track {
                        id: "disc-2".to_string(),
                        title: "Amber Crosswalk".to_string(),
                        artist: "Nora Lin".to_string(),
                        artist_id: Some("ar-nora".to_string()),
                        artists: Vec::new(),
                        album: Some("After Rain".to_string()),
                        album_id: None,
                        duration_ms: 196_000,
                        thumbnail_url: "https://i.ytimg.com/vi/disc-2/hqdefault.jpg".to_string(),
                        is_explicit: false,
                        is_liked: false,
                        is_cached: false,
                        source: MediaSource::YouTubeMusic,
                        local_path: None,
                    },
                    reason: "Fresh artist in City Pop & Late Night mixes".to_string(),
                    is_new_artist: true,
                    seed_label: Some("city-pop".to_string()),
                },
                DiscoveryTrack {
                    track: seeds[1].clone(),
                    reason: "Taste bridge from Signal Bloom".to_string(),
                    is_new_artist: false,
                    seed_label: Some("Glass Corridor".to_string()),
                },
            ];
            catalog.retain(|entry| !known_ids.contains(&entry.track.id));
            if new_artists_only {
                catalog.retain(|entry| entry.is_new_artist);
            }
            if !catalog.is_empty() && reroll > 0 {
                let shift = (reroll as usize) % catalog.len();
                catalog.rotate_left(shift);
            }

            let mixes = self.music_mixes(mood.clone(), "US".to_string()).await?;
            let inner = self.inner.lock();
            catalog.retain(|entry| {
                !inner
                    .hidden_recommendations
                    .iter()
                    .any(|t| t.id == entry.track.id)
            });
            Ok(DiscoveryFeed {
                mode,
                mood,
                excluded_known_count,
                tracks: catalog,
                mixes,
            })
        })
    }

    fn music_mixes(
        &self,
        mood: Option<String>,
        country: String,
    ) -> BoxedFut<'_, BackendResult<Vec<PopularMix>>> {
        Box::pin(async move {
            let seeds = Self::seed_tracks();
            let mut mixes = vec![
                PopularMix {
                    id: "VLRDCLAK5uy_night_drive".to_string(),
                    title: "Night Drive Mix".to_string(),
                    subtitle: format!("Curated synth & nocturnal picks ({country})"),
                    thumbnail_url: "https://i.ytimg.com/vi/t1/hqdefault.jpg".to_string(),
                    mood: "night-drive".to_string(),
                    track_count_hint: Some(25),
                    unheard_ratio: Some(0.88),
                    tracks: seeds.iter().take(2).cloned().collect(),
                },
                PopularMix {
                    id: "VLRDCLAK5uy_city_pop".to_string(),
                    title: "City Pop Mix".to_string(),
                    subtitle: format!("Tokyo 80s & modern neo-city pop ({country})"),
                    thumbnail_url: "https://i.ytimg.com/vi/t2/hqdefault.jpg".to_string(),
                    mood: "city-pop".to_string(),
                    track_count_hint: Some(30),
                    unheard_ratio: Some(0.92),
                    tracks: seeds.iter().skip(1).take(2).cloned().collect(),
                },
                PopularMix {
                    id: "VLRDCLAK5uy_deep_focus".to_string(),
                    title: "Deep Focus Mix".to_string(),
                    subtitle: format!("Instrumental & ambient soundscapes ({country})"),
                    thumbnail_url: "https://i.ytimg.com/vi/t3/hqdefault.jpg".to_string(),
                    mood: "deep-focus".to_string(),
                    track_count_hint: Some(20),
                    unheard_ratio: Some(0.75),
                    tracks: seeds,
                },
            ];
            if let Some(m) = mood
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty() && *m != "all")
            {
                let m_lower = m.to_ascii_lowercase();
                mixes.retain(|mix| mix.mood.to_ascii_lowercase() == m_lower);
            }
            Ok(mixes)
        })
    }

    fn youtube_search(
        &self,
        query: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move {
            let mut items = Vec::new();
            for i in 0..6u32 {
                items.push(VideoItem {
                    id: format!("yt-{i}"),
                    title: format!("{query} — result {i}"),
                    channel: format!("Channel {i}"),
                    channel_id: Some(format!("ch-{i}")),
                    channel_avatar: None,
                    duration_ms: 60_000 * (i as u64 + 1),
                    view_count_text: Some(format!("{} views", 1_000 * (i + 1))),
                    published_text: Some("2 days ago".to_string()),
                    thumbnail_url: format!("https://i.ytimg.com/vi/yt-{i}/hqdefault.jpg"),
                    description: None,
                    is_short: i % 3 == 0,
                    chapters: Vec::new(),
                });
            }
            if hide_shorts {
                items.retain(|item| !item.is_short);
            }
            Ok(items)
        })
    }

    fn youtube_video(&self, id: String) -> BoxedFut<'_, BackendResult<VideoDetails>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty video id"));
            }
            let mut short_rel = stub_video(&format!("{id}-rel-short"));
            short_rel.is_short = true;
            Ok(VideoDetails {
                video: stub_video(&id),
                related: vec![
                    stub_video(&format!("{id}-rel-1")),
                    short_rel,
                    stub_video(&format!("{id}-rel-2")),
                ],
                has_music_counterpart: id.starts_with('m'),
                captions: vec![
                    CaptionTrack {
                        lang_code: "en".to_string(),
                        name: "English".to_string(),
                        is_asr: false,
                        base_url: format!("/api/youtube/captions/{id}?lang=en"),
                    },
                    CaptionTrack {
                        lang_code: "ja".to_string(),
                        name: "日本語".to_string(),
                        is_asr: false,
                        base_url: format!("/api/youtube/captions/{id}?lang=ja"),
                    },
                ],
                like_count_text: Some("42K".to_string()),
                subscriber_count_text: Some("180K".to_string()),
                is_live: false,
            })
        })
    }

    fn youtube_subscriptions(&self) -> BoxedFut<'_, BackendResult<Vec<ChannelSubscription>>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.subscriptions.clone())) })
    }

    fn youtube_subscribe(
        &self,
        channel_id: String,
        name: String,
        avatar_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ChannelSubscription>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let subscription = ChannelSubscription {
                    channel_id: channel_id.clone(),
                    name: name.clone(),
                    avatar_url: avatar_url.clone(),
                    subscribed_at: now_iso(),
                };
                if let Some(existing) = inner
                    .subscriptions
                    .iter_mut()
                    .find(|sub| sub.channel_id == channel_id)
                {
                    *existing = subscription.clone();
                } else {
                    inner.subscriptions.push(subscription.clone());
                }
                subscription
            }))
        })
    }

    fn youtube_unsubscribe(&self, channel_id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner
                    .subscriptions
                    .retain(|sub| sub.channel_id != channel_id);
            });
            Ok(())
        })
    }

    fn youtube_feed(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let mut items = inner.watch_later.clone();
                for subscription in &inner.subscriptions {
                    items.push(stub_video(&format!("feed-{}", subscription.channel_id)));
                }
                items
            }))
        })
    }

    fn youtube_watch_later(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.watch_later.clone())) })
    }

    fn youtube_add_watch_later(&self, item: VideoItem) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner.watch_later.retain(|existing| existing.id != item.id);
                inner.watch_later.push(item);
            });
            Ok(())
        })
    }

    fn youtube_remove_watch_later(&self, id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| inner.watch_later.retain(|item| item.id != id));
            Ok(())
        })
    }

    fn youtube_home(&self, hide_shorts: bool) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        Box::pin(async move {
            let mut short_item = stub_video("yt-home-short-1");
            short_item.title = "Quick Synth Jam #Shorts".to_string();
            short_item.is_short = true;
            let live_item = stub_video("yt-home-1");
            let mastering_item = stub_video("yt-home-2");
            let sections = vec![
                YouTubeSection {
                    title: "Studio Sessions & 4K Live".to_string(),
                    items: rytm_core::filter_shorts(vec![live_item, short_item], hide_shorts),
                },
                YouTubeSection {
                    title: "Systems & Mastering".to_string(),
                    items: vec![mastering_item],
                },
            ]
            .into_iter()
            .filter(|section| !section.items.is_empty())
            .collect();
            Ok(YouTubeHomeData {
                sections,
                continuation: None,
            })
        })
    }

    fn youtube_home_continuation(
        &self,
        token: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        Box::pin(async move {
            let token = token.trim().to_string();
            if token.is_empty() {
                return Err(BackendError::bad_request("empty continuation token"));
            }
            let mut short_item = stub_video(&format!("yt-home-{token}-short"));
            short_item.title = format!("Continuation Shorts ({token})");
            short_item.is_short = true;
            let picks: Vec<VideoItem> = (0..3u32)
                .map(|i| {
                    let mut item = stub_video(&format!("yt-home-{token}-{i}"));
                    item.title = format!("Continuation pick {i} · {token}");
                    item
                })
                .collect();
            let sections = vec![YouTubeSection {
                title: "Continued for you".to_string(),
                items: rytm_core::filter_shorts(
                    picks
                        .into_iter()
                        .chain(std::iter::once(short_item))
                        .collect(),
                    hide_shorts,
                ),
            }]
            .into_iter()
            .filter(|section| !section.items.is_empty())
            .collect();
            Ok(YouTubeHomeData {
                sections,
                continuation: None,
            })
        })
    }

    fn youtube_streams(&self, id: String) -> BoxedFut<'_, BackendResult<VideoStreamCatalog>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty video id"));
            }
            Ok(VideoStreamCatalog {
                video_id: id.clone(),
                formats: vec![
                    VideoFormatInfo {
                        itag: 313,
                        height: 2160,
                        width: 3840,
                        fps: 60,
                        bitrate: 18_500_000,
                        mime_type: "video/webm".to_string(),
                        codec: "vp9".to_string(),
                        is_muxed: false,
                        content_length: Some(420_000_000),
                    },
                    VideoFormatInfo {
                        itag: 137,
                        height: 1080,
                        width: 1920,
                        fps: 30,
                        bitrate: 3_400_000,
                        mime_type: "video/mp4".to_string(),
                        codec: "avc1.640028".to_string(),
                        is_muxed: false,
                        content_length: Some(78_000_000),
                    },
                    VideoFormatInfo {
                        itag: 18,
                        height: 360,
                        width: 640,
                        fps: 30,
                        bitrate: 520_000,
                        mime_type: "video/mp4".to_string(),
                        codec: "avc1.42001E, mp4a.40.2".to_string(),
                        is_muxed: true,
                        content_length: Some(14_000_000),
                    },
                ],
                best_audio_itag: Some(251),
                captions: vec![
                    CaptionTrack {
                        lang_code: "en".to_string(),
                        name: "English".to_string(),
                        is_asr: false,
                        base_url: format!("/api/youtube/captions/{id}?lang=en"),
                    },
                    CaptionTrack {
                        lang_code: "ja".to_string(),
                        name: "日本語".to_string(),
                        is_asr: false,
                        base_url: format!("/api/youtube/captions/{id}?lang=ja"),
                    },
                ],
                expires_in_secs: 21_600,
            })
        })
    }

    fn youtube_captions(
        &self,
        id: String,
        lang: Option<String>,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty video id"));
            }
            let lang = lang.unwrap_or_else(|| "en".to_string());
            if lang.starts_with("ja") {
                Ok(format!(
                    "WEBVTT\n\n00:00.000 --> 00:15.000\nUltraFastYT キャプション ({id})\n"
                ))
            } else {
                Ok(format!(
                    "WEBVTT\n\n00:00.000 --> 00:15.000\nUltraFastYT Captions ({id})\n"
                ))
            }
        })
    }

    fn youtube_talk_translate_status(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async move {
            Ok(TalkTranslateStatus {
                installed: true,
                running: true,
                managed_by_app: false,
                endpoint: "http://127.0.0.1:17860".to_string(),
                model_name: Some("plamo-3-translate-8b-Q4_K_M.gguf".to_string()),
                engine_label: "PLaMo 3 Translate (Local)".to_string(),
                credit: "translated by PLaMo".to_string(),
                error: None,
            })
        })
    }

    fn youtube_talk_translate_start(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        self.youtube_talk_translate_status()
    }

    fn youtube_talk_translate_stop(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async move {
            Ok(TalkTranslateStatus {
                installed: true,
                running: false,
                managed_by_app: false,
                endpoint: "http://127.0.0.1:17860".to_string(),
                model_name: Some("plamo-3-translate-8b-Q4_K_M.gguf".to_string()),
                engine_label: "PLaMo 3 Translate (Local)".to_string(),
                credit: "translated by PLaMo".to_string(),
                error: None,
            })
        })
    }

    fn youtube_talk_translate(
        &self,
        req: TalkTranslateRequest,
    ) -> BoxedFut<'_, BackendResult<TalkTranslateResponse>> {
        Box::pin(async move {
            let source_text = req.text.trim().to_string();
            if source_text.is_empty() {
                return Err(BackendError::bad_request("text must not be empty"));
            }
            let prefix = if req.easy_japanese {
                "[やさしい訳]"
            } else {
                "[訳]"
            };
            let translated = format!("{prefix} {source_text}");
            Ok(TalkTranslateResponse {
                ok: true,
                translated: translated.clone(),
                bubbles: vec![translated],
                source_text,
                engine: "PLaMo 3 Translate (Local)".to_string(),
                credit: "translated by PLaMo".to_string(),
            })
        })
    }

    fn youtube_comments(
        &self,
        id: String,
        limit: usize,
    ) -> BoxedFut<'_, BackendResult<Vec<YouTubeComment>>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty video id"));
            }
            let sample = vec![
                YouTubeComment {
                    id: format!("c-{id}-1"),
                    author: "@UltraFastStudio".to_string(),
                    author_channel_id: Some("ch-studio".to_string()),
                    avatar_url: Some("https://i.ytimg.com/mock/studio.jpg".to_string()),
                    text: "Mastered at 48 kHz Opus — let us know how the Cinema sync feels!"
                        .to_string(),
                    like_count_text: "420".to_string(),
                    published_text: "1 day ago".to_string(),
                    reply_count_text: Some("12".to_string()),
                    is_creator: true,
                    is_verified: true,
                },
                YouTubeComment {
                    id: format!("c-{id}-2"),
                    author: "@AudioListener".to_string(),
                    author_channel_id: Some("ch-listener".to_string()),
                    avatar_url: None,
                    text: "The zero-gap handoff from Music to Cinema is seamless.".to_string(),
                    like_count_text: "87".to_string(),
                    published_text: "5 hours ago".to_string(),
                    reply_count_text: None,
                    is_creator: false,
                    is_verified: false,
                },
            ];
            Ok(sample.into_iter().take(limit).collect())
        })
    }

    fn youtube_channel_videos(
        &self,
        channel_id: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<ChannelVideosPage>> {
        Box::pin(async move {
            if channel_id.is_empty() {
                return Err(BackendError::not_found("empty channel id"));
            }
            let mut v1 = stub_video(&format!("{channel_id}-v1"));
            v1.channel_id = Some(channel_id.clone());
            v1.channel = format!("Channel {channel_id}");
            let mut v2 = stub_video(&format!("{channel_id}-v2"));
            v2.channel_id = Some(channel_id.clone());
            v2.channel = format!("Channel {channel_id}");
            let mut short = stub_video(&format!("{channel_id}-short"));
            short.channel_id = Some(channel_id.clone());
            short.channel = format!("Channel {channel_id}");
            short.is_short = true;

            Ok(ChannelVideosPage {
                channel_name: format!("Channel {channel_id}"),
                channel_id,
                items: rytm_core::filter_shorts(vec![v1, short, v2], hide_shorts),
            })
        })
    }

    fn youtube_list_progress(&self) -> BoxedFut<'_, BackendResult<Vec<VideoProgressItem>>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let mut items: Vec<VideoProgressItem> =
                    inner.video_progress.values().cloned().collect();
                items.sort_by(|a, b| a.video_id.cmp(&b.video_id));
                items
            }))
        })
    }

    fn youtube_save_progress(
        &self,
        video_id: String,
        position_ms: u64,
        duration_ms: u64,
    ) -> BoxedFut<'_, BackendResult<Option<VideoProgressItem>>> {
        Box::pin(async move {
            if video_id.trim().is_empty() {
                return Err(BackendError::bad_request("empty video_id"));
            }
            Ok(self.with_inner(|inner| {
                let completed = duration_ms > 0
                    && position_ms.saturating_mul(100) >= duration_ms.saturating_mul(95);
                if position_ms == 0 || completed {
                    inner.video_progress.remove(&video_id);
                    None
                } else {
                    let item = VideoProgressItem {
                        video_id: video_id.clone(),
                        position_ms,
                        duration_ms,
                        updated_at: now_iso(),
                    };
                    inner.video_progress.insert(video_id, item.clone());
                    Some(item)
                }
            }))
        })
    }

    fn audio_devices(&self) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| AudioOutputState {
                active_device: inner.active_device.clone(),
                exclusive_active: inner.exclusive_active,
                devices: inner.devices.clone(),
            }))
        })
    }

    fn set_audio_output(
        &self,
        device_id: Option<String>,
        exclusive: bool,
    ) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        Box::pin(async move {
            let (output_state, snapshot) = self.with_inner(|inner| {
                let device_id = rytm_core::config::normalize_output_device(device_id.as_deref());
                let target_id = device_id.unwrap_or("default");
                let chosen = inner
                    .devices
                    .iter()
                    .find(|d| d.id == target_id)
                    .cloned()
                    .ok_or_else(|| BackendError::not_found(format!("audio device {target_id}")))?;
                let exclusive_active = exclusive && chosen.supports_exclusive;
                inner.active_device = chosen.id.clone();
                inner.exclusive_active = exclusive_active;
                inner.config.audio_output_device = device_id.map(str::to_owned);
                inner.config.wasapi_exclusive = exclusive;
                inner.player.snapshot.output_device = Some(chosen.id.clone());
                inner.player.snapshot.wasapi_exclusive_active = exclusive_active;
                inner.player.snapshot.output_revision =
                    inner.player.snapshot.output_revision.wrapping_add(1);
                let snapshot = inner.sync_snapshot();
                Ok::<_, BackendError>((
                    AudioOutputState {
                        active_device: chosen.id,
                        exclusive_active,
                        devices: inner.devices.clone(),
                    },
                    snapshot,
                ))
            })?;
            self.emit_state(&snapshot);
            Ok(output_state)
        })
    }

    fn snapshot(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.sync_snapshot())) })
    }

    fn play(&self, request: PlayRequest) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                if request.append_queue != Some(true) {
                    inner.picks += 1;
                }
                apply_play(inner, request);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn pause(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                apply_pause(inner);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn pause_video(&self, video_id: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let (paused, snapshot) = self.with_inner(|inner| {
                let current = inner.player.snapshot.current_video.as_ref();
                let paused = current.is_some_and(|video| video.id == video_id);
                if paused {
                    apply_pause(inner);
                }
                (paused, inner.sync_snapshot())
            });
            if paused {
                self.emit_state(&snapshot);
            }
            Ok(snapshot)
        })
    }

    fn resume(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                apply_resume(inner);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn next(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                apply_next(inner);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn prev(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                apply_prev(inner);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn play_queue_index_at(
        &self,
        index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| -> BackendResult<PlaybackSnapshot> {
                if revision.is_some_and(|r| r != inner.player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                let Some(track) = inner.player.jump_to_index(index) else {
                    return Err(BackendError::bad_request(format!(
                        "queue index {index} out of bounds"
                    )));
                };
                inner.player.set_status(PlaybackStatus::Playing);
                inner.history.push(track);
                Ok(inner.sync_snapshot())
            })?;
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn seek(&self, position_ms: u64) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                inner.player.seek(position_ms);
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn sync_position(&self, request: SyncPositionRequest) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let updated = self.with_inner(|inner| {
                inner
                    .player
                    .snapshot
                    .sync_browser_position(
                        request.position_ms,
                        request.duration_ms,
                        request.buffered_ms,
                        request.is_playing,
                    )
                    .then(|| inner.sync_snapshot())
            });
            if let Some(snapshot) = updated {
                self.emit_state(&snapshot);
            }
            Ok(())
        })
    }

    fn set_volume(
        &self,
        volume: Option<f32>,
        muted: Option<bool>,
        playback_rate: Option<f32>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                if let Some(v) = volume {
                    inner.player.set_volume(v);
                }
                if let Some(m) = muted {
                    inner.player.set_muted(m);
                }
                if let Some(rate) = playback_rate {
                    inner.player.snapshot.playback_rate =
                        rytm_core::state::clamp_playback_rate(rate);
                }
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn set_eq(&self, eq: rytm_core::EqSettings) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                inner.player.apply_eq(eq);
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn set_ab_loop(
        &self,
        a_ms: Option<u64>,
        b_ms: Option<u64>,
        clear: bool,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                let loop_range = if clear {
                    None
                } else {
                    let duration = inner.player.snapshot.duration_ms;
                    Some((a_ms.unwrap_or(0), b_ms.unwrap_or(duration)))
                };
                inner.player.snapshot.ab_loop = loop_range;
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn get_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.snapshot.queue.clone())) })
    }

    fn begin_pick(&self) -> u64 {
        self.with_inner(|inner| {
            inner.picks += 1;
            inner.picks
        })
    }

    fn enqueue(&self, request: EnqueueRequest) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                if request.pick.is_none_or(|pick| pick == inner.picks) {
                    apply_enqueue(inner, request);
                }
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot.queue)
        })
    }

    fn start_radio(&self, track: Track) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                let similar = Self::seed_tracks();
                let similar = similar.into_iter().filter(|seed| seed.id != track.id);
                let similar = similar.collect();
                inner.history.push(track.clone());
                inner.player.replace_queue(vec![track], 0);
                inner.player.append_radio(similar);
                inner.player.set_status(PlaybackStatus::Playing);
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn set_autoplay(&self, on: bool) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                apply_autoplay(inner, on);
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot.queue)
        })
    }

    fn play_next(&self, track: Track) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                inner.player.enqueue_next(track);
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot.queue)
        })
    }

    fn reorder_queue_at(
        &self,
        from_index: usize,
        to_index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let result = self.with_inner(|inner| {
                if revision.is_some_and(|r| r != inner.player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                apply_reorder(inner, from_index, to_index)?;
                Ok(inner.snapshot.clone())
            });
            match result {
                Ok(snapshot) => {
                    self.emit_state(&snapshot);
                    Ok(snapshot.queue)
                }
                Err(err) => Err(err),
            }
        })
    }

    fn remove_queue_item_at(
        &self,
        index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let result = self.with_inner(|inner| {
                if revision.is_some_and(|r| r != inner.player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                apply_remove(inner, index)?;
                Ok(inner.snapshot.clone())
            });
            match result {
                Ok(snapshot) => {
                    self.emit_state(&snapshot);
                    Ok(snapshot.queue)
                }
                Err(err) => Err(err),
            }
        })
    }

    fn undo_queue_removal(&self, revision: u64) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                if !inner.player.undo_queue_removal(revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                inner.sync_snapshot();
                Ok(inner.snapshot.clone())
            })?;
            self.emit_state(&snapshot);
            Ok(snapshot.queue)
        })
    }

    fn clear_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let snapshot = self.with_inner(|inner| {
                let was_youtube = inner.player.snapshot.axis == AppAxis::YouTube;
                let prev_status = inner.player.snapshot.status.clone();
                let prev_pos = inner.player.snapshot.position_ms;
                let prev_dur = inner.player.snapshot.duration_ms;
                let prev_buf = inner.player.snapshot.buffered_ms;
                inner.player.clear_queue();
                if was_youtube {
                    inner.player.snapshot.status = prev_status;
                    inner.player.snapshot.position_ms = prev_pos;
                    inner.player.snapshot.duration_ms = prev_dur;
                    inner.player.snapshot.buffered_ms = prev_buf;
                }
                inner.sync_snapshot()
            });
            self.emit_state(&snapshot);
            Ok(snapshot.queue)
        })
    }

    fn handoff(
        &self,
        to_axis: AppAxis,
        media_id: Option<String>,
        position_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let (snapshot, payload) = self.with_inner(|inner| {
                let payload = apply_handoff(inner, to_axis, media_id, position_ms);
                (inner.snapshot.clone(), payload)
            });
            self.emit(WsEvent::Handoff(payload));
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn spectrum(&self) -> BoxedFut<'_, BackendResult<SpectrumFrame>> {
        Box::pin(async move {
            let position_ms = self.with_inner(|inner| inner.snapshot.position_ms);
            let bands: Vec<f32> = (0..64)
                .map(|band| {
                    let t = position_ms as f32 / 1000.0 + band as f32 * 0.37;
                    let value = (t.sin() * 0.5 + 0.5) * 0.85 + 0.05;
                    value.min(1.0)
                })
                .collect();
            Ok(SpectrumFrame {
                bands,
                peak: 0.9,
                position_ms,
            })
        })
    }

    fn prefetch_media(&self, id: String, _is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::bad_request("empty media id"));
            }
            Ok(())
        })
    }

    fn video_ended(
        &self,
        media_id: String,
        sync_epoch: u64,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let (changed, snapshot) = self.with_inner(|inner| {
                let id_matches = media_id.is_empty()
                    || inner
                        .player
                        .snapshot
                        .current_video
                        .as_ref()
                        .map(|v| v.id == media_id)
                        .unwrap_or(false);
                let epoch_matches =
                    sync_epoch == 0 || sync_epoch == inner.player.snapshot.sync_epoch;
                if inner.player.snapshot.axis == AppAxis::YouTube && id_matches && epoch_matches {
                    inner.player.set_status(PlaybackStatus::Paused);
                    (true, inner.sync_snapshot())
                } else {
                    (false, inner.snapshot.clone())
                }
            });
            if changed {
                self.emit_state(&snapshot);
            }
            Ok(snapshot)
        })
    }

    fn sleep_timer_status(&self) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.sleep_timer.clone())) })
    }

    fn set_sleep_timer(
        &self,
        mode: String,
        minutes: Option<u32>,
    ) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        Box::pin(async move {
            let normalized = mode.trim().to_ascii_lowercase();
            self.with_inner(|inner| match normalized.as_str() {
                "off" => {
                    inner.sleep_timer = SleepTimerStatus {
                        active: false,
                        mode: "off".to_string(),
                        minutes: None,
                        remaining_ms: 0,
                        fading: false,
                        fired: false,
                    };
                    Ok(inner.sleep_timer.clone())
                }
                "end_of_track" => {
                    let remaining_ms = inner
                        .snapshot
                        .duration_ms
                        .saturating_sub(inner.snapshot.position_ms);
                    inner.sleep_timer = SleepTimerStatus {
                        active: true,
                        mode: "end_of_track".to_string(),
                        minutes: None,
                        remaining_ms,
                        fading: false,
                        fired: false,
                    };
                    Ok(inner.sleep_timer.clone())
                }
                "minutes" | "duration" | "countdown" => {
                    let mins = minutes.unwrap_or(30);
                    if mins == 0 {
                        inner.sleep_timer = SleepTimerStatus {
                            active: false,
                            mode: "off".to_string(),
                            minutes: None,
                            remaining_ms: 0,
                            fading: false,
                            fired: false,
                        };
                    } else {
                        inner.sleep_timer = SleepTimerStatus {
                            active: true,
                            mode: normalized,
                            minutes: Some(mins.min(480)),
                            remaining_ms: u64::from(mins.min(480)) * 60_000,
                            fading: false,
                            fired: false,
                        };
                    }
                    Ok(inner.sleep_timer.clone())
                }
                _ => Err(BackendError::bad_request(format!(
                    "unknown sleep timer mode: {mode}"
                ))),
            })
        })
    }

    fn play_local_file(&self, path: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return Err(BackendError::bad_request("empty file path"));
            }
            let title = Path::new(trimmed)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Local Track")
                .to_string();
            let track = Track {
                id: format!("local:{}", sanitize_cache_id(trimmed)),
                title,
                artist: "Local File".to_string(),
                artist_id: None,
                artists: Vec::new(),
                album: None,
                album_id: None,
                duration_ms: 180_000,
                thumbnail_url: String::new(),
                is_explicit: false,
                is_liked: false,
                is_cached: false,
                source: MediaSource::Local,
                local_path: Some(trimmed.to_string()),
            };
            let snapshot = self.with_inner(|inner| {
                apply_play(
                    inner,
                    PlayRequest {
                        track: Some(track),
                        axis: Some(AppAxis::Music),
                        ..Default::default()
                    },
                );
                inner.snapshot.clone()
            });
            self.emit_state(&snapshot);
            Ok(snapshot)
        })
    }

    fn list_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.liked.clone())) })
    }

    fn toggle_like(&self, track: Track) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                if let Some(pos) = inner.liked.iter().position(|liked| liked.id == track.id) {
                    inner.liked.remove(pos);
                    false
                } else {
                    let mut liked = track.clone();
                    liked.is_liked = true;
                    inner.liked.push(liked);
                    true
                }
            }))
        })
    }

    fn set_liked(&self, track: Track, liked: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner.liked.retain(|other| other.id != track.id);
                if liked {
                    let mut track = track.clone();
                    track.is_liked = true;
                    inner.liked.push(track);
                }
            });
            Ok(())
        })
    }

    fn list_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<Playlist>>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.playlists.clone())) })
    }

    fn create_playlist(
        &self,
        name: String,
        description: Option<String>,
        tracks: Vec<Track>,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let playlist = Playlist {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: name.clone(),
                    description: description.clone(),
                    cover_url: None,
                    tracks: tracks.clone(),
                    created_at: now_iso(),
                    updated_at: now_iso(),
                };
                inner.playlists.push(playlist.clone());
                playlist
            }))
        })
    }

    fn add_playlist_track(
        &self,
        playlist_id: String,
        track: Track,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                match inner.playlists.iter_mut().find(|p| p.id == playlist_id) {
                    Some(playlist) => {
                        playlist.tracks.push(track.clone());
                        playlist.updated_at = now_iso();
                        Ok(playlist.clone())
                    }
                    None => Err(BackendError::not_found(format!("playlist {playlist_id}"))),
                }
            })
        })
    }

    fn remove_playlist_track(
        &self,
        playlist_id: String,
        track_id: String,
        place: Option<PlaylistPlace>,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                let playlist = inner
                    .playlists
                    .iter_mut()
                    .find(|playlist| playlist.id == playlist_id)
                    .ok_or_else(|| BackendError::not_found(format!("playlist {playlist_id}")))?;
                let shown = &playlist.updated_at;
                let here = |(index, track): (usize, &Track)| {
                    let at = |place: &PlaylistPlace| {
                        place.index == index && place.updated_at == *shown
                    };
                    track.id == track_id && place.as_ref().is_none_or(at)
                };
                let Some(index) = playlist.tracks.iter().enumerate().position(here) else {
                    return Err(match place {
                        Some(_) => BackendError::bad_request("playlist_changed"),
                        None => BackendError::not_found(format!(
                            "track {track_id} in playlist {playlist_id}"
                        )),
                    });
                };
                playlist.tracks.remove(index);
                playlist.updated_at = now_iso();
                Ok(playlist.clone())
            })
        })
    }

    fn delete_playlist(&self, playlist_id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let removed = self.with_inner(|inner| {
                let pos = inner
                    .playlists
                    .iter()
                    .position(|playlist| playlist.id == playlist_id);
                if let Some(pos) = pos {
                    inner.playlists.remove(pos);
                }
                pos
            });
            if removed.is_some() {
                Ok(())
            } else {
                Err(BackendError::not_found(format!("playlist {playlist_id}")))
            }
        })
    }

    fn export_playlist(
        &self,
        playlist_id: String,
        format: ExportFormat,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            let playlist = self
                .with_inner(|inner| {
                    inner
                        .playlists
                        .iter()
                        .find(|playlist| playlist.id == playlist_id)
                        .cloned()
                })
                .ok_or_else(|| BackendError::not_found(format!("playlist {playlist_id}")))?;
            Ok(match format {
                ExportFormat::M3u8 => render_m3u8(&playlist),
                ExportFormat::Json => {
                    serde_json::to_string_pretty(&playlist).unwrap_or_else(|_| "{}".to_string())
                }
            })
        })
    }

    fn history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.history.clone())) })
    }

    fn stats(&self) -> BoxedFut<'_, BackendResult<ListeningStats>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let mut artists: BTreeMap<String, ArtistCount> = BTreeMap::new();
                let mut tracks: BTreeMap<String, TrackCount> = BTreeMap::new();
                let mut total_listen_ms = 0u64;
                for track in &inner.history {
                    total_listen_ms += track.duration_ms;
                    let artist =
                        artists
                            .entry(track.artist.clone())
                            .or_insert_with(|| ArtistCount {
                                artist: track.artist.clone(),
                                play_count: 0,
                                total_ms: 0,
                            });
                    artist.play_count += 1;
                    artist.total_ms += track.duration_ms;

                    let entry = tracks
                        .entry(track.id.clone())
                        .or_insert_with(|| TrackCount {
                            track: track.clone(),
                            play_count: 0,
                        });
                    entry.play_count += 1;
                }

                let mut top_artists: Vec<ArtistCount> = artists.into_values().collect();
                top_artists.sort_by(|a, b| {
                    b.play_count
                        .cmp(&a.play_count)
                        .then_with(|| a.artist.cmp(&b.artist))
                });
                top_artists.truncate(10);

                let mut top_tracks: Vec<TrackCount> = tracks.into_values().collect();
                top_tracks.sort_by(|a, b| b.play_count.cmp(&a.play_count));
                top_tracks.truncate(10);

                let total_plays = inner.history.len() as u64;
                let daily_counts = if total_plays > 0 {
                    vec![DailyListenCount {
                        date: Utc::now().date_naive().to_string(),
                        play_count: total_plays,
                        total_ms: total_listen_ms,
                    }]
                } else {
                    Vec::new()
                };

                ListeningStats {
                    total_plays,
                    total_listen_ms,
                    top_artists,
                    top_tracks,
                    daily_counts,
                }
            }))
        })
    }

    fn cache_summary(&self) -> BoxedFut<'_, BackendResult<CacheSummary>> {
        Box::pin(async move {
            let cache_dir = self.cache_dir.clone();
            Ok(self.with_inner(|inner| CacheSummary {
                entry_count: inner.cache_index.len(),
                total_bytes: inner.cache_index.values().map(|entry| entry.size).sum(),
                max_bytes: inner.config.cache_max_mb * 1024 * 1024,
                cache_dir: cache_dir.display().to_string(),
            }))
        })
    }

    fn clear_cache(&self) -> BoxedFut<'_, BackendResult<CacheSummary>> {
        Box::pin(async move {
            let removed: Vec<PathBuf> = self.with_inner(|inner| {
                let paths: Vec<PathBuf> = inner
                    .cache_index
                    .values()
                    .map(|entry| entry.path.clone())
                    .collect();
                inner.cache_index.clear();
                paths
            });
            for path in removed {
                let _ = std::fs::remove_file(path);
            }
            self.cache_summary().await
        })
    }

    fn lyrics(
        &self,
        id: String,
        title: Option<String>,
        artist: Option<String>,
        duration_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty track id"));
            }
            if self.inner.lock().instrumental_tracks.contains(&id) {
                return Ok(LyricsBundle::instrumental(id, "user:instrumental"));
            }
            let title = title.unwrap_or_else(|| "Unknown Title".to_string());
            let artist = artist.unwrap_or_else(|| "Unknown Artist".to_string());
            let total = duration_ms.unwrap_or(180_000).max(30_000);
            let step = total / 3;
            let texts = [
                format!("{artist} — {title}"),
                "Verse line one".to_string(),
                "Chorus, lift me higher".to_string(),
                "Outro fades to static".to_string(),
            ];
            let lines: Vec<LyricLine> = texts
                .iter()
                .enumerate()
                .map(|(i, text)| LyricLine {
                    time_ms: step * i as u64,
                    end_ms: if i + 1 < texts.len() {
                        Some(step * (i as u64 + 1))
                    } else {
                        Some(total)
                    },
                    text: text.clone(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                })
                .collect();
            Ok(LyricsBundle {
                track_id: id,
                synced: true,
                instrumental: false,
                source: "rytm-mock".to_string(),
                lines,
                plain: Some(texts.join("\n")),
            })
        })
    }

    fn refresh_lyrics(
        &self,
        id: String,
        title: Option<String>,
        artist: Option<String>,
        duration_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        Box::pin(async move {
            self.inner.lock().instrumental_tracks.remove(&id);
            self.lyrics(id, title, artist, duration_ms).await
        })
    }

    fn set_lyrics_instrumental(
        &self,
        id: String,
        instrumental: bool,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        Box::pin(async move {
            if instrumental {
                self.inner.lock().instrumental_tracks.insert(id.clone());
                self.lyrics(id, None, None, None).await
            } else {
                self.refresh_lyrics(id, None, None, None).await
            }
        })
    }

    fn track_chord_chart(
        &self,
        track_id: String,
        _transcribe: bool,
    ) -> BoxedFut<'_, BackendResult<Option<rytm_core::ChordChartUpdate>>> {
        Box::pin(async move {
            use rytm_core::{
                ChordChartJobStage, ChordChartUpdate, ChordSectionSpan, ChordSegment,
                MelodyContourNote, TrackChordChart,
            };
            let progression = ["Am7", "Dm7", "G7", "Cmaj7", "Fmaj7", "Bm7♭5", "E7", "Am7"];
            let chords = progression
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    let start_ms = index as u32 * 3200;
                    ChordSegment {
                        start_ms,
                        end_ms: start_ms + 3200,
                        label: label.into(),
                    }
                })
                .collect();
            let melody = [
                69, 72, 74, 77, 71, 74, 72, 76, 77, 76, 74, 71, 68, 71, 69, 72,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, pitch)| {
                let start_ms = index as u32 * 1600;
                MelodyContourNote {
                    start_ms,
                    end_ms: start_ms + 1200,
                    pitch,
                }
            })
            .collect();
            Ok(Some(ChordChartUpdate {
                track_id,
                stage: ChordChartJobStage::Ready,
                message: None,
                chart: Some(TrackChordChart {
                    duration_ms: 25_600,
                    bpm: Some(75.0),
                    key_label: Some("A minor".into()),
                    meter_label: Some("4/4".into()),
                    downbeats_ms: (0..25_600).step_by(3200).collect(),
                    chords,
                    melody,
                    sections: vec![
                        ChordSectionSpan {
                            start_ms: 0,
                            end_ms: 12_800,
                            label: "intro".into(),
                        },
                        ChordSectionSpan {
                            start_ms: 12_800,
                            end_ms: 25_600,
                            label: "verse".into(),
                        },
                    ],
                    ..Default::default()
                }),
            }))
        })
    }

    fn sheetsage_status(&self) -> BoxedFut<'_, BackendResult<rytm_core::SheetSageStatus>> {
        Box::pin(async move {
            let running = self.inner.lock().sheetsage_running;
            Ok(rytm_core::SheetSageStatus {
                installed: true,
                running,
                busy: false,
                managed_by_app: running,
                endpoint: rytm_core::DEFAULT_SHEETSAGE_ENDPOINT.into(),
                device: Some("cpu".into()),
                model_name: Some("SheetSage2".into()),
                engine_label: rytm_core::SHEETSAGE_ENGINE_LABEL.into(),
                license: rytm_core::SHEETSAGE_LICENSE_LABEL.into(),
                install_hint: if cfg!(windows) {
                    "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1"
                } else {
                    "bash scripts/install-sheetsage2.sh"
                }
                .into(),
                error: None,
            })
        })
    }

    fn sheetsage_start(&self) -> BoxedFut<'_, BackendResult<rytm_core::SheetSageStatus>> {
        Box::pin(async move {
            self.inner.lock().sheetsage_running = true;
            self.sheetsage_status().await
        })
    }

    fn sheetsage_stop(&self) -> BoxedFut<'_, BackendResult<rytm_core::SheetSageStatus>> {
        Box::pin(async move {
            self.inner.lock().sheetsage_running = false;
            self.sheetsage_status().await
        })
    }

    fn get_lyrics_offset(&self, track_id: String) -> BoxedFut<'_, BackendResult<i64>> {
        Box::pin(async move {
            if track_id.trim().is_empty() {
                return Err(BackendError::bad_request("empty track id"));
            }
            let offset = self.with_inner(|inner| {
                inner
                    .lyrics_offsets
                    .get(&track_id)
                    .copied()
                    .unwrap_or(0)
                    .clamp(-30_000, 30_000)
            });
            Ok(offset)
        })
    }

    fn set_lyrics_offset(
        &self,
        track_id: String,
        offset_ms: i64,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            if track_id.trim().is_empty() {
                return Err(BackendError::bad_request("empty track id"));
            }
            let clamped = offset_ms.clamp(-30_000, 30_000);
            self.with_inner(|inner| {
                if clamped == 0 {
                    inner.lyrics_offsets.remove(&track_id);
                } else {
                    inner.lyrics_offsets.insert(track_id, clamped);
                }
            });
            Ok(())
        })
    }

    fn track_waveform(
        &self,
        track_id: String,
    ) -> BoxedFut<'_, BackendResult<Option<WaveformUpdate>>> {
        Box::pin(async move {
            let known_duration = Self::seed_tracks()
                .into_iter()
                .find(|t| t.id == track_id)
                .map(|t| t.duration_ms)
                .or_else(|| {
                    self.with_inner(|inner| {
                        inner
                            .player
                            .snapshot
                            .current_track
                            .iter()
                            .chain(inner.player.snapshot.queue.items.iter())
                            .chain(inner.liked.iter())
                            .chain(inner.history.iter())
                            .chain(inner.playlists.iter().flat_map(|pl| pl.tracks.iter()))
                            .find(|t| t.id == track_id)
                            .map(|t| t.duration_ms)
                    })
                })
                .or_else(|| {
                    if track_id == "demo"
                        || (track_id.starts_with("local:") && track_id.len() > "local:".len())
                    {
                        Some(180_000)
                    } else {
                        None
                    }
                });

            Ok(known_duration.map(|dur| {
                let resolved_dur = if dur == 0 { 180_000 } else { dur };
                mock_waveform_fixture(track_id, resolved_dur)
            }))
        })
    }

    fn sponsorblock(
        &self,
        _id: String,
        _axis: Option<AppAxis>,
    ) -> BoxedFut<'_, BackendResult<Vec<SponsorSegment>>> {
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn resolve_stream(
        &self,
        id: String,
        is_video: bool,
    ) -> BoxedFut<'_, BackendResult<StreamResolution>> {
        self.resolve_stream_ex(id, is_video, None, None)
    }

    fn resolve_stream_ex(
        &self,
        id: String,
        is_video: bool,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> BoxedFut<'_, BackendResult<StreamResolution>> {
        Box::pin(async move {
            if id.is_empty() {
                return Err(BackendError::not_found("empty media id"));
            }
            let kind = if is_video { "video" } else { "audio" };
            let base = if self.upstream_base.is_empty() {
                "https://upstream.invalid".to_string()
            } else {
                self.upstream_base.clone()
            };
            let mut query_parts = Vec::new();
            if let Some(itag_val) = itag {
                query_parts.push(format!("itag={itag_val}"));
            }
            if let Some(height_val) = max_height {
                query_parts.push(format!("max_height={height_val}"));
            }
            let url = if query_parts.is_empty() {
                format!("{base}/stream/{kind}/{id}")
            } else {
                format!("{base}/stream/{kind}/{id}?{}", query_parts.join("&"))
            };
            let (mime_type, codec, bitrate) = match (is_video, itag) {
                (true, Some(313)) => ("video/webm".to_string(), "vp9".to_string(), 18_500_000),
                (true, Some(137)) => (
                    "video/mp4".to_string(),
                    "avc1.640028".to_string(),
                    3_400_000,
                ),
                (true, _) => ("video/mp4".to_string(), "h264".to_string(), 2_500_000),
                (false, _) => ("audio/mp4".to_string(), "aac".to_string(), 128_000),
            };
            Ok(StreamResolution {
                url,
                mime_type,
                content_length: (self.stream_content_length > 0)
                    .then_some(self.stream_content_length),
                bitrate,
                codec,
                is_video,
                itag,
                is_hls: false,
                user_agent: None,
            })
        })
    }

    fn invalidate_stream(&self, id: String, is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner.invalidated_streams.push((id, is_video));
            });
            Ok(())
        })
    }

    fn get_cached_audio_path(&self, id: String) -> BoxedFut<'_, Option<PathBuf>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                inner
                    .cache_index
                    .get(&id)
                    .map(|entry| entry.path.clone())
                    .filter(|path| Path::new(path).exists())
            })
        })
    }

    fn store_cached_audio(
        &self,
        id: String,
        mime_type: String,
        bytes: Vec<u8>,
    ) -> BoxedFut<'_, BackendResult<PathBuf>> {
        Box::pin(async move {
            let dir = self.cache_dir.clone();
            std::fs::create_dir_all(&dir)
                .map_err(|e| BackendError::Internal(format!("cache mkdir failed: {e}")))?;
            let path = dir.join(format!(
                "{}.{}",
                sanitize_cache_id(&id),
                ext_for_mime(&mime_type)
            ));
            std::fs::write(&path, &bytes)
                .map_err(|e| BackendError::Internal(format!("cache write failed: {e}")))?;
            self.with_inner(|inner| {
                inner.cache_index.insert(
                    id.clone(),
                    CachedEntry {
                        path: path.clone(),
                        mime: mime_type.clone(),
                        size: bytes.len() as u64,
                    },
                );
            });
            Ok(path)
        })
    }

    // ---------------------------------------------------------------- cloud playlists

    fn create_cloud_playlist(
        &self,
        title: String,
        description: String,
        privacy: String,
        video_ids: Vec<String>,
    ) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            let trimmed_title = title.trim().to_string();
            if trimmed_title.is_empty() {
                return Err(BackendError::bad_request("title must not be empty"));
            }
            let id = format!("pl-cloud-{}", uuid::Uuid::new_v4());
            let tracks: Vec<(String, String)> = video_ids
                .iter()
                .map(|vid| (vid.clone(), format!("set-{}", uuid::Uuid::new_v4())))
                .collect();
            let items: Vec<Value> = tracks
                .iter()
                .map(|(vid, set_id)| json!({ "video_id": vid, "set_video_id": set_id }))
                .collect();
            let subtitle = if description.trim().is_empty() {
                None
            } else {
                Some(format!("Cloud · {}", description.trim()))
            };
            let playlist = MockCloudPlaylist {
                id: id.clone(),
                title: trimmed_title.clone(),
                subtitle,
                thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
                tracks,
            };
            self.with_inner(|inner| inner.cloud_playlists.push(playlist));
            Ok(json!({
                "ok": true,
                "id": id,
                "title": trimmed_title,
                "description": description,
                "privacy": privacy,
                "video_ids": video_ids,
                "items": items,
            }))
        })
    }

    fn add_cloud_playlist_tracks(
        &self,
        playlist_id: String,
        video_ids: Vec<String>,
    ) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                let playlist = inner
                    .cloud_playlists
                    .iter_mut()
                    .find(|pl| pl.id == playlist_id)
                    .ok_or_else(|| {
                        BackendError::not_found(format!("cloud playlist {playlist_id}"))
                    })?;
                let mut added_items = Vec::with_capacity(video_ids.len());
                for vid in &video_ids {
                    let set_id = format!("set-{}", uuid::Uuid::new_v4());
                    playlist.tracks.push((vid.clone(), set_id.clone()));
                    added_items.push(json!({ "video_id": vid, "set_video_id": set_id }));
                }
                Ok(json!({
                    "ok": true,
                    "playlist_id": playlist.id,
                    "added": added_items.len(),
                    "total": playlist.tracks.len(),
                    "items": added_items,
                }))
            })
        })
    }

    fn remove_cloud_playlist_track(
        &self,
        playlist_id: String,
        video_id: String,
        set_video_id: Option<String>,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| {
                let playlist = inner
                    .cloud_playlists
                    .iter_mut()
                    .find(|pl| pl.id == playlist_id)
                    .ok_or_else(|| {
                        BackendError::not_found(format!("cloud playlist {playlist_id}"))
                    })?;
                let pos = playlist.tracks.iter().position(|(vid, sid)| {
                    *vid == video_id
                        && set_video_id
                            .as_deref()
                            .map(|expected| sid == expected)
                            .unwrap_or(true)
                });
                match pos {
                    Some(idx) => {
                        playlist.tracks.remove(idx);
                        Ok(())
                    }
                    None => Err(BackendError::not_found(format!(
                        "track {video_id} in cloud playlist {playlist_id}"
                    ))),
                }
            })
        })
    }

    // ---------------------------------------------------------------- AI assistant & credentials

    fn ai_get_config(&self) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move { Ok(self.with_inner(|inner| inner.ai.to_json())) })
    }

    fn ai_update_config(&self, body: Value) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                inner.ai.apply_fields(&body);
                inner.ai.to_json()
            }))
        })
    }

    fn ai_save_credentials(&self, body: Value) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                inner.ai.apply_fields(&body);
                inner.ai.has_credentials = true;
                let mut payload = inner.ai.to_json();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("ok".to_string(), json!(true));
                }
                payload
            }))
        })
    }

    fn ai_clear_credentials(&self, provider: Option<String>) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let matches_active = provider
                    .as_deref()
                    .map(|p| p.trim() == inner.ai.provider)
                    .unwrap_or(true);
                if matches_active {
                    inner.ai.has_credentials = false;
                    inner.ai.oauth_connected = false;
                }
                let mut payload = inner.ai.to_json();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("ok".to_string(), json!(true));
                }
                payload
            }))
        })
    }

    fn ai_start_oauth(&self, body: Value) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                inner.ai.apply_fields(&body);
                inner.ai.oauth_connected = true;
                inner.ai.has_credentials = true;
                json!({
                    "ok": true,
                    "provider": inner.ai.provider,
                    "model": inner.ai.model,
                    "mode": "mock",
                    "connected": inner.ai.is_connected(),
                    "message": "Mock OAuth PKCE session started",
                })
            }))
        })
    }

    fn ai_run(
        &self,
        prompt: String,
        run_id: Option<String>,
        provider: Option<String>,
    ) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            let clean = prompt.trim().to_string();
            if clean.is_empty() {
                return Err(BackendError::bad_request("prompt must not be empty"));
            }
            let run_id = run_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let provider =
                provider.unwrap_or_else(|| self.with_inner(|inner| inner.ai.provider.clone()));
            let step = json!({
                "run_id": run_id,
                "step_id": format!("step-{}", uuid::Uuid::new_v4()),
                "tool": "ui_snapshot",
                "status": "ok",
                "output": "Mock UI state inspected",
            });
            let reply = format!("Mock AI reply for: {clean}");
            let final_step = json!({ "run_id": run_id, "kind": "final", "summary": reply });
            self.emit(WsEvent::AiStep(step.clone()));
            self.emit(WsEvent::AiStep(final_step.clone()));
            Ok(json!({
                "ok": true,
                "provider": provider,
                "reply": reply,
                "steps": [step, final_step],
            }))
        })
    }

    fn ai_test_connection(&self) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            Ok(self.with_inner(|inner| {
                let connected = inner.ai.is_connected();
                let models = if inner.ai.provider == "ollama" {
                    json!(["llama3.2:latest", "qwen2.5:7b"])
                } else {
                    json!([inner.ai.model])
                };
                json!({
                    "ok": connected,
                    "provider": inner.ai.provider,
                    "model": inner.ai.model,
                    "latency_ms": 12u64,
                    "status_code": if connected { json!(200u16) } else { Value::Null },
                    "models": models,
                    "message": if connected {
                        format!("Mock connection ok for {}", inner.ai.provider)
                    } else {
                        format!("No credentials configured for {}", inner.ai.provider)
                    },
                })
            }))
        })
    }

    fn ai_list_ollama_models(
        &self,
        base_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            let resolved = base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("http://127.0.0.1:11434/v1")
                .to_string();
            Ok(json!({
                "ok": true,
                "reachable": true,
                "base_url": resolved,
                "models": ["llama3.2:latest", "qwen2.5:7b"],
                "message": "Found 2 model(s).",
            }))
        })
    }

    fn ai_propose_playlist(
        &self,
        req: ProposePlaylistRequest,
    ) -> BoxedFut<'_, BackendResult<PlaylistProposal>> {
        Box::pin(async move {
            let name = req.name.trim().to_string();
            if name.is_empty() {
                return Err(BackendError::bad_request("name must not be empty"));
            }
            if req.video_ids.is_empty() && req.queries.is_empty() {
                return Err(BackendError::bad_request(
                    "provide at least one of 'video_ids' or 'queries'",
                ));
            }
            let seeds = Self::seed_tracks();
            let mut seen = std::collections::HashSet::new();
            let mut tracks = Vec::new();
            let mut unresolved_queries = Vec::new();

            for id in req.video_ids {
                let clean = id.trim().to_string();
                if clean.is_empty() || !seen.insert(clean.clone()) {
                    continue;
                }
                if let Some(found) = seeds.iter().find(|t| t.id == clean) {
                    tracks.push(found.clone());
                } else {
                    tracks.push(Track {
                        id: clean.clone(),
                        title: format!("Track {clean}"),
                        artist: "Mock Artist".to_string(),
                        artist_id: None,
                        artists: Vec::new(),
                        album: None,
                        album_id: None,
                        duration_ms: 180_000,
                        thumbnail_url: String::new(),
                        is_explicit: false,
                        is_liked: false,
                        is_cached: false,
                        source: MediaSource::YouTubeMusic,
                        local_path: None,
                    });
                }
            }

            for query in req.queries {
                let q = query.trim().to_string();
                if q.is_empty() || q.eq_ignore_ascii_case("missing") {
                    if !q.is_empty() {
                        unresolved_queries.push(q);
                    }
                    continue;
                }
                let lower = q.to_ascii_lowercase();
                let picked = seeds
                    .iter()
                    .find(|t| {
                        !seen.contains(&t.id)
                            && (t.title.to_ascii_lowercase().contains(&lower)
                                || t.artist.to_ascii_lowercase().contains(&lower))
                    })
                    .or_else(|| seeds.iter().find(|t| !seen.contains(&t.id)))
                    .cloned();
                if let Some(track) = picked {
                    seen.insert(track.id.clone());
                    tracks.push(track);
                } else {
                    unresolved_queries.push(q);
                }
            }

            if tracks.is_empty() {
                return Err(BackendError::bad_request(
                    "no tracks could be resolved for playlist proposal",
                ));
            }

            let privacy = match req.privacy.as_deref().map(str::trim) {
                Some("public") => "public",
                Some("unlisted") => "unlisted",
                _ => "private",
            }
            .to_string();
            let proposal = PlaylistProposal {
                queue_copy: None,
                proposal_id: format!("prop-{}", uuid::Uuid::new_v4()),
                name: name.clone(),
                description: req.description,
                target: req.target,
                privacy,
                tracks,
                unresolved_queries,
                rationale: req.rationale,
                created_at_ms: Utc::now().timestamp_millis().max(0) as u64,
            };
            self.emit(WsEvent::AiStep(json!({
                "run_id": req.run_id,
                "step": 0,
                "kind": "playlist_proposal",
                "tool_name": "propose_playlist",
                "summary": format!("Proposed playlist '{}' ({} tracks)", proposal.name, proposal.tracks.len()),
                "proposal": proposal,
            })));
            Ok(proposal)
        })
    }

    fn ai_approve_playlist(
        &self,
        req: ApprovePlaylistProposalRequest,
    ) -> BoxedFut<'_, BackendResult<ApprovePlaylistProposalResponse>> {
        Box::pin(async move {
            let name = req.name.trim().to_string();
            if name.is_empty() {
                return Err(BackendError::bad_request("name must not be empty"));
            }
            if req.tracks.is_empty() {
                return Err(BackendError::bad_request("tracks must not be empty"));
            }
            let (playlist_id, track_count) = match req.target {
                PlaylistProposalTarget::Local => {
                    let pl = self
                        .create_playlist(name.clone(), req.description.clone(), req.tracks.clone())
                        .await?;
                    (pl.id, pl.tracks.len())
                }
                PlaylistProposalTarget::YoutubeCloud => {
                    let video_ids = req.tracks.iter().map(|t| t.id.clone()).collect();
                    let res = self
                        .create_cloud_playlist(
                            name.clone(),
                            req.description.clone().unwrap_or_default(),
                            req.privacy.unwrap_or_else(|| "private".to_string()),
                            video_ids,
                        )
                        .await?;
                    let id = res["id"].as_str().unwrap_or("PL_MOCK").to_string();
                    (id, req.tracks.len())
                }
            };
            let snapshot = if req.start_playback {
                let _ = self.switch_axis(AppAxis::Music).await?;
                self.enqueue(EnqueueRequest {
                    tracks: req.tracks,
                    play_now: Some(true),
                    shuffle: Some(false),
                    ..Default::default()
                })
                .await?;
                Some(self.snapshot().await?)
            } else {
                None
            };
            Ok(ApprovePlaylistProposalResponse {
                ok: true,
                target: req.target,
                playlist_id,
                playlist_name: name,
                track_count,
                started_playback: req.start_playback,
                snapshot,
            })
        })
    }

    // ---------------------------------------------------------------- UI command bridge & MCP

    fn ui_execute_command(&self, action: Value) -> BoxedFut<'_, BackendResult<Value>> {
        Box::pin(async move {
            let request_id = format!("ui-cmd-{}", uuid::Uuid::new_v4());
            self.emit(WsEvent::UiCommand {
                request_id: request_id.clone(),
                action: action.clone(),
            });
            Ok(json!({
                "ok": true,
                "request_id": request_id,
                "dispatched": true,
                "action": action,
            }))
        })
    }

    fn ui_submit_command_result(&self, result: Value) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.with_inner(|inner| inner.ui_command_results.push(result));
            Ok(())
        })
    }

    fn mcp_handle_rpc(&self, req: Value) -> BoxedFut<'_, BackendResult<Option<Value>>> {
        Box::pin(async move {
            let id = req.get("id").cloned();
            let Some(method) = req.get("method").and_then(Value::as_str) else {
                return Ok(id.map(|id| {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32600, "message": "Invalid Request" },
                    })
                }));
            };
            // JSON-RPC notifications omit `id` and expect no response body (204).
            let Some(id) = id else {
                return Ok(None);
            };
            let response = match method {
                "initialize" => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": "rytm-mock-mcp",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                    },
                }),
                "ping" => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {},
                }),
                "tools/list" => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [
                            {
                                "name": "player_state",
                                "description": "Read the current playback snapshot",
                                "inputSchema": { "type": "object", "properties": {} },
                            },
                            {
                                "name": "ui_command",
                                "description": "Dispatch a DOM bridge UI command",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": { "action": { "type": "object" } },
                                    "required": ["action"],
                                },
                            },
                        ],
                    },
                }),
                other => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("Method not found: {other}") },
                }),
            };
            Ok(Some(response))
        })
    }
}
