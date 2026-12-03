//! Live production [`RytmBackend`] wiring InnerTube, native Rust audio, SQLite library,
//! LRU audio cache, LRCLIB lyrics, SponsorBlock, Discord RPC, adaptive palettes, and WS events.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use rytm_audio::{AudioEngine, AudioInput};
use rytm_core::config::ConfigManager;
use rytm_core::i18n::Locale;
use rytm_core::palette::extract_palette_from_bytes;
use rytm_core::state::{Advance, PlayerEngineState};
use rytm_core::{
    AccountStatus, AdaptivePalette, AppAxis, AppConfig, CacheSummary, ChannelSubscription,
    EqSettings, HandoffPayload, ListeningStats, LyricsBundle, MediaSource, MusicChartsData,
    MusicHomeData, MusicSearchResults, MusicShelfPlaylist, PlaybackSnapshot, PlaybackStatus,
    Playlist, QueueState, SponsorSegment, Track, VideoDetails, VideoItem, WsEvent,
};
use rytm_db::{AudioCacheManager, LibraryDb};
use rytm_innertube::{InnerTubeClient, ResolvedStream, ResolverConfig, YouTubeAuthSession};
use rytm_server::backend::SignInResponse;
use rytm_server::{
    BackendError, BackendResult, BoxedFut, EnqueueRequest, ExportFormat, PlayRequest, RytmBackend,
    ServerState, SpectrumFrame, StreamResolution,
};
use rytm_services::{Activity, DiscordRpc, LyricsClient, SponsorBlockClient};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use crate::desktop::{DesktopSignal, DesktopSignalSender};

/// Discord application client id for KODAMA Rich Presence (optional best-effort decoration).
const DISCORD_CLIENT_ID: &str = "1314000000000000000";

/// Maximum entries retained in the in-memory cover-art palette cache.
const MAX_PALETTE_CACHE: usize = 256;

/// Snapshot synced from [`LiveBackend`] to the main-thread Windows SMTC controller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmtcSyncState {
    pub media_id: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: Option<u64>,
    pub status: PlaybackStatus,
    pub position_ms: u64,
}

#[derive(Debug, Default)]
struct ActiveSponsors {
    media_id: String,
    segments: Vec<SponsorSegment>,
    skipped_uuids: HashSet<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DiscordSyncKey {
    media_id: String,
    status_tag: u8,
    axis: AppAxis,
}

struct LiveInner {
    config_manager: ConfigManager,
    config: RwLock<AppConfig>,
    player: RwLock<PlayerEngineState>,
    innertube: RwLock<Arc<InnerTubeClient>>,
    audio: AudioEngine,
    db: LibraryDb,
    cache: RwLock<AudioCacheManager>,
    data_dir: PathBuf,
    lyrics: LyricsClient,
    sponsorblock: SponsorBlockClient,
    discord: DiscordRpc,
    http: reqwest::Client,
    web_only: bool,
    palette_cache: RwLock<HashMap<String, AdaptivePalette>>,
    active_sponsors: RwLock<ActiveSponsors>,
    play_generation: AtomicU64,
    last_audio_status: Mutex<PlaybackStatus>,
    eof_in_flight: AtomicBool,
    ws_hub: OnceLock<Weak<ServerState>>,
    smtc_state: Mutex<SmtcSyncState>,
    last_discord: Mutex<DiscordSyncKey>,
    account_status: RwLock<AccountStatus>,
    auth_session: RwLock<Option<YouTubeAuthSession>>,
    desktop_signal: RwLock<Option<DesktopSignalSender>>,
}

/// Cloneable handle to the production backend implementation.
#[derive(Clone)]
pub struct LiveBackend {
    inner: Arc<LiveInner>,
}

impl LiveBackend {
    /// Construct and initialize all subsystems (`ConfigManager`, `LibraryDb`,
    /// `AudioCacheManager`, `InnerTubeClient`, `AudioEngine`, and service clients).
    pub fn new(
        config_manager: ConfigManager,
        data_dir: PathBuf,
        initial_axis: AppAxis,
        web_only: bool,
    ) -> Result<Self, String> {
        #[allow(unused_mut)]
        let mut config = config_manager.load_or_default();
        #[cfg(not(feature = "rustyoutube"))]
        {
            config.youtube_axis_enabled = false;
        }

        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("failed to create data directory {}: {e}", data_dir.display()))?;

        let db_path = data_dir.join("library.db");
        let db = LibraryDb::open(&db_path)
            .map_err(|e| format!("failed to open SQLite library {}: {e}", db_path.display()))?;
        let cache = AudioCacheManager::new(&data_dir, config.cache_max_mb, db.clone())
            .map_err(|e| format!("failed to initialize audio cache: {e}"))?;

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;

        let innertube = Arc::new(build_innertube(&config));
        let (restored_session, initial_account_status) = match rytm_win::dpapi::load_encrypted_session(&data_dir) {
            Ok(Some(bytes)) => match serde_json::from_slice::<YouTubeAuthSession>(&bytes) {
                Ok(session) if session.is_authenticated() => {
                    innertube.set_auth(Some(session.clone()));
                    let provisional = AccountStatus {
                        signed_in: true,
                        auth_source: "dpapi_restoring".to_string(),
                        ..Default::default()
                    };
                    (Some(session), provisional)
                }
                Ok(_) => {
                    tracing::warn!("stored DPAPI session contained no valid SAPISID cookies");
                    (None, AccountStatus::default())
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to deserialize restored DPAPI session");
                    (None, AccountStatus::default())
                }
            },
            Ok(None) => (None, AccountStatus::default()),
            Err(err) => {
                tracing::warn!(error = %err, "failed to load encrypted DPAPI session; starting signed out");
                (None, AccountStatus::default())
            }
        };

        let audio = AudioEngine::new();
        audio.set_eq(config.eq.clone());

        let mut player = PlayerEngineState::default();
        player.apply_eq(config.eq.clone());
        player.set_axis(initial_axis);
        player.snapshot.audio_engine = if !web_only && config.audio_engine == "native" {
            "rust-cpal-symphonia".to_string()
        } else {
            "browser-html5".to_string()
        };

        if let Ok(Some(saved_queue)) = db.load_queue() {
            player.snapshot.queue = saved_queue;
            if let Some(idx) = player.snapshot.queue.current_index {
                if let Some(track) = player.snapshot.queue.items.get(idx).cloned() {
                    player.snapshot.duration_ms = track.duration_ms;
                    player.snapshot.current_track = Some(track);
                } else {
                    player.snapshot.queue.current_index = None;
                }
            }
        }

        let lyrics = LyricsClient::new(http.clone());
        let sponsorblock = SponsorBlockClient::new(http.clone());
        let discord = DiscordRpc::new(DISCORD_CLIENT_ID);

        Ok(Self {
            inner: Arc::new(LiveInner {
                config_manager,
                config: RwLock::new(config),
                player: RwLock::new(player),
                innertube: RwLock::new(innertube),
                audio,
                db,
                cache: RwLock::new(cache),
                data_dir,
                lyrics,
                sponsorblock,
                discord,
                http,
                web_only,
                palette_cache: RwLock::new(HashMap::new()),
                active_sponsors: RwLock::new(ActiveSponsors::default()),
                play_generation: AtomicU64::new(0),
                last_audio_status: Mutex::new(PlaybackStatus::Stopped),
                eof_in_flight: AtomicBool::new(false),
                ws_hub: OnceLock::new(),
                smtc_state: Mutex::new(SmtcSyncState::default()),
                last_discord: Mutex::new(DiscordSyncKey::default()),
                account_status: RwLock::new(initial_account_status),
                auth_session: RwLock::new(restored_session),
                desktop_signal: RwLock::new(None),
            }),
        })
    }

    /// Bind the [`ServerState`] so state updates, spectrum frames, handoffs, and
    /// SponsorBlock skip events broadcast live over `/ws`.
    pub fn attach_server_state(&self, state: &Arc<ServerState>) {
        let _ = self.inner.ws_hub.set(Arc::downgrade(state));
    }

    /// Bind the desktop event-loop signal sink so auth endpoints can open or clear
    /// the isolated WebView2 login window in native desktop mode.
    pub fn attach_desktop_signal(&self, sender: DesktopSignalSender) {
        *self.inner.desktop_signal.write() = Some(sender);
    }

    /// Persist and activate an official YouTube Music session harvested from `rytm`'s
    /// isolated WebView2 sign-in window.
    pub async fn complete_webview_login(&self, session: YouTubeAuthSession) {
        if !session.is_authenticated() {
            tracing::warn!("complete_webview_login called without valid SAPISID cookies");
            return;
        }

        match serde_json::to_vec(&session) {
            Ok(bytes) => {
                if let Err(err) = rytm_win::dpapi::save_encrypted_session(&self.inner.data_dir, &bytes) {
                    tracing::warn!(error = %err, "failed to persist encrypted DPAPI session");
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to serialize YouTubeAuthSession");
            }
        }

        self.apply_auth_session(Some(session));

        let acct = match self.innertube().music.account_menu().await {
            Ok(mut acct) if acct.signed_in => {
                acct.auth_source = "official_webview".to_string();
                if acct.name.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    acct.name = Some("YouTube Music Account".to_string());
                }
                acct
            }
            Ok(_) => AccountStatus {
                signed_in: true,
                name: Some("YouTube Music Account".to_string()),
                auth_source: "official_webview".to_string(),
                ..Default::default()
            },
            Err(err) => {
                tracing::warn!(error = %err, "account_menu failed after WebView2 login; using fallback profile");
                AccountStatus {
                    signed_in: true,
                    name: Some("YouTube Music Account".to_string()),
                    auth_source: "official_webview".to_string(),
                    ..Default::default()
                }
            }
        };

        *self.inner.account_status.write() = acct.clone();
        self.emit_ws(WsEvent::Auth(acct.clone()));

        let display_name = acct
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("YouTube Music Account");
        let message = if acct.is_premium {
            format!("Signed in as {display_name} · YouTube Music Premium")
        } else {
            format!("Signed in to YouTube Music as {display_name}")
        };
        self.emit_ws(WsEvent::Toast {
            level: "info".to_string(),
            message,
        });
    }

    fn apply_auth_session(&self, session: Option<YouTubeAuthSession>) {
        let it_guard = self.inner.innertube.read();
        *self.inner.auth_session.write() = session.clone();
        it_guard.set_auth(session);
    }

    async fn hydrate_restored_auth(&self) {
        if !self.innertube().is_authenticated() {
            return;
        }
        match self.innertube().music.account_menu().await {
            Ok(mut acct) if acct.signed_in => {
                if !self.innertube().is_authenticated() {
                    return;
                }
                acct.auth_source = "official_webview".to_string();
                if acct.name.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    acct.name = Some("YouTube Music Account".to_string());
                }
                *self.inner.account_status.write() = acct.clone();
                self.emit_ws(WsEvent::Auth(acct));
            }
            Ok(_) => {
                let still_restoring = self.inner.account_status.read().auth_source == "dpapi_restoring";
                if !still_restoring {
                    return;
                }
                tracing::info!("restored DPAPI YouTube Music session expired; clearing auth state");
                let _ = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir);
                self.apply_auth_session(None);
                let signed_out = AccountStatus::default();
                *self.inner.account_status.write() = signed_out.clone();
                self.emit_ws(WsEvent::Auth(signed_out));
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to hydrate restored YouTube Music account profile");
                let still_restoring = self.inner.account_status.read().auth_source == "dpapi_restoring";
                if still_restoring && self.innertube().is_authenticated() {
                    let fallback = AccountStatus {
                        signed_in: true,
                        name: Some("YouTube Music Account".to_string()),
                        auth_source: "official_webview".to_string(),
                        ..Default::default()
                    };
                    *self.inner.account_status.write() = fallback.clone();
                    self.emit_ws(WsEvent::Auth(fallback));
                }
            }
        }
    }

    /// Push a [`WsEvent`] to all connected WebSocket sessions.
    pub fn emit_ws(&self, event: WsEvent) {
        if let Some(hub) = self.inner.ws_hub.get().and_then(Weak::upgrade) {
            hub.ws.send(event);
        }
    }

    /// Latest SMTC state snapshot for the desktop main thread.
    pub fn smtc_state(&self) -> SmtcSyncState {
        self.inner.smtc_state.lock().clone()
    }

    /// Current resolved UI locale from config.
    pub fn resolved_locale(&self) -> Locale {
        Locale::resolve(&self.inner.config.read().locale)
    }

    /// Synchronous snapshot of the persisted config (safe to call from the GUI thread).
    pub fn config_snapshot(&self) -> AppConfig {
        self.inner.config.read().clone()
    }

    /// Synchronous read of the currently active axis (safe to call from the GUI thread).
    pub fn current_axis(&self) -> AppAxis {
        self.inner.player.read().snapshot.axis
    }

    /// Toggle play/pause and return the resulting snapshot.
    pub async fn toggle_play_pause(&self) -> BackendResult<PlaybackSnapshot> {
        let status = self.inner.player.read().snapshot.status.clone();
        match status {
            PlaybackStatus::Playing | PlaybackStatus::Loading => self.pause().await,
            PlaybackStatus::Paused => self.resume().await,
            PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
                let has_track = self.inner.player.read().snapshot.current_track.is_some();
                if has_track {
                    self.resume().await
                } else {
                    self.next().await
                }
            }
        }
    }

    /// Stop audio playback cleanly (used on app shutdown or SMTC Stop).
    pub fn stop_playback(&self) {
        self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
        self.inner.audio.stop();
        {
            let mut player = self.inner.player.write();
            player.set_status(PlaybackStatus::Stopped);
            player.snapshot.position_ms = 0;
        }
        *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
        self.inner.discord.disconnect();
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.emit_ws(WsEvent::State(snap));
    }

    /// Switch axis directly (used by tray / CLI `switch_axis`).
    pub async fn switch_axis(&self, axis: AppAxis) -> BackendResult<PlaybackSnapshot> {
        if axis == AppAxis::YouTube {
            self.ensure_youtube_enabled()?;
        }
        let media_id = {
            let player = self.inner.player.read();
            player
                .snapshot
                .current_track
                .as_ref()
                .map(|t| t.id.clone())
                .or_else(|| player.snapshot.current_video.as_ref().map(|v| v.id.clone()))
        };
        if let Some(id) = media_id {
            self.handoff(axis, Some(id), None).await
        } else {
            if axis == AppAxis::YouTube {
                self.inner.audio.stop();
            }
            {
                let mut player = self.inner.player.write();
                player.set_axis(axis);
            }
            let snap = self.current_snapshot();
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        }
    }

    /// Spawn the lightweight background ticker that syncs audio engine metrics,
    /// handles EOF (including Infinite Autoplay Radio), SponsorBlock auto-skip,
    /// AB-loop enforcement, Discord RPC, SMTC state, and live spectrum frames.
    pub fn spawn_background_ticker(&self) -> JoinHandle<()> {
        if self.inner.account_status.read().auth_source == "dpapi_restoring" {
            let auth_bg = self.clone();
            tokio::spawn(async move {
                auth_bg.hydrate_restored_auth().await;
            });
        }

        let backend = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(60));
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut tick_count: u64 = 0;

            loop {
                interval.tick().await;
                tick_count = tick_count.wrapping_add(1);
                backend.ticker_step(tick_count).await;
            }
        })
    }

    async fn ticker_step(&self, tick_count: u64) {
        let use_native = self.should_use_native_audio();
        let axis = self.inner.player.read().snapshot.axis;

        if axis == AppAxis::Music && use_native {
            let metrics = self.inner.audio.snapshot_metrics();
            let prev_audio_status = {
                let mut guard = self.inner.last_audio_status.lock();
                let prev = guard.clone();
                *guard = metrics.status.clone();
                prev
            };

            let mut eof_detected = false;
            let mut ab_wrap_to: Option<u64> = None;
            let mut state_changed = false;
            let mut error_toast: Option<String> = None;
            let current_media_id: Option<String>;

            {
                let mut player = self.inner.player.write();
                current_media_id = player.snapshot.current_track.as_ref().map(|t| t.id.clone());

                if metrics.status == PlaybackStatus::Playing
                    || metrics.status == PlaybackStatus::Loading
                    || metrics.status == PlaybackStatus::Paused
                {
                    if metrics.duration_ms > 0 {
                        player.snapshot.duration_ms = metrics.duration_ms;
                    }
                    if !metrics.codec_info.is_empty() && metrics.codec_info != "Idle" {
                        player.snapshot.codec_info = metrics.codec_info.clone();
                    }
                    player.snapshot.position_ms = metrics.position_ms;

                    if let Some((a, b)) = player.snapshot.ab_loop {
                        if b > a
                            && metrics.status == PlaybackStatus::Playing
                            && metrics.position_ms >= b
                        {
                            ab_wrap_to = Some(a);
                            player.snapshot.position_ms = a;
                        }
                    }

                    if player.snapshot.status != metrics.status {
                        player.snapshot.status = metrics.status.clone();
                        state_changed = true;
                    }
                } else if matches!(metrics.status, PlaybackStatus::Error(_)) {
                    if player.snapshot.status != metrics.status {
                        if let PlaybackStatus::Error(ref msg) = metrics.status {
                            error_toast = Some(msg.clone());
                        }
                        player.snapshot.status = metrics.status.clone();
                        state_changed = true;
                    }
                } else if metrics.status == PlaybackStatus::Stopped
                    && prev_audio_status == PlaybackStatus::Playing
                    && player.snapshot.status == PlaybackStatus::Playing
                {
                    eof_detected = true;
                } else if metrics.status == PlaybackStatus::Stopped
                    && prev_audio_status == PlaybackStatus::Loading
                    && !matches!(
                        player.snapshot.status,
                        PlaybackStatus::Error(_) | PlaybackStatus::Stopped
                    )
                {
                    player.snapshot.status = PlaybackStatus::Stopped;
                    state_changed = true;
                }
            }

            if let Some(target_ms) = ab_wrap_to {
                self.inner.audio.seek_ms(target_ms);
            }

            if let Some(msg) = error_toast {
                self.emit_ws(WsEvent::Toast {
                    level: "error".to_string(),
                    message: msg,
                });
            }

            // SponsorBlock auto-skip on Music axis.
            if metrics.status == PlaybackStatus::Playing
                && self.inner.config.read().sponsorblock_music_skip
            {
                if let Some(media_id) = current_media_id.as_deref() {
                    let skip_action = {
                        let mut sponsors = self.inner.active_sponsors.write();
                        if sponsors.media_id == media_id {
                            if let Some(seg) = rytm_services::find_active_segment(
                                &sponsors.segments,
                                metrics.position_ms,
                            ) {
                                if seg.end_ms > metrics.position_ms + 250
                                    && !sponsors.skipped_uuids.contains(&seg.uuid)
                                {
                                    let uuid = seg.uuid.clone();
                                    let category = seg.category.clone();
                                    let end_ms = seg.end_ms;
                                    let saved_ms = seg.end_ms.saturating_sub(metrics.position_ms);
                                    sponsors.skipped_uuids.insert(uuid);
                                    Some((category, end_ms, saved_ms))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };

                    if let Some((category, end_ms, saved_ms)) = skip_action {
                        self.inner.audio.seek_ms(end_ms);
                        self.inner.player.write().seek(end_ms);
                        self.emit_ws(WsEvent::SponsorSkipped { category, saved_ms });
                        state_changed = true;
                    }
                }
            }

            // Push live 64-band FFT spectrum while playing.
            if metrics.status == PlaybackStatus::Playing {
                let (bands, peak) = self.inner.audio.spectrum();
                self.emit_ws(WsEvent::Spectrum {
                    bands,
                    peak,
                    position_ms: metrics.position_ms,
                });
            }

            if eof_detected
                && !self
                    .inner
                    .eof_in_flight
                    .swap(true, Ordering::AcqRel)
            {
                let bg = self.clone();
                tokio::spawn(async move {
                    bg.handle_track_eof().await;
                    bg.inner.eof_in_flight.store(false, Ordering::Release);
                });
            }

            if state_changed || tick_count % 8 == 0 {
                let snap = self.current_snapshot();
                self.refresh_smtc_state(&snap);
                self.maybe_update_discord(&snap);
                if state_changed || (metrics.status == PlaybackStatus::Playing && tick_count % 8 == 0)
                {
                    self.emit_ws(WsEvent::State(snap));
                }
            }
        } else if tick_count % 10 == 0 {
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
        }
    }

    async fn handle_track_eof(&self) {
        // Record completed listen duration before advancing.
        let finished_track = self.inner.player.read().snapshot.current_track.clone();
        if let Some(track) = finished_track {
            let listen_ms = track.duration_ms;
            if listen_ms > 0 {
                let _ = self.inner.db.record_play(&track, listen_ms);
            }
        }

        if let Err(err) = self.next().await {
            tracing::warn!(error = %err, "auto-advance after EOF failed");
        }
    }

    fn should_use_native_audio(&self) -> bool {
        !self.inner.web_only
            && self
                .inner
                .config
                .read()
                .audio_engine
                .eq_ignore_ascii_case("native")
    }

    fn ensure_youtube_enabled(&self) -> BackendResult<()> {
        if cfg!(feature = "rustyoutube") && self.inner.config.read().youtube_axis_enabled {
            Ok(())
        } else {
            Err(BackendError::YoutubeDisabled)
        }
    }

    fn innertube(&self) -> Arc<InnerTubeClient> {
        self.inner.innertube.read().clone()
    }

    fn hydrate_track(&self, track: &mut Track) {
        track.is_liked = self.inner.db.is_liked(&track.id).unwrap_or(false);
        track.is_cached = self
            .inner
            .cache
            .read()
            .get_cached_file(&track.id)
            .is_some();
    }

    fn hydrate_tracks(&self, tracks: &mut [Track]) {
        let cache = self.inner.cache.read();
        for track in tracks.iter_mut() {
            track.is_liked = self.inner.db.is_liked(&track.id).unwrap_or(false);
            track.is_cached = cache.get_cached_file(&track.id).is_some();
        }
    }

    fn current_snapshot(&self) -> PlaybackSnapshot {
        let mut snap = self.inner.player.read().snapshot.clone();
        snap.ram_mb = rytm_win::memory::current_process_ram_mb();
        snap.audio_engine = if self.should_use_native_audio() {
            "rust-cpal-symphonia".to_string()
        } else {
            "browser-html5".to_string()
        };
        snap
    }

    fn persist_queue_best_effort(&self) {
        let queue = self.inner.player.read().snapshot.queue.clone();
        if let Err(err) = self.inner.db.save_queue(&queue) {
            tracing::debug!(error = %err, "failed to persist queue snapshot");
        }
    }

    fn refresh_smtc_state(&self, snap: &PlaybackSnapshot) {
        let mut guard = self.inner.smtc_state.lock();
        match snap.axis {
            AppAxis::Music => {
                if let Some(track) = &snap.current_track {
                    guard.media_id = Some(track.id.clone());
                    guard.title = track.title.clone();
                    guard.artist = Some(track.artist.clone()).filter(|s| !s.is_empty());
                    guard.album = track.album.clone();
                    guard.cover_url =
                        Some(track.thumbnail_url.clone()).filter(|s| !s.is_empty());
                    guard.duration_ms = (snap.duration_ms > 0).then_some(snap.duration_ms);
                } else {
                    guard.media_id = None;
                    guard.title.clear();
                    guard.artist = None;
                    guard.album = None;
                    guard.cover_url = None;
                    guard.duration_ms = None;
                }
            }
            AppAxis::YouTube => {
                if let Some(video) = &snap.current_video {
                    guard.media_id = Some(video.id.clone());
                    guard.title = video.title.clone();
                    guard.artist = Some(video.channel.clone()).filter(|s| !s.is_empty());
                    guard.album = Some("RustYoutube".to_string());
                    guard.cover_url =
                        Some(video.thumbnail_url.clone()).filter(|s| !s.is_empty());
                    guard.duration_ms = (snap.duration_ms > 0).then_some(snap.duration_ms);
                } else {
                    guard.media_id = None;
                    guard.title.clear();
                    guard.artist = None;
                    guard.album = None;
                    guard.cover_url = None;
                    guard.duration_ms = None;
                }
            }
        }
        guard.status = snap.status.clone();
        guard.position_ms = snap.position_ms;
    }

    fn maybe_update_discord(&self, snap: &PlaybackSnapshot) {
        if !self.inner.config.read().discord_rpc_enabled {
            return;
        }
        let status_tag = match snap.status {
            PlaybackStatus::Playing => 1,
            PlaybackStatus::Paused => 2,
            PlaybackStatus::Loading => 3,
            PlaybackStatus::Stopped => 0,
            PlaybackStatus::Error(_) => 4,
        };
        let media_id = match snap.axis {
            AppAxis::Music => snap
                .current_track
                .as_ref()
                .map(|t| t.id.clone())
                .unwrap_or_default(),
            AppAxis::YouTube => snap
                .current_video
                .as_ref()
                .map(|v| v.id.clone())
                .unwrap_or_default(),
        };
        let key = DiscordSyncKey {
            media_id: media_id.clone(),
            status_tag,
            axis: snap.axis,
        };
        {
            let mut last = self.inner.last_discord.lock();
            if *last == key {
                return;
            }
            *last = key;
        }

        if media_id.is_empty() || matches!(snap.status, PlaybackStatus::Stopped) {
            self.inner.discord.disconnect();
            return;
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let (start_ms, end_ms) = if snap.status == PlaybackStatus::Playing {
            let start = now_ms.saturating_sub(snap.position_ms);
            let end = if snap.duration_ms > snap.position_ms {
                Some(start.saturating_add(snap.duration_ms))
            } else {
                None
            };
            (Some(start), end)
        } else {
            (None, None)
        };

        let activity = match snap.axis {
            AppAxis::Music => {
                let Some(track) = &snap.current_track else {
                    return;
                };
                Activity {
                    details: Some(track.title.clone()),
                    state: Some(format!("by {}", track.artist)),
                    start_ms,
                    end_ms,
                    large_image: Some(track.thumbnail_url.clone()).filter(|s| !s.is_empty()),
                    large_text: track.album.clone().or_else(|| Some("KODAMA Music".into())),
                    small_image: None,
                    small_text: Some(if snap.status == PlaybackStatus::Playing {
                        "Listening on rytm".into()
                    } else {
                        "Paused".into()
                    }),
                }
            }
            AppAxis::YouTube => {
                let Some(video) = &snap.current_video else {
                    return;
                };
                Activity {
                    details: Some(video.title.clone()),
                    state: Some(video.channel.clone()),
                    start_ms,
                    end_ms,
                    large_image: Some(video.thumbnail_url.clone()).filter(|s| !s.is_empty()),
                    large_text: Some("RustYoutube Cinema".into()),
                    small_image: None,
                    small_text: Some("Watching on ryt".into()),
                }
            }
        };

        self.inner.discord.update(activity);
    }

    fn spawn_palette_update(&self, id: String, thumb_url: Option<String>) {
        let bg = self.clone();
        tokio::spawn(async move {
            if let Ok(palette) = bg.compute_palette(&id, thumb_url).await {
                let matches_current = {
                    let mut player = bg.inner.player.write();
                    let active_id = match player.snapshot.axis {
                        AppAxis::Music => {
                            player.snapshot.current_track.as_ref().map(|t| t.id.as_str())
                        }
                        AppAxis::YouTube => {
                            player.snapshot.current_video.as_ref().map(|v| v.id.as_str())
                        }
                    };
                    if active_id == Some(id.as_str()) {
                        player.set_palette(palette);
                        true
                    } else {
                        false
                    }
                };
                if matches_current {
                    bg.emit_ws(WsEvent::State(bg.current_snapshot()));
                }
            }
        });
    }

    fn spawn_sponsor_prefetch(&self, id: String, axis: AppAxis) {
        let bg = self.clone();
        tokio::spawn(async move {
            if let Ok(segments) = bg.fetch_sponsorblock_internal(&id, axis).await {
                let mut sponsors = bg.inner.active_sponsors.write();
                sponsors.media_id = id;
                sponsors.segments = segments;
                sponsors.skipped_uuids.clear();
            }
        });
    }

    async fn start_music_track(&self, mut track: Track, start_pos_ms: Option<u64>) {
        let play_gen = self.inner.play_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.hydrate_track(&mut track);

        let initial_pos = start_pos_ms.unwrap_or(0);
        let thumb_url = (!track.thumbnail_url.is_empty()).then(|| track.thumbnail_url.clone());

        {
            let mut sponsors = self.inner.active_sponsors.write();
            sponsors.media_id = track.id.clone();
            sponsors.segments.clear();
            sponsors.skipped_uuids.clear();
        }

        if let Err(err) = self.inner.db.record_play(&track, 0) {
            tracing::debug!(error = %err, track_id = %track.id, "failed to record play history");
        }

        self.spawn_palette_update(track.id.clone(), thumb_url);
        if self.inner.config.read().sponsorblock_music_skip {
            self.spawn_sponsor_prefetch(track.id.clone(), AppAxis::Music);
        }

        if !self.should_use_native_audio() {
            {
                let mut player = self.inner.player.write();
                player.snapshot.position_ms = initial_pos;
                player.snapshot.cache_hit = track.is_cached;
                player.snapshot.codec_info = "Browser Stream".to_string();
                player.set_status(PlaybackStatus::Playing);
            }
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::State(snap));
            return;
        }

        // Stop any previous native audio stream immediately so track switches never overlap.
        self.inner.audio.stop();
        *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;

        // Check local LRU audio cache first for instant playback.
        let cached = self.inner.cache.read().get_cached_file(&track.id);
        if let Some((path, mime)) = cached {
            let codec = format!("Cached · {mime}");
            self.inner.audio.set_track_loudness_lkfs(None);
            match self
                .inner
                .audio
                .play_source(AudioInput::File(path), track.duration_ms, codec.clone())
            {
                Ok(()) => {
                    if initial_pos > 0 {
                        self.inner.audio.seek_ms(initial_pos);
                    }
                    let mut player = self.inner.player.write();
                    player.snapshot.cache_hit = true;
                    player.snapshot.codec_info = codec;
                    player.snapshot.position_ms = initial_pos;
                    player.set_status(PlaybackStatus::Loading);
                }
                Err(err) => {
                    let msg = format!("cached audio playback failed: {err}");
                    tracing::warn!(%msg);
                    self.inner
                        .player
                        .write()
                        .set_status(PlaybackStatus::Error(msg.clone()));
                    self.emit_ws(WsEvent::Toast {
                        level: "error".to_string(),
                        message: msg,
                    });
                }
            }
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.emit_ws(WsEvent::State(snap));
            return;
        }

        {
            let mut player = self.inner.player.write();
            player.snapshot.cache_hit = false;
            player.snapshot.position_ms = initial_pos;
            player.snapshot.codec_info = "Resolving...".to_string();
            player.set_status(PlaybackStatus::Loading);
        }
        let resolving_snap = self.current_snapshot();
        self.refresh_smtc_state(&resolving_snap);
        self.emit_ws(WsEvent::State(resolving_snap));

        // Resolve upstream audio stream asynchronously without blocking the HTTP response.
        let bg = self.clone();
        let track_id = track.id.clone();
        let duration_ms = track.duration_ms;
        tokio::spawn(async move {
            let innertube = bg.innertube();
            match innertube.resolve_audio(&track_id).await {
                Ok(stream) => {
                    if bg.inner.play_generation.load(Ordering::Acquire) != play_gen {
                        return;
                    }
                    let codec_info = format_codec_info(&stream);
                    bg.inner.audio.set_track_loudness_lkfs(stream.loudness_lkfs);
                    match bg.inner.audio.play_source(
                        AudioInput::Url(stream.url),
                        duration_ms,
                        codec_info.clone(),
                    ) {
                        Ok(()) => {
                            if initial_pos > 0 {
                                bg.inner.audio.seek_ms(initial_pos);
                            }
                            let mut player = bg.inner.player.write();
                            player.snapshot.cache_hit = false;
                            player.snapshot.codec_info = codec_info;
                            player.snapshot.position_ms = initial_pos;
                        }
                        Err(err) => {
                            let msg = format!("audio engine error: {err}");
                            tracing::warn!(track_id = %track_id, %msg);
                            bg.inner
                                .player
                                .write()
                                .set_status(PlaybackStatus::Error(msg.clone()));
                            bg.emit_ws(WsEvent::Toast {
                                level: "error".to_string(),
                                message: msg,
                            });
                        }
                    }
                    let snap = bg.current_snapshot();
                    bg.refresh_smtc_state(&snap);
                    bg.emit_ws(WsEvent::State(snap));
                }
                Err(err) => {
                    if bg.inner.play_generation.load(Ordering::Acquire) != play_gen {
                        return;
                    }
                    let msg = format!("stream resolution failed for {track_id}: {err}");
                    tracing::warn!(%msg);
                    bg.inner
                        .player
                        .write()
                        .set_status(PlaybackStatus::Error(msg.clone()));
                    bg.emit_ws(WsEvent::Toast {
                        level: "error".to_string(),
                        message: msg,
                    });
                    bg.emit_ws(WsEvent::State(bg.current_snapshot()));
                }
            }
        });
    }

    async fn compute_palette(
        &self,
        id: &str,
        url: Option<String>,
    ) -> BackendResult<AdaptivePalette> {
        if let Some(hit) = self.inner.palette_cache.read().get(id).cloned() {
            return Ok(hit);
        }

        let image_url = url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

        let palette = match self
            .inner
            .http
            .get(&image_url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(bytes) => extract_palette_from_bytes(&bytes),
                Err(_) => AdaptivePalette::default(),
            },
            _ => AdaptivePalette::default(),
        };

        {
            let mut cache = self.inner.palette_cache.write();
            if cache.len() >= MAX_PALETTE_CACHE {
                cache.clear();
            }
            cache.insert(id.to_string(), palette.clone());
        }
        Ok(palette)
    }

    async fn fetch_sponsorblock_internal(
        &self,
        id: &str,
        axis: AppAxis,
    ) -> BackendResult<Vec<SponsorSegment>> {
        let axis_key = match axis {
            AppAxis::Music => "music",
            AppAxis::YouTube => "youtube",
        };
        let cache_key = format!("{id}:{axis_key}");
        if let Ok(Some(cached)) = self.inner.db.get_cached_sponsorblock(&cache_key) {
            return Ok(cached);
        }

        let categories: Vec<String> = match axis {
            AppAxis::Music => vec![
                "music_offtopic".to_string(),
                "sponsor".to_string(),
                "intro".to_string(),
                "outro".to_string(),
            ],
            AppAxis::YouTube => self
                .inner
                .config
                .read()
                .sponsorblock_video_categories
                .clone(),
        };

        let segments = match self
            .inner
            .sponsorblock
            .fetch_segments(id, &categories)
            .await
        {
            Ok(segs) => segs,
            Err(err) => {
                tracing::debug!(video_id = %id, error = %err, "sponsorblock lookup failed");
                Vec::new()
            }
        };

        let _ = self.inner.db.put_cached_sponsorblock(&cache_key, &segments);
        Ok(segments)
    }

    async fn advance_with_radio(&self) -> BackendResult<PlaybackSnapshot> {
        let (outcome, next_track, seed_id, autoplay_radio) = {
            let mut player = self.inner.player.write();
            let seed_id = player
                .snapshot
                .current_track
                .as_ref()
                .map(|t| t.id.clone());
            let autoplay = player.snapshot.queue.autoplay_radio;
            let outcome = player.next();
            let current = player.snapshot.current_track.clone();
            (outcome, current, seed_id, autoplay)
        };

        match outcome {
            Advance::Restarted => {
                if self.should_use_native_audio() {
                    self.inner.audio.seek_ms(0);
                    self.inner.audio.resume();
                }
            }
            Advance::Advanced => {
                if let Some(track) = next_track {
                    self.start_music_track(track, Some(0)).await;
                }
            }
            Advance::Stopped => {
                if autoplay_radio {
                    if let Some(seed) = seed_id {
                        if let Ok(radio_tracks) = self.innertube().music_radio(&seed).await {
                            let first_new = {
                                let mut player = self.inner.player.write();
                                let existing: HashSet<String> = player
                                    .snapshot
                                    .queue
                                    .items
                                    .iter()
                                    .map(|t| t.id.clone())
                                    .collect();
                                let mut fresh: Vec<Track> = radio_tracks
                                    .into_iter()
                                    .filter(|t| !existing.contains(&t.id))
                                    .collect();
                                self.hydrate_tracks(&mut fresh);
                                if fresh.is_empty() {
                                    None
                                } else {
                                    for t in fresh {
                                        player.enqueue(t);
                                    }
                                    if player.next() == Advance::Advanced {
                                        player.snapshot.current_track.clone()
                                    } else {
                                        None
                                    }
                                }
                            };

                            if let Some(track) = first_new {
                                self.persist_queue_best_effort();
                                self.emit_ws(WsEvent::Toast {
                                    level: "info".to_string(),
                                    message: format!("Autoplay Radio: {}", track.title),
                                });
                                self.start_music_track(track, Some(0)).await;
                                let snap = self.current_snapshot();
                                self.emit_ws(WsEvent::State(snap.clone()));
                                return Ok(snap);
                            }
                        }
                    }
                }
                self.inner.audio.stop();
            }
        }

        self.persist_queue_best_effort();
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.emit_ws(WsEvent::State(snap.clone()));
        Ok(snap)
    }
}

fn build_innertube(config: &AppConfig) -> InnerTubeClient {
    let locale = match Locale::resolve(&config.locale) {
        Locale::Ja => "ja-JP",
        Locale::En => "en-US",
    };
    let resolver_cfg = ResolverConfig {
        yt_dlp_path: config
            .yt_dlp_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        cookies_path: config.cookies_path.clone(),
        invidious_url: config.invidious_url.clone(),
        cache_ttl: None,
    };
    InnerTubeClient::with_config(locale, resolver_cfg)
}

fn format_codec_info(stream: &ResolvedStream) -> String {
    let kbps = stream.bitrate / 1000;
    let raw = if stream.codec.is_empty() {
        stream.mime_type.as_str()
    } else {
        stream.codec.as_str()
    };
    let lower = raw.to_ascii_lowercase();
    let codec = if lower.contains("mp4a.40.2") || lower == "aac" {
        "AAC"
    } else if lower.contains("mp4a.40.5") {
        "HE-AAC"
    } else if lower.contains("mp4a") {
        "AAC"
    } else if lower.contains("opus") {
        "Opus"
    } else if lower.contains("vorbis") {
        "Vorbis"
    } else if lower.contains("flac") {
        "FLAC"
    } else if lower.contains("mp3") || lower.contains("mpeg") {
        "MP3"
    } else {
        raw
    };
    if kbps > 0 {
        format!("{codec} · {kbps} kbps")
    } else {
        codec.to_string()
    }
}

fn extension_for_mime(mime: &str) -> &'static str {
    let lower = mime.to_ascii_lowercase();
    if lower.contains("mp4") || lower.contains("m4a") {
        "m4a"
    } else if lower.contains("webm") {
        "webm"
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg"
    } else if lower.contains("mpeg") || lower.contains("mp3") {
        "mp3"
    } else if lower.contains("flac") {
        "flac"
    } else if lower.contains("wav") {
        "wav"
    } else {
        "bin"
    }
}

fn fallback_track(id: &str) -> Track {
    Track {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "YouTube Music".to_string(),
        artist_id: None,
        album: None,
        album_id: None,
        duration_ms: 0,
        thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTubeMusic,
    }
}

fn track_from_video(video: &VideoItem) -> Track {
    Track {
        id: video.id.clone(),
        title: video.title.clone(),
        artist: video.channel.clone(),
        artist_id: video.channel_id.clone(),
        album: None,
        album_id: None,
        duration_ms: video.duration_ms,
        thumbnail_url: video.thumbnail_url.clone(),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTube,
    }
}

#[cfg(feature = "rustyoutube")]
fn video_from_track(track: &Track) -> VideoItem {
    VideoItem {
        id: track.id.clone(),
        title: track.title.clone(),
        channel: track.artist.clone(),
        channel_id: track.artist_id.clone(),
        channel_avatar: None,
        duration_ms: track.duration_ms,
        view_count_text: None,
        published_text: None,
        thumbnail_url: track.thumbnail_url.clone(),
        description: None,
        is_short: false,
        chapters: Vec::new(),
    }
}

fn fallback_video(id: &str) -> VideoItem {
    VideoItem {
        id: id.to_string(),
        title: format!("Video {id}"),
        channel: "YouTube".to_string(),
        channel_id: None,
        channel_avatar: None,
        duration_ms: 0,
        view_count_text: None,
        published_text: None,
        thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
        description: None,
        is_short: false,
        chapters: Vec::new(),
    }
}

fn map_db_err(err: rytm_db::DbError) -> BackendError {
    match err {
        rytm_db::DbError::PlaylistNotFound(id) => {
            BackendError::not_found(format!("playlist {id}"))
        }
        other => BackendError::internal(other.to_string()),
    }
}

fn map_innertube_err(err: rytm_innertube::InnerTubeError) -> BackendError {
    BackendError::Upstream(err.to_string())
}

#[cfg(feature = "rustyoutube")]
fn merge_videos_dedup(cloud: Vec<VideoItem>, local: Vec<VideoItem>) -> Vec<VideoItem> {
    let mut seen = HashSet::with_capacity(cloud.len() + local.len());
    let mut merged = Vec::with_capacity(cloud.len() + local.len());
    for item in cloud.into_iter().chain(local) {
        if seen.insert(item.id.clone()) {
            merged.push(item);
        }
    }
    merged
}

impl RytmBackend for LiveBackend {
    // ---------------------------------------------------------------- health & settings

    fn ram_mb(&self) -> BoxedFut<'_, BackendResult<f32>> {
        Box::pin(async { Ok(rytm_win::memory::current_process_ram_mb()) })
    }

    fn rustyoutube_compiled(&self) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async { Ok(cfg!(feature = "rustyoutube")) })
    }

    fn get_config(&self) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async { Ok(self.inner.config.read().clone()) })
    }

    #[allow(unused_mut)]
    fn update_config(&self, mut config: AppConfig) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async move {
            #[cfg(not(feature = "rustyoutube"))]
            {
                config.youtube_axis_enabled = false;
            }

            self.inner
                .config_manager
                .save(&config)
                .map_err(|e| BackendError::internal(format!("failed to save config: {e}")))?;

            let (rebuild_innertube, rebuild_cache) = {
                let prev = self.inner.config.read();
                let it_changed = prev.yt_dlp_path != config.yt_dlp_path
                    || prev.cookies_path != config.cookies_path
                    || prev.invidious_url != config.invidious_url
                    || prev.locale != config.locale;
                let cache_changed = prev.cache_max_mb != config.cache_max_mb;
                (it_changed, cache_changed)
            };

            if rebuild_innertube {
                let new_it = Arc::new(build_innertube(&config));
                let mut it_guard = self.inner.innertube.write();
                let active_session = self.inner.auth_session.read().clone();
                new_it.set_auth(active_session);
                *it_guard = new_it;
            }
            if rebuild_cache {
                if let Ok(new_cache) = AudioCacheManager::new(
                    &self.inner.data_dir,
                    config.cache_max_mb,
                    self.inner.db.clone(),
                ) {
                    *self.inner.cache.write() = new_cache;
                }
            }
            if !config.discord_rpc_enabled {
                self.inner.discord.disconnect();
            }

            self.inner.audio.set_eq(config.eq.clone());
            self.inner.player.write().apply_eq(config.eq.clone());
            *self.inner.config.write() = config.clone();

            self.emit_ws(WsEvent::State(self.current_snapshot()));
            Ok(config)
        })
    }

    // ------------------------------------------- official YouTube Music account & cloud library

    fn auth_status(&self) -> BoxedFut<'_, BackendResult<AccountStatus>> {
        Box::pin(async { Ok(self.inner.account_status.read().clone()) })
    }

    fn auth_sign_in(&self) -> BoxedFut<'_, BackendResult<SignInResponse>> {
        Box::pin(async {
            let sender = self.inner.desktop_signal.read().clone();
            if let Some(tx) = sender {
                tx(DesktopSignal::OpenLogin);
                Ok(SignInResponse {
                    ok: true,
                    mode: "webview".to_string(),
                    message: "Opened official YouTube Music sign-in window.".to_string(),
                })
            } else {
                Ok(SignInResponse {
                    ok: false,
                    mode: "web_hint".to_string(),
                    message: "Official WebView login is only available in desktop mode (launch rytm without --web).".to_string(),
                })
            }
        })
    }

    fn auth_sign_out(&self) -> BoxedFut<'_, BackendResult<AccountStatus>> {
        Box::pin(async {
            if let Err(err) = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir) {
                tracing::warn!(error = %err, "failed to delete DPAPI session file during sign-out");
            }
            self.apply_auth_session(None);
            let signed_out = AccountStatus::default();
            *self.inner.account_status.write() = signed_out.clone();
            if let Some(tx) = self.inner.desktop_signal.read().clone() {
                tx(DesktopSignal::ClearAuthWebView);
            }
            self.emit_ws(WsEvent::Auth(signed_out.clone()));
            self.emit_ws(WsEvent::Toast {
                level: "info".to_string(),
                message: "Signed out of YouTube Music.".to_string(),
            });
            Ok(signed_out)
        })
    }

    fn music_cloud_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            let it = self.innertube();
            if !it.is_authenticated() {
                return Ok(Vec::new());
            }
            let mut tracks = it
                .music
                .library_liked()
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut tracks);
            Ok(tracks)
        })
    }

    fn music_cloud_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<MusicShelfPlaylist>>> {
        Box::pin(async move {
            let it = self.innertube();
            if !it.is_authenticated() {
                return Ok(Vec::new());
            }
            it.music
                .library_playlists()
                .await
                .map_err(map_innertube_err)
        })
    }

    fn music_cloud_history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            let it = self.innertube();
            if !it.is_authenticated() {
                return Ok(Vec::new());
            }
            let mut tracks = it
                .music
                .library_history()
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut tracks);
            Ok(tracks)
        })
    }

    // ---------------------------------------------------------------- music axis

    fn music_home(&self) -> BoxedFut<'_, BackendResult<MusicHomeData>> {
        Box::pin(async move {
            let mut data = self
                .innertube()
                .music_home()
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut data.quick_picks);
            for section in &mut data.sections {
                self.hydrate_tracks(&mut section.items);
            }
            Ok(data)
        })
    }

    fn music_charts(&self, country: String) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        Box::pin(async move {
            let mut data = self
                .innertube()
                .music_charts(&country)
                .await
                .map_err(map_innertube_err)?;
            if data.country.is_empty() {
                data.country = country.to_uppercase();
            }
            self.hydrate_tracks(&mut data.top_tracks);
            self.hydrate_tracks(&mut data.trending_videos);
            Ok(data)
        })
    }

    fn music_search(
        &self,
        query: String,
        filter: String,
    ) -> BoxedFut<'_, BackendResult<MusicSearchResults>> {
        Box::pin(async move {
            if query.trim().is_empty() {
                return Ok(MusicSearchResults::default());
            }
            let mut results = self
                .innertube()
                .music_search(&query)
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut results.tracks);

            match filter.trim().to_ascii_lowercase().as_str() {
                "songs" => {
                    results.playlists.clear();
                }
                "playlists" => {
                    results.tracks.clear();
                }
                _ => {}
            }
            Ok(results)
        })
    }

    fn music_radio(&self, id: String) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            let mut tracks = self
                .innertube()
                .music_radio(&id)
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut tracks);
            Ok(tracks)
        })
    }

    fn music_playlist(&self, id: String) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            if let Ok(Some(local)) = self.inner.db.get_playlist(&id) {
                return Ok(local);
            }
            let mut remote = self
                .innertube()
                .music_playlist(&id)
                .await
                .map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut remote.tracks);
            let now = Utc::now().to_rfc3339();
            Ok(Playlist {
                id: remote.id,
                name: if remote.title.is_empty() {
                    "Playlist".to_string()
                } else {
                    remote.title
                },
                description: remote.description,
                cover_url: remote.cover_url,
                tracks: remote.tracks,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    fn palette_for_url(
        &self,
        id: String,
        url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<AdaptivePalette>> {
        Box::pin(async move { self.compute_palette(&id, url).await })
    }

    // ---------------------------------------------------------------- youtube axis

    fn youtube_search(
        &self,
        query: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            #[cfg(feature = "rustyoutube")]
            {
                if query.trim().is_empty() {
                    return Ok(Vec::new());
                }
                self.innertube()
                    .youtube_search(&query, hide_shorts)
                    .await
                    .map_err(map_innertube_err)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = (query, hide_shorts);
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

    fn youtube_video(&self, id: String) -> BoxedFut<'_, BackendResult<VideoDetails>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            #[cfg(feature = "rustyoutube")]
            {
                self.innertube()
                    .youtube_video_details(&id)
                    .await
                    .map_err(map_innertube_err)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = id;
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

    fn youtube_subscriptions(&self) -> BoxedFut<'_, BackendResult<Vec<ChannelSubscription>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            self.inner.db.list_subscriptions().map_err(map_db_err)
        })
    }

    fn youtube_subscribe(
        &self,
        channel_id: String,
        name: String,
        avatar_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ChannelSubscription>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let sub = ChannelSubscription {
                channel_id,
                name,
                avatar_url,
                subscribed_at: Utc::now().to_rfc3339(),
            };
            self.inner.db.upsert_subscription(&sub).map_err(map_db_err)?;
            Ok(sub)
        })
    }

    fn youtube_unsubscribe(&self, channel_id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let _ = self
                .inner
                .db
                .remove_subscription(&channel_id)
                .map_err(map_db_err)?;
            Ok(())
        })
    }

    fn youtube_feed(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            #[cfg(feature = "rustyoutube")]
            {
                let subs = self.inner.db.list_subscriptions().map_err(map_db_err)?;
                let innertube = self.innertube();
                let mut set = tokio::task::JoinSet::new();
                for sub in subs.into_iter().take(20) {
                    let client = innertube.clone();
                    set.spawn(async move {
                        client
                            .youtube_channel_feed(&sub.channel_id)
                            .await
                            .unwrap_or_default()
                    });
                }
                let mut items = Vec::new();
                while let Some(res) = set.join_next().await {
                    if let Ok(mut videos) = res {
                        items.append(&mut videos);
                    }
                }
                items.sort_by(|a, b| b.published_text.cmp(&a.published_text));
                if innertube.is_authenticated() {
                    match innertube.youtube.subscriptions_feed_authenticated().await {
                        Ok(cloud) => return Ok(merge_videos_dedup(cloud, items)),
                        Err(err) => {
                            tracing::debug!(
                                error = %err,
                                "authenticated YouTube subscriptions feed failed; falling back to local RSS"
                            );
                        }
                    }
                }
                Ok(items)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

    fn youtube_watch_later(&self) -> BoxedFut<'_, BackendResult<Vec<VideoItem>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let local_items = self.inner.db.list_watch_later().map_err(map_db_err)?;
            #[cfg(feature = "rustyoutube")]
            {
                let innertube = self.innertube();
                if innertube.is_authenticated() {
                    match innertube.youtube.watch_later_authenticated().await {
                        Ok(cloud) => return Ok(merge_videos_dedup(cloud, local_items)),
                        Err(err) => {
                            tracing::debug!(
                                error = %err,
                                "authenticated YouTube Watch Later failed; falling back to local DB"
                            );
                        }
                    }
                }
            }
            Ok(local_items)
        })
    }

    fn youtube_add_watch_later(&self, item: VideoItem) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            self.inner.db.add_watch_later(&item).map_err(map_db_err)
        })
    }

    fn youtube_remove_watch_later(&self, id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let _ = self.inner.db.remove_watch_later(&id).map_err(map_db_err)?;
            Ok(())
        })
    }

    // ---------------------------------------------------------------- player / queue / handoff

    fn snapshot(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async { Ok(self.current_snapshot()) })
    }

    fn play(&self, request: PlayRequest) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let target_axis = request.axis.unwrap_or_else(|| {
                if request.video.is_some() {
                    AppAxis::YouTube
                } else {
                    AppAxis::Music
                }
            });

            if target_axis == AppAxis::YouTube {
                self.ensure_youtube_enabled()?;
                // Stop native Rust audio so the browser `<video>` element plays without double audio.
                self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
                self.inner.audio.stop();
                *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;

                let video = if let Some(v) = request.video {
                    v
                } else if let Some(raw_id) = request.video_id {
                    let parsed = self.innertube().parse_url(&raw_id);
                    let vid = parsed.video_id.unwrap_or(raw_id);
                    #[cfg(feature = "rustyoutube")]
                    {
                        self.innertube()
                            .youtube_video_details(&vid)
                            .await
                            .map(|d| d.video)
                            .unwrap_or_else(|_| fallback_video(&vid))
                    }
                    #[cfg(not(feature = "rustyoutube"))]
                    {
                        fallback_video(&vid)
                    }
                } else {
                    return Err(BackendError::bad_request(
                        "play on YouTube axis requires `video` or `video_id`",
                    ));
                };

                let video_id = video.id.clone();
                let thumb = (!video.thumbnail_url.is_empty()).then(|| video.thumbnail_url.clone());

                {
                    let mut player = self.inner.player.write();
                    player.play_video(video);
                    if let Some(pos) = request.position_ms {
                        player.seek(pos);
                    }
                    player.set_status(PlaybackStatus::Playing);
                    player.snapshot.codec_info = "Cinema Video".to_string();
                }

                self.spawn_palette_update(video_id.clone(), thumb);
                self.spawn_sponsor_prefetch(video_id, AppAxis::YouTube);

                let snap = self.current_snapshot();
                self.refresh_smtc_state(&snap);
                self.maybe_update_discord(&snap);
                self.emit_ws(WsEvent::State(snap.clone()));
                return Ok(snap);
            }

            // Music axis playback.
            let (mut track, parsed_pos) = if let Some(track) = request.track {
                (track, None)
            } else if let Some(raw_id) = request.video_id {
                let parsed = self.innertube().parse_url(&raw_id);
                let id = parsed.video_id.unwrap_or(raw_id);
                let existing = self
                    .inner
                    .player
                    .read()
                    .snapshot
                    .queue
                    .items
                    .iter()
                    .find(|t| t.id == id)
                    .cloned();
                (
                    existing.unwrap_or_else(|| fallback_track(&id)),
                    parsed.position_ms,
                )
            } else if let Some(current) = self.inner.player.read().snapshot.current_track.clone() {
                (current, None)
            } else {
                return Err(BackendError::bad_request(
                    "play requires `track`, `video`, or `video_id`",
                ));
            };

            self.hydrate_track(&mut track);
            let start_pos = request.position_ms.or(parsed_pos);

            let has_current = self.inner.player.read().snapshot.current_track.is_some();
            if request.append_queue == Some(true) && has_current {
                self.inner.player.write().enqueue(track);
                self.persist_queue_best_effort();
                let snap = self.current_snapshot();
                self.emit_ws(WsEvent::State(snap.clone()));
                return Ok(snap);
            }

            {
                let mut player = self.inner.player.write();
                player.play_track(track.clone());
                if let Some(pos) = start_pos {
                    player.seek(pos);
                }
            }
            self.persist_queue_best_effort();
            self.start_music_track(track, start_pos).await;

            let snap = self.current_snapshot();
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn pause(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            if self.should_use_native_audio() {
                self.inner.audio.pause();
            }
            self.inner.player.write().set_status(PlaybackStatus::Paused);
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn resume(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let (axis, current_track, position_ms) = {
                let player = self.inner.player.read();
                (
                    player.snapshot.axis,
                    player.snapshot.current_track.clone(),
                    player.snapshot.position_ms,
                )
            };

            if axis == AppAxis::Music && self.should_use_native_audio() {
                let metrics = self.inner.audio.snapshot_metrics();
                match metrics.status {
                    PlaybackStatus::Paused => {
                        self.inner.audio.resume();
                        self.inner
                            .player
                            .write()
                            .set_status(PlaybackStatus::Playing);
                    }
                    PlaybackStatus::Playing | PlaybackStatus::Loading => {
                        self.inner
                            .player
                            .write()
                            .set_status(PlaybackStatus::Playing);
                    }
                    PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
                        if let Some(track) = current_track {
                            self.start_music_track(track, Some(position_ms)).await;
                        }
                    }
                }
            } else {
                self.inner
                    .player
                    .write()
                    .set_status(PlaybackStatus::Playing);
            }

            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn next(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { self.advance_with_radio().await })
    }

    fn prev(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let (outcome, track) = {
                let mut player = self.inner.player.write();
                let outcome = player.prev();
                (outcome, player.snapshot.current_track.clone())
            };

            match outcome {
                Advance::Restarted => {
                    if self.should_use_native_audio() {
                        self.inner.audio.seek_ms(0);
                        self.inner.audio.resume();
                    }
                }
                Advance::Advanced => {
                    if let Some(t) = track {
                        self.start_music_track(t, Some(0)).await;
                    }
                }
                Advance::Stopped => {
                    self.inner.audio.stop();
                }
            }

            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn seek(&self, position_ms: u64) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let axis = {
                let mut player = self.inner.player.write();
                player.seek(position_ms);
                player.snapshot.axis
            };
            if axis == AppAxis::Music && self.should_use_native_audio() {
                self.inner.audio.seek_ms(position_ms);
            }
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn set_volume(
        &self,
        volume: Option<f32>,
        muted: Option<bool>,
        playback_rate: Option<f32>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            {
                let mut player = self.inner.player.write();
                if let Some(v) = volume {
                    player.set_volume(v);
                    self.inner.audio.set_volume(v);
                }
                if let Some(m) = muted {
                    player.set_muted(m);
                    self.inner.audio.set_muted(m);
                }
                if let Some(rate) = playback_rate {
                    let clamped = rate.clamp(0.25, 4.0);
                    player.snapshot.playback_rate = clamped;
                    self.inner.audio.set_playback_rate(clamped);
                }
            }
            let snap = self.current_snapshot();
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn set_eq(&self, eq: EqSettings) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            self.inner.audio.set_eq(eq.clone());
            self.inner.player.write().apply_eq(eq.clone());
            {
                let mut cfg = self.inner.config.write();
                cfg.eq = eq;
                let _ = self.inner.config_manager.save(&cfg);
            }
            let snap = self.current_snapshot();
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn set_ab_loop(
        &self,
        a_ms: Option<u64>,
        b_ms: Option<u64>,
        clear: bool,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            {
                let mut player = self.inner.player.write();
                if clear {
                    player.set_ab_loop(None);
                } else {
                    match (a_ms, b_ms) {
                        (Some(a), Some(b)) => player.set_ab_loop(Some((a, b))),
                        (Some(a), None) => {
                            let b = player
                                .snapshot
                                .ab_loop
                                .map(|(_, old_b)| old_b)
                                .unwrap_or(player.snapshot.duration_ms);
                            player.set_ab_loop(Some((a, b)));
                        }
                        (None, Some(b)) => {
                            let a = player
                                .snapshot
                                .ab_loop
                                .map(|(old_a, _)| old_a)
                                .unwrap_or(0);
                            player.set_ab_loop(Some((a, b)));
                        }
                        (None, None) => {}
                    }
                }
            }
            let snap = self.current_snapshot();
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn get_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async { Ok(self.inner.player.read().snapshot.queue.clone()) })
    }

    fn enqueue(&self, mut request: EnqueueRequest) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            self.hydrate_tracks(&mut request.tracks);
            let mut play_first: Option<Track> = None;

            {
                let mut player = self.inner.player.write();
                if let Some(shuffle) = request.shuffle {
                    player.set_shuffle(shuffle);
                }
                if let Some(repeat) = request.repeat {
                    player.set_repeat(repeat);
                }
                if let Some(autoplay) = request.autoplay_radio {
                    player.set_autoplay_radio(autoplay);
                }
                if !request.tracks.is_empty() {
                    if request.play_now == Some(true) {
                        let first = request.tracks[0].clone();
                        player.play_track(first.clone());
                        for t in request.tracks.into_iter().skip(1) {
                            player.enqueue(t);
                        }
                        play_first = Some(first);
                    } else {
                        for t in request.tracks {
                            player.enqueue(t);
                        }
                    }
                }
            }

            if let Some(track) = play_first {
                self.start_music_track(track, Some(0)).await;
            }

            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn reorder_queue(
        &self,
        from_index: usize,
        to_index: usize,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let ok = self.inner.player.write().reorder_queue(from_index, to_index);
            if !ok {
                let len = self.inner.player.read().queue_len();
                if from_index >= len || to_index >= len {
                    return Err(BackendError::bad_request(format!(
                        "queue reorder out of range: {from_index} -> {to_index} (len {len})"
                    )));
                }
            }
            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn remove_queue_item(&self, index: usize) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let (removed, was_current, replacement) = {
                let mut player = self.inner.player.write();
                let was_cur = player.current_index() == Some(index);
                let ok = player.remove_queue_item(index);
                let next_track = player.snapshot.current_track.clone();
                (ok, was_cur, next_track)
            };
            if !removed {
                return Err(BackendError::bad_request(format!(
                    "queue index {index} out of range"
                )));
            }
            if was_current {
                match replacement {
                    Some(track) => self.start_music_track(track, Some(0)).await,
                    None => self.inner.audio.stop(),
                }
            }
            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn handoff(
        &self,
        to_axis: AppAxis,
        media_id: Option<String>,
        position_ms: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            if to_axis == AppAxis::YouTube {
                self.ensure_youtube_enabled()?;
            }

            let (from_axis, was_playing, current_pos, cur_track, cur_video) = {
                let player = self.inner.player.read();
                (
                    player.snapshot.axis,
                    player.snapshot.status == PlaybackStatus::Playing,
                    player.snapshot.position_ms,
                    player.snapshot.current_track.clone(),
                    player.snapshot.current_video.clone(),
                )
            };

            let target_pos = position_ms.unwrap_or(current_pos);
            let target_id = media_id
                .filter(|s| !s.trim().is_empty())
                .or_else(|| cur_track.as_ref().map(|t| t.id.clone()))
                .or_else(|| cur_video.as_ref().map(|v| v.id.clone()))
                .ok_or_else(|| {
                    BackendError::bad_request("handoff requires an active track/video or media_id")
                })?;

            let payload = HandoffPayload {
                from_axis,
                to_axis,
                media_id: target_id.clone(),
                position_ms: target_pos,
                was_playing,
            };

            match to_axis {
                AppAxis::YouTube => {
                    // Stop native Rust audio immediately so `<video>` plays without double audio.
                    self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
                    self.inner.audio.stop();
                    *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;

                    let video = {
                        #[cfg(feature = "rustyoutube")]
                        {
                            self.innertube()
                                .youtube_video_details(&target_id)
                                .await
                                .map(|d| d.video)
                                .unwrap_or_else(|_| {
                                    cur_track
                                        .as_ref()
                                        .filter(|t| t.id == target_id)
                                        .map(video_from_track)
                                        .unwrap_or_else(|| fallback_video(&target_id))
                                })
                        }
                        #[cfg(not(feature = "rustyoutube"))]
                        {
                            fallback_video(&target_id)
                        }
                    };

                    let thumb =
                        (!video.thumbnail_url.is_empty()).then(|| video.thumbnail_url.clone());
                    {
                        let mut player = self.inner.player.write();
                        player.play_video(video);
                        player.seek(target_pos);
                        player.set_status(if was_playing {
                            PlaybackStatus::Playing
                        } else {
                            PlaybackStatus::Paused
                        });
                        player.snapshot.codec_info = "Cinema Video".to_string();
                    }

                    self.spawn_palette_update(target_id.clone(), thumb);
                    self.spawn_sponsor_prefetch(target_id, AppAxis::YouTube);
                }
                AppAxis::Music => {
                    let mut track = cur_track
                        .filter(|t| t.id == target_id)
                        .or_else(|| {
                            cur_video
                                .as_ref()
                                .filter(|v| v.id == target_id)
                                .map(track_from_video)
                        })
                        .unwrap_or_else(|| fallback_track(&target_id));
                    self.hydrate_track(&mut track);

                    {
                        let mut player = self.inner.player.write();
                        player.play_track(track.clone());
                        player.seek(target_pos);
                    }
                    self.persist_queue_best_effort();
                    self.start_music_track(track, Some(target_pos)).await;
                }
            }

            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::Handoff(payload));
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn spectrum(&self) -> BoxedFut<'_, BackendResult<SpectrumFrame>> {
        Box::pin(async move {
            let (bands, peak) = self.inner.audio.spectrum();
            let position_ms = if self.should_use_native_audio() {
                self.inner.audio.snapshot_metrics().position_ms
            } else {
                self.inner.player.read().snapshot.position_ms
            };
            Ok(SpectrumFrame {
                bands,
                peak,
                position_ms,
            })
        })
    }

    // ---------------------------------------------------------------- library / services / cache

    fn list_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { self.inner.db.list_liked().map_err(map_db_err) })
    }

    fn toggle_like(&self, track: Track) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async move {
            let liked = self.inner.db.toggle_like(&track).map_err(map_db_err)?;
            let mut updated_snapshot = false;
            {
                let mut player = self.inner.player.write();
                if let Some(cur) = player.snapshot.current_track.as_mut() {
                    if cur.id == track.id {
                        cur.is_liked = liked;
                        updated_snapshot = true;
                    }
                }
                for item in &mut player.snapshot.queue.items {
                    if item.id == track.id {
                        item.is_liked = liked;
                    }
                }
            }
            if updated_snapshot {
                self.emit_ws(WsEvent::State(self.current_snapshot()));
            }
            let it = self.innertube();
            if it.is_authenticated() {
                let id = track.id.clone();
                tokio::spawn(async move {
                    if let Err(err) = it.music.set_like_status(&id, liked).await {
                        tracing::debug!(
                            video_id = %id,
                            liked,
                            error = %err,
                            "cloud like status sync failed"
                        );
                    }
                });
            }
            Ok(liked)
        })
    }

    fn list_playlists(&self) -> BoxedFut<'_, BackendResult<Vec<Playlist>>> {
        Box::pin(async move { self.inner.db.list_playlists().map_err(map_db_err) })
    }

    fn create_playlist(
        &self,
        name: String,
        description: Option<String>,
        tracks: Vec<Track>,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            self.inner
                .db
                .create_playlist(&name, description.as_deref(), tracks)
                .map_err(map_db_err)
        })
    }

    fn add_playlist_track(
        &self,
        playlist_id: String,
        track: Track,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            self.inner
                .db
                .add_track_to_playlist(&playlist_id, &track)
                .map_err(map_db_err)
        })
    }

    fn delete_playlist(&self, playlist_id: String) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let existed = self
                .inner
                .db
                .delete_playlist(&playlist_id)
                .map_err(map_db_err)?;
            if !existed {
                return Err(BackendError::not_found(format!("playlist {playlist_id}")));
            }
            Ok(())
        })
    }

    fn export_playlist(
        &self,
        playlist_id: String,
        format: ExportFormat,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            match format {
                ExportFormat::M3u8 => self
                    .inner
                    .db
                    .export_playlist_m3u8(&playlist_id)
                    .map_err(map_db_err),
                ExportFormat::Json => self
                    .inner
                    .db
                    .export_playlist_json(&playlist_id)
                    .map_err(map_db_err),
            }
        })
    }

    fn history(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { self.inner.db.list_history(100).map_err(map_db_err) })
    }

    fn stats(&self) -> BoxedFut<'_, BackendResult<ListeningStats>> {
        Box::pin(async move { self.inner.db.listening_stats().map_err(map_db_err) })
    }

    fn cache_summary(&self) -> BoxedFut<'_, BackendResult<CacheSummary>> {
        Box::pin(async move { self.inner.cache.read().summary().map_err(map_db_err) })
    }

    fn clear_cache(&self) -> BoxedFut<'_, BackendResult<CacheSummary>> {
        Box::pin(async move {
            let cache = self.inner.cache.read();
            cache.clear_all().map_err(map_db_err)?;
            cache.summary().map_err(map_db_err)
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
            if let Ok(Some(cached)) = self.inner.db.get_cached_lyrics(&id) {
                return Ok(cached);
            }

            let fallback = self
                .inner
                .player
                .read()
                .snapshot
                .current_track
                .as_ref()
                .filter(|t| t.id == id)
                .cloned();

            let title = title
                .filter(|s| !s.trim().is_empty())
                .or_else(|| fallback.as_ref().map(|t| t.title.clone()))
                .unwrap_or_default();
            let artist = artist
                .filter(|s| !s.trim().is_empty())
                .or_else(|| fallback.as_ref().map(|t| t.artist.clone()))
                .unwrap_or_default();
            let duration_ms = duration_ms
                .or_else(|| fallback.as_ref().map(|t| t.duration_ms))
                .unwrap_or(0);

            if title.is_empty() && artist.is_empty() {
                return Ok(LyricsBundle {
                    track_id: id,
                    synced: false,
                    source: "lrclib".to_string(),
                    lines: Vec::new(),
                    plain: None,
                });
            }

            let bundle = match self
                .inner
                .lyrics
                .fetch_lyrics(&id, &title, &artist, duration_ms)
                .await
            {
                Ok(b) => b,
                Err(err) => {
                    tracing::debug!(track_id = %id, error = %err, "lyrics fetch failed");
                    LyricsBundle {
                        track_id: id,
                        synced: false,
                        source: "lrclib".to_string(),
                        lines: Vec::new(),
                        plain: None,
                    }
                }
            };

            if bundle.synced || bundle.plain.is_some() {
                let _ = self.inner.db.put_cached_lyrics(&bundle);
            }
            Ok(bundle)
        })
    }

    fn sponsorblock(
        &self,
        id: String,
        axis: Option<AppAxis>,
    ) -> BoxedFut<'_, BackendResult<Vec<SponsorSegment>>> {
        Box::pin(async move {
            let axis = axis.unwrap_or_else(|| self.inner.player.read().snapshot.axis);
            self.fetch_sponsorblock_internal(&id, axis).await
        })
    }

    fn resolve_stream(
        &self,
        id: String,
        is_video: bool,
    ) -> BoxedFut<'_, BackendResult<StreamResolution>> {
        Box::pin(async move {
            if is_video {
                self.ensure_youtube_enabled()?;
            }
            let resolved = if is_video {
                self.innertube().resolve_video(&id).await
            } else {
                self.innertube().resolve_audio(&id).await
            }
            .map_err(map_innertube_err)?;

            Ok(StreamResolution {
                url: resolved.url,
                mime_type: resolved.mime_type,
                content_length: resolved.content_length,
                bitrate: resolved.bitrate,
                codec: resolved.codec,
                is_video: resolved.is_video,
            })
        })
    }

    fn get_cached_audio_path(&self, id: String) -> BoxedFut<'_, Option<PathBuf>> {
        Box::pin(async move {
            self.inner
                .cache
                .read()
                .get_cached_file(&id)
                .map(|(path, _)| path)
        })
    }

    fn store_cached_audio(
        &self,
        id: String,
        mime_type: String,
        bytes: Vec<u8>,
    ) -> BoxedFut<'_, BackendResult<PathBuf>> {
        Box::pin(async move {
            let ext = extension_for_mime(&mime_type);
            let path = self
                .inner
                .cache
                .read()
                .write_cached_bytes(&id, ext, &mime_type, &bytes)
                .map_err(map_db_err)?;
            Ok(path)
        })
    }
}

/// Resolve the application's data directory (`rytm-portable` next to the binary
/// in portable mode, or `rytm_win::ipc::default_data_dir()` otherwise).
pub fn resolve_data_dir(portable: bool) -> PathBuf {
    if portable {
        rytm_core::config::resolve_config_dir(true).unwrap_or_else(|_| PathBuf::from("rytm-portable"))
    } else {
        rytm_win::ipc::default_data_dir()
    }
}

/// Resolve the [`ConfigManager`] matching `portable` and `data_dir`.
pub fn resolve_config_manager(portable: bool, data_dir: &Path) -> ConfigManager {
    if portable {
        ConfigManager::from_dir(data_dir)
    } else {
        ConfigManager::new(false).unwrap_or_else(|_| ConfigManager::from_dir(data_dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_innertube::AuthCookie;
    use std::sync::atomic::AtomicUsize;

    fn sample_session() -> YouTubeAuthSession {
        YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".to_string(),
                value: "test-sapisid-value".to_string(),
                domain: ".youtube.com".to_string(),
                path: "/".to_string(),
                secure: true,
                expires: Some(1_900_000_000),
            }],
            auth_user: 0,
        }
    }

    #[tokio::test]
    #[cfg(windows)]
    async fn dpapi_restore_survives_config_rebuild_and_clears_on_sign_out() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-auth-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let bytes = serde_json::to_vec(&sample_session()).expect("serialize session");
        rytm_win::dpapi::save_encrypted_session(&dir, &bytes).expect("save DPAPI session");

        let backend = LiveBackend::new(ConfigManager::from_dir(&dir), dir.clone(), AppAxis::Music, true)
            .expect("construct backend");

        let status = backend.auth_status().await.expect("auth status");
        assert!(status.signed_in);
        assert_eq!(status.auth_source, "dpapi_restoring");
        assert!(backend.innertube().is_authenticated());

        // Trigger an InnerTube client rebuild via locale change; auth must survive.
        let mut cfg = backend.get_config().await.expect("get config");
        cfg.locale = if cfg.locale == "ja" { "en".to_string() } else { "ja".to_string() };
        backend.update_config(cfg).await.expect("update config");
        assert!(
            backend.innertube().is_authenticated(),
            "rebuilding InnerTubeClient on settings change must preserve auth session"
        );

        let cleared_count = Arc::new(AtomicUsize::new(0));
        let cleared_clone = cleared_count.clone();
        backend.attach_desktop_signal(Arc::new(move |sig| {
            if matches!(sig, DesktopSignal::ClearAuthWebView) {
                cleared_clone.fetch_add(1, Ordering::SeqCst);
            }
        }));

        let signed_out = backend.auth_sign_out().await.expect("sign out");
        assert!(!signed_out.signed_in);
        assert_eq!(signed_out.auth_source, "none");
        assert!(!backend.innertube().is_authenticated());
        assert_eq!(cleared_count.load(Ordering::SeqCst), 1);
        assert!(
            rytm_win::dpapi::load_encrypted_session(&dir)
                .expect("load after delete")
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sign_in_reports_web_hint_without_desktop_and_webview_when_attached() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-signin-mode-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(ConfigManager::from_dir(&dir), dir.clone(), AppAxis::Music, true)
            .expect("construct backend");

        let hint = backend.auth_sign_in().await.expect("web_hint sign-in");
        assert!(!hint.ok);
        assert_eq!(hint.mode, "web_hint");

        // Unauthenticated cloud endpoints return empty lists cleanly.
        assert!(backend.music_cloud_liked().await.expect("cloud liked").is_empty());
        assert!(backend.music_cloud_playlists().await.expect("cloud playlists").is_empty());
        assert!(backend.music_cloud_history().await.expect("cloud history").is_empty());

        let opened = Arc::new(AtomicUsize::new(0));
        let opened_clone = opened.clone();
        backend.attach_desktop_signal(Arc::new(move |sig| {
            if matches!(sig, DesktopSignal::OpenLogin) {
                opened_clone.fetch_add(1, Ordering::SeqCst);
            }
        }));

        let webview = backend.auth_sign_in().await.expect("webview sign-in");
        assert!(webview.ok);
        assert_eq!(webview.mode, "webview");
        assert_eq!(opened.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn merge_videos_dedup_places_cloud_ahead_of_local() {
        let make = |id: &str, title: &str| VideoItem {
            id: id.to_string(),
            title: title.to_string(),
            channel: "Channel".to_string(),
            channel_id: None,
            channel_avatar: None,
            duration_ms: 60_000,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        };

        let merged = merge_videos_dedup(
            vec![make("a", "cloud-a"), make("b", "cloud-b")],
            vec![make("b", "local-b"), make("c", "local-c")],
        );
        let ids: Vec<&str> = merged.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
        assert_eq!(merged[1].title, "cloud-b");
    }
}
