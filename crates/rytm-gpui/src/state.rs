use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

use gpui::Entity;
use gpui_component::input::{InputState, TextareaState};
use rytm_core::*;
use rytm_server::{AudioOutputState, BackendResult, RytmBackend, ServerState, SpectrumFrame};
use serde_json::Value;
use tokio::{runtime::Handle, sync::broadcast, task::JoinHandle};

use crate::{
    GpuiDesktopConfig, WindowAction,
    i18n::{Locale, Text, tr_pair},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MusicView {
    #[default]
    Home,
    Explore,
    Discover,
    Library,
    Stage,
    Eq,
    Search,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum YtView {
    #[default]
    Home,
    Cinema,
    Subscriptions,
    WatchLater,
    Search,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LibraryTab {
    #[default]
    Liked,
    Playlists,
    History,
    Stats,
    CloudLiked,
    CloudPlaylists,
    CloudHistory,
    Cache,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Account,
    Audio,
    Video,
    Storage,
    Security,
    Updates,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CopilotTab {
    #[default]
    Chat,
    Connection,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum VisualizerMode {
    #[default]
    Aurora,
    NeonBar,
    Radial,
    Prism,
    Off,
}

impl VisualizerMode {
    pub const ALL: [Self; 5] = [
        Self::Aurora,
        Self::NeonBar,
        Self::Radial,
        Self::Prism,
        Self::Off,
    ];
}

#[derive(Debug, Clone)]
pub struct AiUiMessage {
    pub role: String,
    pub text: String,
    pub step: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalUiStatus {
    Pending,
    Applying,
    Approved {
        playlist_id: String,
        started_playback: bool,
    },
    Dismissed,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct ProposalUiState {
    pub proposal: PlaylistProposal,
    pub status: ProposalUiStatus,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub seq: u64,
    pub level: String,
    pub message: String,
    pub received_at: Instant,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum LyricsOffsetSyncStatus {
    #[default]
    Idle,
    Loading(String),
    Loaded(String),
    Failed(String),
}

#[derive(Debug, Default, Clone)]
pub struct LyricsOffsetState {
    pub media_id: Option<String>,
    pub offset_ms: i64,
    pub sync_status: LyricsOffsetSyncStatus,
    pub in_flight_saves: HashSet<String>,
    pub pending_saves: HashMap<String, i64>,
}

impl LyricsOffsetState {
    pub fn adjusted_position(&self, position_ms: u64) -> u64 {
        position_ms.saturating_add_signed(self.offset_ms)
    }

    pub fn reset_for_track(&mut self) {
        self.media_id = None;
        self.offset_ms = 0;
        self.sync_status = LyricsOffsetSyncStatus::Idle;
    }

    pub fn needs_load(&self, track_id: &str) -> bool {
        if self.in_flight_saves.contains(track_id) || self.pending_saves.contains_key(track_id) {
            return false;
        }
        !matches!(
            &self.sync_status,
            LyricsOffsetSyncStatus::Loading(id) | LyricsOffsetSyncStatus::Loaded(id)
                if id == track_id
        )
    }

    pub fn begin_load(&mut self, track_id: &str) {
        self.sync_status = LyricsOffsetSyncStatus::Loading(track_id.to_string());
    }

    pub fn finish_load(&mut self, track_id: &str, offset_ms: i64) {
        self.media_id = Some(track_id.to_string());
        self.offset_ms = offset_ms.clamp(-30_000, 30_000);
        self.sync_status = LyricsOffsetSyncStatus::Loaded(track_id.to_string());
    }

    pub fn fail_load(&mut self, track_id: &str) {
        if matches!(&self.sync_status, LyricsOffsetSyncStatus::Loading(id) if id == track_id) {
            self.sync_status = LyricsOffsetSyncStatus::Failed(track_id.to_string());
        }
    }

    pub fn queue_save(&mut self, track_id: &str, offset_ms: i64) -> Option<(String, i64)> {
        let clamped = offset_ms.clamp(-30_000, 30_000);
        self.media_id = Some(track_id.to_string());
        self.offset_ms = clamped;
        self.sync_status = LyricsOffsetSyncStatus::Loaded(track_id.to_string());
        if self.in_flight_saves.contains(track_id) {
            self.pending_saves.insert(track_id.to_string(), clamped);
            None
        } else {
            self.in_flight_saves.insert(track_id.to_string());
            self.pending_saves.remove(track_id);
            Some((track_id.to_string(), clamped))
        }
    }

    pub fn finish_save(&mut self, track_id: &str) -> Option<(String, i64)> {
        self.in_flight_saves.remove(track_id);
        if let Some(next_offset) = self.pending_saves.remove(track_id) {
            self.in_flight_saves.insert(track_id.to_string());
            return Some((track_id.to_string(), next_offset));
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LyricsDisplayMode {
    #[default]
    Calm,
    Kinetic,
}

pub struct AppStore {
    pub runtime: Handle,
    pub server_state: Arc<ServerState>,
    pub local_base_url: String,
    pub api_token: String,
    pub data_dir: PathBuf,
    pub on_open_auth: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_window_action: Arc<dyn Fn(WindowAction) + Send + Sync>,
    pub on_drop_files: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    pub axis: AppAxis,
    pub music_view: MusicView,
    pub yt_view: YtView,
    pub copilot_open: bool,
    pub palette_open: bool,
    pub settings_open: bool,
    pub shortcuts_open: bool,
    pub queue_open: bool,
    pub talk_translate_open: bool,
    pub mini_mode: bool,
    pub fullscreen: bool,
    pub focus_mode: bool,
    pub locale: Locale,
    pub visualizer_mode: VisualizerMode,
    pub playback: PlaybackSnapshot,
    pub config: AppConfig,
    pub account: AccountStatus,
    pub audio_output: AudioOutputState,
    pub update_status: UpdateStatus,
    pub sleep_timer: SleepTimerStatus,
    pub spectrum: SpectrumFrame,
    pub lyrics: Option<LyricsBundle>,
    pub lyrics_offset: LyricsOffsetState,
    pub lyrics_font_scale: f32,
    pub lyrics_display_mode: LyricsDisplayMode,
    pub focus_lyrics_display_mode: LyricsDisplayMode,
    pub stage_queue_open: bool,
    pub spectrum_peaks: [f32; 64],
    pub spectrum_smooth: [f32; 64],
    pub library_tab: LibraryTab,
    pub settings_tab: SettingsTab,
    pub copilot_tab: CopilotTab,
    pub theme_popover_open: bool,
    pub account_popover_open: bool,
    pub speed_popover_open: bool,
    pub sleep_popover_open: bool,
    pub diagnostics_expanded: bool,
    pub scrub_hover_ratio: Option<f32>,
    pub scrub_dragging: bool,
    pub eq_dragging_band: Option<usize>,
    pub eq_hover_band: Option<usize>,
    pub eq_live_gains: [f32; 10],
    pub eq_preset_name: String,
    pub home: Option<MusicHomeData>,
    pub charts: Option<MusicChartsData>,
    pub discover: Option<DiscoveryFeed>,
    pub mixes: Vec<PopularMix>,
    pub explore_country: String,
    pub explore_genre: Option<String>,
    pub explore_genre_params: Option<String>,
    pub discover_mode: String,
    pub discover_mood: Option<String>,
    pub discover_new_artists: bool,
    pub discover_reroll: u64,
    pub liked: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub selected_playlist_id: Option<String>,
    pub selected_playlist: Option<Playlist>,
    pub confirm_delete_playlist_id: Option<String>,
    pub history: Vec<Track>,
    pub stats: Option<ListeningStats>,
    pub cache_summary: Option<CacheSummary>,
    pub cloud_liked: Vec<Track>,
    pub cloud_playlists: Vec<MusicShelfPlaylist>,
    pub cloud_history: Vec<Track>,
    pub yt_home: Option<YouTubeHomeData>,
    pub yt_subs: Vec<ChannelSubscription>,
    pub yt_feed: Vec<VideoItem>,
    pub yt_watch_later: Vec<VideoItem>,
    pub yt_search_results: Vec<VideoItem>,
    pub yt_watch: Option<VideoDetails>,
    pub yt_streams: Option<VideoStreamCatalog>,
    pub yt_comments: Vec<YouTubeComment>,
    pub sponsor_segments: Vec<SponsorSegment>,
    pub cinema_theater: bool,
    pub cinema_hud_visible: bool,
    pub cinema_chapters_open: bool,
    pub cinema_comments_open: bool,
    pub cinema_hide_shorts: bool,
    pub cinema_audio_only: bool,
    pub cinema_caption_lang: Option<String>,
    pub cinema_caption_vtt: Option<String>,
    pub cinema_quality: String,
    pub cinema_search_query: String,
    pub ai_messages: Vec<AiUiMessage>,
    pub ai_proposals: HashMap<String, ProposalUiState>,
    pub ai_busy: bool,
    pub pending_ai_confirm: Option<Value>,
    pub ai_settings: Option<Value>,
    pub ai_mcp_snippet: String,
    pub ab_a_ms: Option<u64>,
    pub ab_b_ms: Option<u64>,
    pub video_engine_label: String,
    pub video_sync: Option<VideoSyncFrame>,
    pub last_handoff: Option<HandoffPayload>,
    pub toasts: VecDeque<ToastItem>,
    next_toast_seq: u64,
    pub playback_received_at: Instant,
    clock_anchor_ms: u64,
    clock_anchor_at: Instant,
    pub cover_flow_animating: bool,
    pub anim_phase: f32,
    pub home_loading: bool,
    pub explore_loading: bool,
    pub discover_loading: bool,
    pub library_loading: bool,
    pub yt_home_loading: bool,
    pub yt_watch_loading: bool,
    pub lyrics_loading_for: Option<String>,
    pub last_watch_video_id: Option<String>,
    pub palette_query: String,
    pub palette_selected: usize,
    pub palette_music_results: Option<MusicSearchResults>,
    pub palette_yt_results: Vec<VideoItem>,
    pub palette_input: Option<Entity<InputState>>,
    pub copilot_input: Option<Entity<TextareaState>>,
    pub copilot_api_key_input: Option<Entity<InputState>>,
    pub copilot_base_url_input: Option<Entity<InputState>>,
    pub copilot_model_input: Option<Entity<InputState>>,
    pub cinema_search_input: Option<Entity<InputState>>,
    pub new_playlist_input: Option<Entity<InputState>>,
    pub playlist_rename_input: Option<Entity<InputState>>,
    pub wallpaper_url_input: Option<Entity<InputState>>,
}

impl AppStore {
    pub(crate) fn new(cfg: &GpuiDesktopConfig) -> Self {
        let config = cfg.initial_config.clone();
        Self {
            runtime: cfg.runtime.clone(),
            server_state: cfg.server_state.clone(),
            local_base_url: cfg.local_base_url.clone(),
            api_token: cfg.server_state.token.clone(),
            data_dir: cfg.data_dir.clone(),
            on_open_auth: cfg.on_open_auth.clone(),
            on_window_action: cfg.on_window_action.clone(),
            on_drop_files: cfg.on_drop_files.clone(),
            axis: cfg.initial_axis,
            music_view: MusicView::Home,
            yt_view: YtView::Home,
            copilot_open: false,
            palette_open: false,
            settings_open: false,
            shortcuts_open: false,
            queue_open: false,
            talk_translate_open: false,
            mini_mode: cfg.initial_mini,
            fullscreen: false,
            focus_mode: false,
            locale: Locale::resolve(&config.locale),
            visualizer_mode: VisualizerMode::Aurora,
            playback: PlaybackSnapshot {
                axis: cfg.initial_axis,
                ..Default::default()
            },
            config: config.clone(),
            account: AccountStatus::default(),
            audio_output: AudioOutputState::default(),
            update_status: UpdateStatus::default(),
            sleep_timer: SleepTimerStatus::default(),
            spectrum: SpectrumFrame {
                bands: Vec::new(),
                peak: 0.0,
                position_ms: 0,
            },
            lyrics: None,
            lyrics_offset: LyricsOffsetState::default(),
            lyrics_font_scale: 1.0,
            lyrics_display_mode: LyricsDisplayMode::Calm,
            focus_lyrics_display_mode: LyricsDisplayMode::Kinetic,
            stage_queue_open: true,
            spectrum_peaks: [0.0; 64],
            spectrum_smooth: [0.0; 64],
            library_tab: LibraryTab::Liked,
            settings_tab: SettingsTab::General,
            copilot_tab: CopilotTab::Chat,
            theme_popover_open: false,
            account_popover_open: false,
            speed_popover_open: false,
            sleep_popover_open: false,
            diagnostics_expanded: false,
            scrub_hover_ratio: None,
            scrub_dragging: false,
            eq_dragging_band: None,
            eq_hover_band: None,
            eq_live_gains: config.eq.bands_db,
            eq_preset_name: config.eq.preset.clone(),
            home: None,
            charts: None,
            discover: None,
            mixes: Vec::new(),
            explore_country: "JP".to_string(),
            explore_genre: None,
            explore_genre_params: None,
            discover_mode: "quick_picks".to_string(),
            discover_mood: None,
            discover_new_artists: false,
            discover_reroll: 0,
            liked: Vec::new(),
            playlists: Vec::new(),
            selected_playlist_id: None,
            selected_playlist: None,
            confirm_delete_playlist_id: None,
            history: Vec::new(),
            stats: None,
            cache_summary: None,
            cloud_liked: Vec::new(),
            cloud_playlists: Vec::new(),
            cloud_history: Vec::new(),
            yt_home: None,
            yt_subs: Vec::new(),
            yt_feed: Vec::new(),
            yt_watch_later: Vec::new(),
            yt_search_results: Vec::new(),
            yt_watch: None,
            yt_streams: None,
            yt_comments: Vec::new(),
            sponsor_segments: Vec::new(),
            cinema_theater: false,
            cinema_hud_visible: true,
            cinema_chapters_open: false,
            cinema_comments_open: false,
            cinema_hide_shorts: config.hide_shorts,
            cinema_audio_only: false,
            cinema_caption_lang: None,
            cinema_caption_vtt: None,
            cinema_quality: config.video_preferred_quality.clone(),
            cinema_search_query: String::new(),
            ai_messages: Vec::new(),
            ai_proposals: HashMap::new(),
            ai_busy: false,
            pending_ai_confirm: None,
            ai_settings: None,
            ai_mcp_snippet: String::new(),
            ab_a_ms: None,
            ab_b_ms: None,
            video_engine_label: crate::video::StubVideoEngine::LABEL.into(),
            video_sync: None,
            last_handoff: None,
            toasts: VecDeque::new(),
            next_toast_seq: 0,
            playback_received_at: Instant::now(),
            clock_anchor_ms: 0,
            clock_anchor_at: Instant::now(),
            cover_flow_animating: false,
            anim_phase: 0.0,
            home_loading: false,
            explore_loading: false,
            discover_loading: false,
            library_loading: false,
            yt_home_loading: false,
            yt_watch_loading: false,
            lyrics_loading_for: None,
            last_watch_video_id: None,
            palette_query: String::new(),
            palette_selected: 0,
            palette_music_results: None,
            palette_yt_results: Vec::new(),
            palette_input: None,
            copilot_input: None,
            copilot_api_key_input: None,
            copilot_base_url_input: None,
            copilot_model_input: None,
            cinema_search_input: None,
            new_playlist_input: None,
            playlist_rename_input: None,
            wallpaper_url_input: None,
        }
    }

    pub fn tr(&self, text: Text) -> &'static str {
        text.in_locale(self.locale)
    }

    pub const fn t(&self, en: &'static str, ja: &'static str) -> &'static str {
        tr_pair(self.locale, en, ja)
    }

    pub fn step_anim_phase(&mut self, dt_secs: f32) {
        self.anim_phase = (self.anim_phase + dt_secs.max(0.0)) % (std::f32::consts::TAU * 100.0);
    }

    pub fn is_loading_any(&self) -> bool {
        matches!(self.playback.status, PlaybackStatus::Loading)
            || self.home_loading
            || self.explore_loading
            || self.discover_loading
            || self.library_loading
            || self.yt_home_loading
            || self.yt_watch_loading
            || self.lyrics_loading_for.is_some()
            || self.ai_busy
    }

    pub fn close_popovers(&mut self) {
        self.theme_popover_open = false;
        self.account_popover_open = false;
        self.speed_popover_open = false;
        self.sleep_popover_open = false;
    }

    pub fn step_spectrum_smoothing(&mut self, dt_secs: f32) {
        let rise = (dt_secs * 24.0).clamp(0.15, 0.9);
        let fall = (dt_secs * 9.0).clamp(0.05, 0.5);
        let peak_decay = dt_secs * 0.45;
        for i in 0..64 {
            let target = self
                .spectrum
                .bands
                .get(i)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let cur = self.spectrum_smooth[i];
            self.spectrum_smooth[i] = if target > cur {
                cur + (target - cur) * rise
            } else {
                (cur - (cur - target) * fall).max(0.0)
            };
            let next = self.spectrum_smooth[i];
            self.spectrum_peaks[i] = if next >= self.spectrum_peaks[i] {
                next
            } else {
                (self.spectrum_peaks[i] - peak_decay).max(next)
            };
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WsEvent> {
        self.server_state.ws.subscribe()
    }

    pub fn spawn_backend<F, Fut, T>(&self, operation: F) -> JoinHandle<T>
    where
        F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let backend = self.server_state.backend.clone();
        self.runtime.spawn(async move { operation(backend).await })
    }

    pub fn set_config(&mut self, config: AppConfig) {
        self.locale = Locale::resolve(&config.locale);
        self.config = config;
    }

    pub fn set_playback(&mut self, snapshot: PlaybackSnapshot) {
        let was_playing = self.playback.status == PlaybackStatus::Playing;
        let current_predicted = self.playback_position_ms();
        let media_changed = self.playback.audio_media_id != snapshot.audio_media_id
            || self.playback.current_track.as_ref().map(|track| &track.id)
                != snapshot.current_track.as_ref().map(|track| &track.id)
            || self.playback.current_video.as_ref().map(|video| &video.id)
                != snapshot.current_video.as_ref().map(|video| &video.id);
        if media_changed {
            self.lyrics = None;
            self.lyrics_offset.reset_for_track();
            if snapshot.axis == AppAxis::YouTube && snapshot.current_video.is_some() {
                self.yt_view = YtView::Cinema;
            }
        }
        if media_changed || snapshot.sync_epoch > self.playback.sync_epoch {
            self.video_sync = None;
        }
        if media_changed || self.playback.ab_loop != snapshot.ab_loop {
            (self.ab_a_ms, self.ab_b_ms) = snapshot
                .ab_loop
                .map_or((None, None), |(a, b)| (Some(a), Some(b)));
        }
        if self.eq_dragging_band.is_none() {
            self.eq_live_gains = snapshot.eq.bands_db;
            self.eq_preset_name = snapshot.eq.preset.clone();
        }
        let now = Instant::now();
        let seek_or_reset = media_changed
            || snapshot.status != PlaybackStatus::Playing
            || !was_playing
            || snapshot.position_ms.abs_diff(current_predicted) > 200;
        if seek_or_reset {
            self.clock_anchor_ms = snapshot.position_ms;
            self.clock_anchor_at = now;
        }
        self.axis = snapshot.axis;
        self.playback = snapshot;
        self.playback_received_at = now;
    }

    fn sync_clock_pll(&mut self, target_ms: u64) {
        let pred_ms = self.playback_position_ms();
        let diff_ms = target_ms.abs_diff(pred_ms);
        self.clock_anchor_ms = if diff_ms > 180 {
            target_ms
        } else {
            let err_ms = i128::from(target_ms) - i128::from(pred_ms);
            (i128::from(pred_ms) + err_ms / 4).clamp(0, i128::from(u64::MAX)) as u64
        };
        self.clock_anchor_at = Instant::now();
    }

    pub fn playback_position_ms(&self) -> u64 {
        let duration = self.playback.duration_ms;
        if self.playback.status != PlaybackStatus::Playing {
            return self.clock_anchor_ms;
        }
        let elapsed_ms = (self.clock_anchor_at.elapsed().as_secs_f64()
            * 1_000.0
            * f64::from(self.playback.playback_rate.max(0.0)))
        .min(600.0);
        let extrapolated = self
            .clock_anchor_ms
            .saturating_add(elapsed_ms.round() as u64);
        if duration == 0 {
            extrapolated
        } else {
            extrapolated.min(duration)
        }
    }

    pub fn reset_clock(&mut self, position_ms: u64) {
        self.clock_anchor_ms = position_ms;
        self.clock_anchor_at = Instant::now();
    }

    pub fn active_lyrics_display_mode(&self) -> LyricsDisplayMode {
        if self.focus_mode || self.fullscreen {
            self.focus_lyrics_display_mode
        } else {
            self.lyrics_display_mode
        }
    }

    pub fn set_active_lyrics_display_mode(&mut self, mode: LyricsDisplayMode) {
        if self.focus_mode || self.fullscreen {
            self.focus_lyrics_display_mode = mode;
        } else {
            self.lyrics_display_mode = mode;
        }
    }

    pub fn toast(&mut self, level: impl Into<String>, message: impl Into<String>) {
        const MAX_TOASTS: usize = 8;
        if self.toasts.len() >= MAX_TOASTS {
            self.toasts.pop_front();
        }
        self.next_toast_seq = self.next_toast_seq.saturating_add(1);
        self.toasts.push_back(ToastItem {
            seq: self.next_toast_seq,
            level: level.into(),
            message: message.into(),
            received_at: Instant::now(),
        });
    }

    pub fn apply_ws_event(&mut self, event: WsEvent) -> Option<(String, Value)> {
        match event {
            WsEvent::State(snapshot) => self.set_playback(snapshot),
            WsEvent::Spectrum {
                bands,
                peak,
                position_ms,
            } => {
                if self.playback.status == PlaybackStatus::Playing {
                    self.sync_clock_pll(position_ms);
                }
                self.spectrum = SpectrumFrame {
                    bands,
                    peak,
                    position_ms,
                };
            }
            WsEvent::Toast { level, message } => self.toast(level, message),
            WsEvent::Handoff(payload) => {
                self.axis = payload.to_axis;
                if payload.to_axis == AppAxis::YouTube {
                    self.yt_view = YtView::Cinema;
                }
                self.last_handoff = Some(payload);
            }
            WsEvent::SponsorSkipped { category, saved_ms } => {
                self.toast(
                    "info",
                    format!(
                        "{} · {category} · {:.1}s",
                        self.tr(Text::SponsorSkipped),
                        saved_ms as f64 / 1_000.0
                    ),
                );
            }
            WsEvent::Auth(account) => {
                self.account = account;
                self.cloud_liked.clear();
                self.cloud_playlists.clear();
                self.cloud_history.clear();
                self.yt_subs.clear();
                self.yt_watch_later.clear();
            }
            WsEvent::Loudness(frame) => self.playback.loudness = Some(frame),
            WsEvent::SignalPath(path) => self.playback.signal_path = Some(path),
            WsEvent::VideoSync(frame) => {
                let active_id = self
                    .playback
                    .current_video
                    .as_ref()
                    .map(|video| video.id.as_str())
                    .or_else(|| {
                        self.playback
                            .current_track
                            .as_ref()
                            .map(|track| track.id.as_str())
                    });
                if active_id != Some(frame.media_id.as_str()) {
                    return None;
                }
                if frame.sync_epoch < self.playback.sync_epoch {
                    return None;
                }
                if let Some(prev) = self
                    .video_sync
                    .as_ref()
                    .filter(|prev| prev.media_id == frame.media_id)
                    && (frame.sync_epoch < prev.sync_epoch
                        || (frame.sync_epoch == prev.sync_epoch && frame.seq <= prev.seq))
                {
                    return None;
                }
                if self.playback.status == PlaybackStatus::Playing && frame.running {
                    self.sync_clock_pll(frame.media_pts_ms);
                }
                self.video_sync = Some(frame);
            }
            WsEvent::SleepTimer(status) => self.sleep_timer = status,
            WsEvent::LyricsUpdated(bundle) => {
                if self
                    .playback
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == bundle.track_id)
                {
                    self.lyrics = Some(bundle);
                }
            }
            WsEvent::UiCommand { request_id, action } => return Some((request_id, action)),
            WsEvent::AiStep(step) => {
                match step.get("kind").and_then(Value::as_str) {
                    Some("tool_start" | "tool_result") => self.ai_busy = true,
                    Some("playlist_proposal") => {
                        if let Some(raw_proposal) = step.get("proposal")
                            && let Ok(proposal) =
                                serde_json::from_value::<PlaylistProposal>(raw_proposal.clone())
                        {
                            self.ai_proposals.insert(
                                proposal.proposal_id.clone(),
                                ProposalUiState {
                                    proposal,
                                    status: ProposalUiStatus::Pending,
                                },
                            );
                        }
                    }
                    Some("final" | "cancelled" | "error") => {
                        self.ai_busy = false;
                        self.pending_ai_confirm = None;
                    }
                    _ => {}
                }
                if self.ai_messages.len() >= 256 {
                    self.ai_messages.remove(0);
                }
                self.ai_messages.push(AiUiMessage {
                    role: "assistant".into(),
                    text: step
                        .get("summary")
                        .or_else(|| step.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    step: Some(step),
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackCommand {
    Toggle,
    Play,
    Pause,
    Next,
    Previous,
    JumpQueue(usize),
    Seek(u64),
    SeekBy(i64),
    VolumeBy(f32),
    ToggleMute,
    Axis(AppAxis),
}

impl PlaybackCommand {
    pub async fn execute(self, backend: &dyn RytmBackend) -> BackendResult<PlaybackSnapshot> {
        match self {
            Self::Toggle => match backend.snapshot().await?.status {
                PlaybackStatus::Playing | PlaybackStatus::Loading => backend.pause().await,
                _ => backend.resume().await,
            },
            Self::Play => backend.resume().await,
            Self::Pause => backend.pause().await,
            Self::Next => backend.next().await,
            Self::Previous => backend.prev().await,
            Self::JumpQueue(index) => backend.play_queue_index(index).await,
            Self::Seek(position) => backend.seek(position).await,
            Self::SeekBy(delta) => {
                let state = backend.snapshot().await?;
                backend
                    .seek(state.position_ms.saturating_add_signed(delta))
                    .await
            }
            Self::VolumeBy(delta) => {
                let state = backend.snapshot().await?;
                backend
                    .set_volume(Some((state.volume + delta).clamp(0.0, 1.0)), None, None)
                    .await
            }
            Self::ToggleMute => {
                let muted = backend.snapshot().await?.muted;
                backend.set_volume(None, Some(!muted), None).await
            }
            Self::Axis(axis) => backend.switch_axis(axis).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AppStore;
    use crate::GpuiDesktopConfig;
    use rytm_core::{AppAxis, AppConfig, PlaybackSnapshot, PlaybackStatus};

    #[test]
    fn anim_phase_wraps_and_loading_flag_tracks_pending_surfaces() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let backend = std::sync::Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let state = std::sync::Arc::new(rytm_server::ServerState::new(backend, "tok"));
        let cfg = GpuiDesktopConfig {
            runtime: rt.handle().clone(),
            server_state: state,
            data_dir: std::env::temp_dir(),
            local_base_url: "http://127.0.0.1:0".into(),
            initial_axis: AppAxis::Music,
            initial_config: AppConfig::default(),
            initial_mini: false,
            no_tray: true,
            on_open_auth: std::sync::Arc::new(|_| {}),
            on_window_action: std::sync::Arc::new(|_| {}),
            on_drop_files: std::sync::Arc::new(|_| {}),
            stop_playback: std::sync::Arc::new(|| {}),
        };
        let mut store = AppStore::new(&cfg);
        assert!(!store.is_loading_any());
        store.yt_home_loading = true;
        assert!(store.is_loading_any());
        store.yt_home_loading = false;
        store.set_playback(PlaybackSnapshot {
            status: PlaybackStatus::Loading,
            ..Default::default()
        });
        assert!(store.is_loading_any());
        store.step_anim_phase(0.5);
        assert!((store.anim_phase - 0.5).abs() < 1e-4);
        store.step_anim_phase(700.0);
        assert!(store.anim_phase >= 0.0 && store.anim_phase < std::f32::consts::TAU * 100.0);
    }

    fn test_store() -> (tokio::runtime::Runtime, AppStore) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let backend = std::sync::Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let state = std::sync::Arc::new(rytm_server::ServerState::new(backend, "tok"));
        let cfg = GpuiDesktopConfig {
            runtime: rt.handle().clone(),
            server_state: state,
            data_dir: std::env::temp_dir(),
            local_base_url: "http://127.0.0.1:0".into(),
            initial_axis: AppAxis::Music,
            initial_config: AppConfig::default(),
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

    #[test]
    fn spectrum_pll_soft_tracks_and_hard_snaps_on_seek() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            status: PlaybackStatus::Playing,
            position_ms: 10_000,
            duration_ms: 180_000,
            playback_rate: 1.0,
            ..Default::default()
        });
        store.apply_ws_event(rytm_core::WsEvent::Spectrum {
            bands: Vec::new(),
            peak: 0.0,
            position_ms: 10_080,
        });
        let soft_pos = store.playback_position_ms();
        assert!(
            (10_015..=10_050).contains(&soft_pos),
            "expected soft PLL blend near 10020ms, got {soft_pos}"
        );

        store.apply_ws_event(rytm_core::WsEvent::Spectrum {
            bands: Vec::new(),
            peak: 0.0,
            position_ms: 45_000,
        });
        let snapped_pos = store.playback_position_ms();
        assert!(
            (45_000..=45_050).contains(&snapped_pos),
            "expected hard snap near 45000ms, got {snapped_pos}"
        );
    }

    #[test]
    fn playback_position_bounds_runaway_drift() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            status: PlaybackStatus::Playing,
            position_ms: 5_000,
            duration_ms: 180_000,
            playback_rate: 1.0,
            ..Default::default()
        });
        store.clock_anchor_at = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(10))
            .unwrap();
        let pos = store.playback_position_ms();
        assert!(
            pos <= 5_600,
            "expected bounded extrapolation <= 5600ms, got {pos}"
        );

        store.set_playback(PlaybackSnapshot {
            status: PlaybackStatus::Paused,
            position_ms: 5_000,
            duration_ms: 180_000,
            playback_rate: 1.0,
            ..Default::default()
        });
        assert_eq!(store.playback_position_ms(), 5_000);
    }

    #[test]
    fn lyrics_offset_state_retries_failed_load_and_coalesces_writes() {
        let mut state = super::LyricsOffsetState::default();
        assert!(state.needs_load("t1"));
        state.begin_load("t1");
        assert!(!state.needs_load("t1"));
        state.fail_load("t1");
        assert!(state.needs_load("t1"));
        state.begin_load("t1");
        state.finish_load("t1", 250);
        assert!(!state.needs_load("t1"));
        assert_eq!(state.offset_ms, 250);

        assert_eq!(state.queue_save("t1", 100), Some(("t1".to_string(), 100)));
        assert_eq!(state.queue_save("t1", 200), None);
        assert_eq!(state.queue_save("t1", 350), None);
        assert_eq!(state.finish_save("t1"), Some(("t1".to_string(), 350)));
        assert_eq!(state.finish_save("t1"), None);
    }

    #[test]
    fn track_switch_preserves_in_flight_and_pending_lyrics_offset_saves() {
        let (_rt, mut store) = test_store();
        let mk_track = |id: &str| rytm_core::Track {
            id: id.into(),
            title: id.into(),
            artist: "Artist".into(),
            artist_id: None,
            album: None,
            album_id: None,
            duration_ms: 180_000,
            thumbnail_url: String::new(),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: rytm_core::MediaSource::YouTubeMusic,
            local_path: None,
        };
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            current_track: Some(mk_track("track-a")),
            ..Default::default()
        });

        // Write 1 in flight, write 2 queued for track-a.
        assert_eq!(
            store.lyrics_offset.queue_save("track-a", 120),
            Some(("track-a".to_string(), 120))
        );
        assert_eq!(store.lyrics_offset.queue_save("track-a", 240), None);

        // Switching to track-b resets display fields but keeps track-a's save queue.
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            current_track: Some(mk_track("track-b")),
            ..Default::default()
        });
        assert_eq!(store.lyrics_offset.media_id, None);
        assert_eq!(store.lyrics_offset.offset_ms, 0);
        assert!(!store.lyrics_offset.needs_load("track-a"));
        assert!(store.lyrics_offset.needs_load("track-b"));

        // Completing write 1 for track-a still flushes write 2.
        assert_eq!(
            store.lyrics_offset.finish_save("track-a"),
            Some(("track-a".to_string(), 240))
        );
        assert_eq!(store.lyrics_offset.finish_save("track-a"), None);
    }

    #[test]
    fn video_sync_rejects_stale_media_epoch_and_seq() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::YouTube,
            status: PlaybackStatus::Playing,
            position_ms: 1_000,
            duration_ms: 60_000,
            playback_rate: 1.0,
            current_video: Some(rytm_core::VideoItem {
                id: "v1".into(),
                title: "Video 1".into(),
                channel: "Chan".into(),
                channel_id: None,
                channel_avatar: None,
                duration_ms: 60_000,
                view_count_text: None,
                published_text: None,
                thumbnail_url: String::new(),
                description: None,
                is_short: false,
                chapters: Vec::new(),
            }),
            ..Default::default()
        });

        let mk_frame = |media_id: &str, sync_epoch: u64, seq: u64, media_pts_ms: u64| {
            rytm_core::WsEvent::VideoSync(rytm_core::VideoSyncFrame {
                media_id: media_id.into(),
                sync_epoch,
                seq,
                media_pts_ms,
                rate: 1.0,
                running: true,
            })
        };

        store.apply_ws_event(mk_frame("v2", 1, 1, 9_000));
        assert!(store.video_sync.is_none());

        store.apply_ws_event(mk_frame("v1", 2, 10, 5_000));
        assert_eq!(
            store.video_sync.as_ref().map(|f| (f.sync_epoch, f.seq)),
            Some((2, 10))
        );

        store.apply_ws_event(mk_frame("v1", 1, 99, 2_000));
        store.apply_ws_event(mk_frame("v1", 2, 10, 2_000));
        store.apply_ws_event(mk_frame("v1", 2, 9, 2_000));
        assert_eq!(
            store.video_sync.as_ref().map(|f| (f.sync_epoch, f.seq)),
            Some((2, 10))
        );

        store.apply_ws_event(mk_frame("v1", 2, 11, 5_100));
        assert_eq!(
            store.video_sync.as_ref().map(|f| (f.sync_epoch, f.seq)),
            Some((2, 11))
        );

        // Newer PlaybackSnapshot advances sync_epoch and clears video_sync; older-epoch frames are rejected.
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::YouTube,
            status: PlaybackStatus::Playing,
            sync_epoch: 5,
            current_video: store.playback.current_video.clone(),
            ..Default::default()
        });
        assert!(store.video_sync.is_none());
        store.apply_ws_event(mk_frame("v1", 4, 99, 6_000));
        assert!(store.video_sync.is_none());
        store.apply_ws_event(mk_frame("v1", 5, 1, 6_100));
        assert_eq!(
            store.video_sync.as_ref().map(|f| (f.sync_epoch, f.seq)),
            Some((5, 1))
        );
    }

    #[test]
    fn pll_handles_extreme_u64_timestamps_without_overflow() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            status: PlaybackStatus::Playing,
            position_ms: u64::MAX - 50,
            duration_ms: 0,
            playback_rate: 1.0,
            ..Default::default()
        });
        store.sync_clock_pll(u64::MAX - 10);
        assert!(store.clock_anchor_ms >= u64::MAX - 50);

        store.sync_clock_pll(10);
        assert_eq!(store.clock_anchor_ms, 10);
    }

    #[test]
    fn lyrics_display_mode_defaults_calm_normally_and_kinetic_in_focus() {
        use super::LyricsDisplayMode;
        let (_rt, mut store) = test_store();
        assert_eq!(store.active_lyrics_display_mode(), LyricsDisplayMode::Calm);

        store.focus_mode = true;
        assert_eq!(
            store.active_lyrics_display_mode(),
            LyricsDisplayMode::Kinetic
        );

        store.set_active_lyrics_display_mode(LyricsDisplayMode::Calm);
        assert_eq!(store.active_lyrics_display_mode(), LyricsDisplayMode::Calm);

        store.focus_mode = false;
        assert_eq!(store.active_lyrics_display_mode(), LyricsDisplayMode::Calm);
        store.set_active_lyrics_display_mode(LyricsDisplayMode::Kinetic);
        assert_eq!(
            store.active_lyrics_display_mode(),
            LyricsDisplayMode::Kinetic
        );

        store.fullscreen = true;
        assert_eq!(store.active_lyrics_display_mode(), LyricsDisplayMode::Calm);
    }
}
