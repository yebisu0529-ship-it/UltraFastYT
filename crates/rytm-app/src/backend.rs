//! Live production [`RytmBackend`] wiring InnerTube, native Rust audio, SQLite library,
//! LRU audio cache, LRCLIB lyrics, SponsorBlock, Discord RPC, adaptive palettes, and WS events.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use rytm_audio::decoder::{RefreshedUrl, UrlRefreshWithHeadersFn};
use rytm_audio::engine::{LiveWaveformSnapshot, MediaSeekResult};
use rytm_audio::vocal_map::VocalEnvelope;
use rytm_audio::waveform::LyricHooks;
use rytm_audio::{AudioEngine, AudioInput, AudioMetrics};
use rytm_core::config::{ConfigManager, ConfigProblem};
use rytm_core::i18n::Locale;
use rytm_core::palette::extract_palette_from_bytes;
use rytm_core::recording::RecordingKey;
use rytm_core::state::{Advance, PlayerEngineState};
use rytm_core::{
    AccountStatus, AdaptivePalette, AppAxis, AppConfig, ApprovePlaylistProposalRequest,
    ApprovePlaylistProposalResponse, CANONICAL_THEMES, CHORD_CHART_VERSION, CacheSummary,
    ChannelSubscription, ChannelVideosPage, ChordChartJobStage, ChordChartUpdate, CinemaVideoMode,
    DiscoveryFeed, DiscoveryTrack, EqSettings, HandoffPayload, HiddenRecommendation,
    ListeningStats, LyricsBundle, LyricsDisplayMode, MediaSource, MusicChartsData, MusicHomeData,
    MusicSearchResults, MusicShelfPlaylist, PlaybackSnapshot, PlaybackStatus, Playlist,
    PlaylistPlace, PlaylistProposal, PlaylistProposalTarget, PopularMix, ProposePlaylistRequest,
    QueueState, SheetSageStatus, SignalPath, SignalStage, SleepTimerStatus, SponsorSegment,
    TalkTranslateRequest, TalkTranslateResponse, TalkTranslateStatus, Track, TrackWaveformMap,
    UpdateStatus, VideoDetails, VideoItem, VideoProgressItem, VideoStreamCatalog, WAVEFORM_VERSION,
    WaveformUpdate, WsEvent, YouTubeComment, YouTubeHomeData,
};
use rytm_core::{AlbumPage, ArtistPage, CatalogCard, CatalogMore};
use rytm_core::{ApplyHardwareSetupRequest, HardwareDiagnosis};
use rytm_db::{AudioCacheManager, KnownMusic, LibraryDb};
use rytm_innertube::{
    InnerTubeClient, ResolvedStream, ResolverConfig, YouTubeAuthSession, http_client_builder,
};
use rytm_server::backend::SignInResponse;
use rytm_server::{
    AudioOutputState, BackendError, BackendResult, BoxedFut, EnqueueRequest, ExportFormat,
    PlayRequest, RytmBackend, ServerState, SpectrumFrame, StreamResolution, SyncPositionRequest,
};
use rytm_services::{
    AI_SECRETS_ENTROPY, AI_SECRETS_FILE, Activity, AiClient, AiProviderKind, AiProviderSettings,
    AiSecretStore, DiscordRpc, LyricsClient, OAuthPkceSession, OAuthTokenSet, PlamoServerManager,
    ServiceError, SheetSageServerManager, SponsorBlockClient, refresh_oauth_token,
};
use rytm_win::dpapi::{delete_encrypted_blob, load_encrypted_blob, save_encrypted_blob};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use crate::ai_agent::{AiRunResult, AiStepEvent};
use crate::desktop::{DesktopSignal, DesktopSignalSender};
use crate::updater::{self, InstallTarget, RelaunchOptions, ReleaseUpdate};

mod autoplay;
mod catalog;
#[path = "copilot/mod.rs"]
mod copilot;
mod failures;
mod listening;
mod output_changes;
mod personal_home;
mod song_change;
mod youtube;

use failures::PlayFailure;
use song_change::{By, LoadedSong, Turn};

/// Discord application client id for UltraFastYT Rich Presence (optional best-effort decoration).
const DISCORD_CLIENT_ID: &str = "1314000000000000000";

/// Maximum entries retained in the in-memory cover-art palette cache.
const MAX_PALETTE_CACHE: usize = 256;
const MAX_PALETTE_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// Maximum custom wallpaper payload size (15 MiB).
pub(crate) const MAX_WALLPAPER_UPLOAD_BYTES: usize = 15 * 1024 * 1024;

/// Maximum track size eligible for background offline LRU audio caching (256 MiB).
const MAX_OFFLINE_CACHE_BYTES: usize = 256 * 1024 * 1024;

/// Maximum consecutive unplayable track auto-skips before stopping cleanly.
const MAX_CONSECUTIVE_SKIP_FAILURES: u32 = 5;

const AI_CONFIG_FILE: &str = "ai-config.json";
const UI_COMMAND_TIMEOUT: Duration = Duration::from_secs(12);
const OAUTH_FLOW_TIMEOUT: Duration = Duration::from_secs(300);
const HOME_CACHE_TTL: Duration = Duration::from_secs(60);
const CHARTS_CACHE_TTL: Duration = Duration::from_secs(300);
const MAX_CHARTS_CACHE_ENTRIES: usize = 32;

/// Opening a video asks for its picture and its sound. Both belong to one click, so the second
/// one takes a bot check that the first one got as its answer too.
const SAME_CLICK: Duration = Duration::from_secs(30);

const GAPLESS_MAX_ATTEMPTS: u32 = 3;
const GAPLESS_BACKOFF_BASE_SECS: u64 = 5;

fn sponsor_skip_allowed(
    seeked: bool,
    raw_position_ms: u64,
    target_ms: u64,
    active_ab_loop: Option<(u64, u64)>,
) -> bool {
    !seeked
        && target_ms > raw_position_ms.saturating_add(250)
        && active_ab_loop.is_none_or(|(a, b)| target_ms >= a && target_ms < b)
}

/// Where the playback that is over had no audio left, if it gave none since its last start or
/// seek. An engine that stands at zero has only not begun yet.
fn silent_from(end: &AudioMetrics) -> Option<u64> {
    let over = end.status == PlaybackStatus::Stopped && end.raw_position_ms > 0;
    (over && !end.sounded).then_some(end.raw_position_ms)
}

/// Drops a loop that starts where no audio is left. Every jump back there would end the playback
/// at once, and so on for ever.
fn drop_silent_loop(player: &mut PlayerEngineState, silent_from: Option<u64>) {
    let starts_at = player.snapshot.ab_loop.map(|(a, _)| a);
    if silent_from.is_some_and(|from| starts_at.is_some_and(|a| a >= from)) {
        player.set_ab_loop(None);
    }
}

fn parse_content_range_header(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes ")?.trim();
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start: u64 = start_str.trim().parse().ok()?;
    let end: u64 = end_str.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = match total_part.trim() {
        "*" => None,
        other => Some(other.parse().ok()?),
    };
    Some((start, end, total))
}

fn validate_ranged_cache_response(
    status: reqwest::StatusCode,
    offset: u64,
    expected_total: u64,
    content_range: Option<&str>,
) -> Option<Option<u64>> {
    if status == reqwest::StatusCode::PARTIAL_CONTENT {
        let (start, end, total) = parse_content_range_header(content_range?)?;
        if start != offset || end >= expected_total {
            return None;
        }
        if let Some(t) = total
            && t != expected_total
        {
            return None;
        }
        let slice_len = end.checked_sub(start)?.checked_add(1)?;
        return Some(Some(slice_len));
    }
    if offset == 0 && status == reqwest::StatusCode::OK {
        return Some(None);
    }
    None
}

fn validate_unranged_cache_response(
    status: reqwest::StatusCode,
    content_range: Option<&str>,
) -> Option<Option<u64>> {
    if status == reqwest::StatusCode::OK {
        return Some(None);
    }
    if status == reqwest::StatusCode::PARTIAL_CONTENT {
        let (start, end, total) = parse_content_range_header(content_range?)?;
        let total = total?;
        if start == 0 && total > 0 && end.checked_add(1) == Some(total) {
            return Some(Some(total));
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GaplessInFlight {
    track_id: String,
    generation: u64,
}

#[derive(Debug, Clone, Copy)]
struct GaplessFailureBackoff {
    attempts: u32,
    next_retry_at: Instant,
}

#[derive(Debug, Default)]
struct GaplessState {
    installed_id: Option<String>,
    in_flight: Option<GaplessInFlight>,
    failures: HashMap<(String, u64), GaplessFailureBackoff>,
}

impl GaplessState {
    fn reset(&mut self) {
        self.installed_id = None;
        self.in_flight = None;
        self.failures.clear();
    }

    fn try_reserve(&mut self, track_id: &str, generation: u64, now: Instant) -> bool {
        if self.installed_id.as_deref() == Some(track_id) || self.in_flight.is_some() {
            return false;
        }
        if let Some(backoff) = self.failures.get(&(track_id.to_string(), generation)) {
            if backoff.attempts >= GAPLESS_MAX_ATTEMPTS || now < backoff.next_retry_at {
                return false;
            }
        }
        self.in_flight = Some(GaplessInFlight {
            track_id: track_id.to_string(),
            generation,
        });
        true
    }

    fn mark_installed(&mut self, track_id: String, _generation: u64) {
        self.installed_id = Some(track_id);
        self.in_flight = None;
    }

    fn clear_failures(&mut self, track_id: &str, generation: u64) {
        self.failures.remove(&(track_id.to_string(), generation));
    }

    fn clear_in_flight_if_matches(&mut self, track_id: &str, generation: u64) {
        if self
            .in_flight
            .as_ref()
            .is_some_and(|f| f.track_id == track_id && f.generation == generation)
        {
            self.in_flight = None;
        }
    }

    fn record_failure(&mut self, track_id: String, generation: u64, now: Instant) {
        self.clear_in_flight_if_matches(&track_id, generation);
        let entry = self
            .failures
            .entry((track_id, generation))
            .or_insert(GaplessFailureBackoff {
                attempts: 0,
                next_retry_at: now,
            });
        entry.attempts = entry.attempts.saturating_add(1);
        let shift = entry.attempts.saturating_sub(1).min(4);
        let delay = Duration::from_secs(GAPLESS_BACKOFF_BASE_SECS.saturating_mul(1 << shift));
        entry.next_retry_at = now + delay;
    }
}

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

#[derive(Debug, Clone, Default)]
enum SleepTimerMode {
    #[default]
    Off,
    Minutes {
        deadline: Instant,
        minutes: u32,
        mode_label: String,
    },
    EndOfTrack,
}

#[derive(Debug, Default)]
struct SleepTimerState {
    mode: SleepTimerMode,
}

const OUTPUT_RECOVERY_COOLDOWN: Duration = Duration::from_secs(2);
const STALL_TIMEOUT: Duration = Duration::from_secs(8);

struct StallWatchdogState {
    media_id: Option<String>,
    last_pos_ms: u64,
    last_progress_at: Instant,
    recoveries: u8,
}

impl Default for StallWatchdogState {
    fn default() -> Self {
        Self {
            media_id: None,
            last_pos_ms: 0,
            last_progress_at: Instant::now(),
            recoveries: 0,
        }
    }
}

impl StallWatchdogState {
    fn observe(
        &mut self,
        id: &str,
        metrics: &AudioMetrics,
        just_started: bool,
        now: Instant,
    ) -> Option<u8> {
        if self.media_id.as_deref() != Some(id) {
            self.media_id = Some(id.to_owned());
            self.recoveries = 0;
        } else if !just_started && metrics.position_ms == self.last_pos_ms {
            let near_eof = metrics.duration_ms > 0
                && metrics.duration_ms.saturating_sub(metrics.position_ms) <= 1_500;
            if near_eof || self.recoveries >= 2 || now - self.last_progress_at < STALL_TIMEOUT {
                return None;
            }
            self.recoveries += 1;
            self.last_progress_at = now;
            return Some(self.recoveries);
        }
        self.last_pos_ms = metrics.position_ms;
        self.last_progress_at = now;
        None
    }
}

struct MidtrackRetry {
    media_id: String,
    position_ms: u64,
}

enum CinemaStart {
    Select,
    Handoff,
    Reopen { session: u64, repeat: bool },
}

/// A video that has the player and waits for its audio.
struct CinemaTurn {
    video: VideoItem,
    seq: u64,
    generation: u64,
}

/// What got the player once more after its end.
enum Again {
    Song((Turn, u64)),
    Video(CinemaTurn),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredVocalEnvelope {
    hop_ms: u32,
    samples: Vec<f32>,
}

fn encode_vocal_envelope(env: &VocalEnvelope) -> Option<String> {
    if env.hop_ms == 0 {
        return None;
    }
    let stored = StoredVocalEnvelope {
        hop_ms: env.hop_ms,
        samples: env
            .samples
            .iter()
            .map(|&v| if v.is_finite() { v.max(0.0) } else { 0.0 })
            .collect(),
    };
    serde_json::to_string(&stored).ok()
}

fn decode_vocal_envelope(raw: &str) -> Option<VocalEnvelope> {
    let stored: StoredVocalEnvelope = serde_json::from_str(raw).ok()?;
    if stored.hop_ms == 0 {
        return None;
    }
    Some(VocalEnvelope {
        hop_ms: stored.hop_ms,
        samples: stored
            .samples
            .into_iter()
            .map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 })
            .collect(),
    })
}

fn bundle_needs_vocal_map(bundle: &LyricsBundle) -> bool {
    bundle.synced
        && bundle.lines.iter().any(|line| {
            !line.text.trim().is_empty() && line.words.is_empty() && line.vocal_curve_ms.is_empty()
        })
}

#[derive(Debug, Clone, Copy)]
enum WaveformCaptureMode {
    Fresh,
    Promoted(Option<u64>),
    Same,
}

#[derive(Default)]
struct WaveformCoordinator {
    latest: Option<WaveformUpdate>,
    lyric_hooks: LyricHooks,
    lyric_generation: u64,
    cached_vocal: Option<(String, VocalEnvelope)>,
    active_cancel: Option<Arc<AtomicBool>>,
    active_track_id: Option<String>,
    active_epoch: Option<String>,
    complete_for_track: Option<String>,
    in_flight_track_id: Option<String>,
    stale_capture_epoch_max: u64,
    last_capture_epoch: u64,
    last_emitted_revision: u32,
}

impl WaveformCoordinator {
    fn presented(&self) -> Option<WaveformUpdate> {
        let mut update = self.latest.clone()?;
        self.lyric_hooks.apply(&mut update.map);
        Some(update)
    }

    fn next_revision(&mut self) -> u32 {
        let next = self.last_emitted_revision.saturating_add(1);
        self.last_emitted_revision = next;
        next
    }

    fn advance_live_revision(&mut self, incoming: u32) -> u32 {
        let next = self.last_emitted_revision.saturating_add(1).max(incoming);
        self.last_emitted_revision = next;
        next
    }
}

fn focused_music_item(snapshot: &PlaybackSnapshot) -> Option<(usize, &Track)> {
    let index = snapshot.queue.current_index?;
    let item = snapshot.queue.items.get(index)?;
    (snapshot.current_track.as_ref()?.id == item.id).then_some((index, item))
}

fn hydrate_current_duration(snapshot: &mut PlaybackSnapshot, duration_ms: u64) -> bool {
    let Some(track) = snapshot.current_track.as_mut() else {
        return false;
    };
    if track.duration_ms == 0 {
        track.duration_ms = duration_ms;
    }
    let Some(item) = snapshot
        .queue
        .current_index
        .and_then(|idx| snapshot.queue.items.get_mut(idx))
    else {
        return false;
    };
    if item.id == track.id && item.duration_ms == 0 {
        item.duration_ms = duration_ms;
        return true;
    }
    false
}

#[derive(Default)]
struct ResumePersistence {
    saved_level: (f32, bool),
    dismissed_video_session: Option<(String, u64)>,
    live_video_ids: HashSet<String>,
}

impl ResumePersistence {
    fn ignore_video_progress(&self, id: &str, session: u64) -> bool {
        self.live_video_ids.contains(id)
            || self
                .dismissed_video_session
                .as_ref()
                .is_some_and(|(dismissed, seq)| dismissed == id && *seq == session)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Checkpoint {
    Periodic,
    Boundary,
    Seek { position_ms: u64, generation: u64 },
}

const MAX_PENDING_CHORD_JOBS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ChordChartRequest {
    Prefetch,
    Active,
    Explicit,
}

struct ChordWorkerGuard(Option<LiveBackend>);

struct ChordAudioLookup {
    backend: LiveBackend,
    audio_id: String,
}

impl Drop for ChordAudioLookup {
    fn drop(&mut self) {
        let inner = &self.backend.inner;
        if !inner.in_flight_cache_ids.lock().contains(&self.audio_id) {
            let committed = inner.cache.read().get_cached_file(&self.audio_id).is_some();
            self.backend
                .resume_chart_after_audio(&self.audio_id, committed);
        }
    }
}

impl Drop for ChordWorkerGuard {
    fn drop(&mut self) {
        if let Some(backend) = &self.0 {
            let mut coordinator = backend.inner.chord_charts.lock();
            for update in coordinator.cancel_worker() {
                backend.emit_ws(WsEvent::ChordChartUpdated(update));
            }
        }
    }
}

#[derive(Default)]
struct ChordChartCoordinator {
    jobs: std::collections::HashMap<String, ChordChartUpdate>,
    pending: std::collections::VecDeque<(String, ChordChartRequest)>,
    worker_running: bool,
    reserved: Option<(String, ChordChartRequest)>,
    waiting_for_audio: HashMap<String, (String, ChordChartRequest)>,
}

impl ChordChartCoordinator {
    fn cancel_worker(&mut self) -> Vec<ChordChartUpdate> {
        self.worker_running = false;
        self.reserved
            .take()
            .into_iter()
            .chain(self.pending.drain(..))
            .filter_map(|(id, _)| {
                let update = self.jobs.get_mut(&id)?;
                update.stage = ChordChartJobStage::Failed;
                update.message = Some("Chord transcription cancelled".into());
                Some(update.clone())
            })
            .collect()
    }

    fn reserve_next(&mut self, current: Option<&str>) -> Option<(String, ChordChartRequest)> {
        if self.reserved.is_some() {
            return None;
        }
        let index = self
            .pending
            .iter()
            .position(|(id, _)| Some(id.as_str()) == current);
        if index.is_none() && current.is_some_and(|id| self.waiting_for_audio.contains_key(id)) {
            return None;
        }
        let index = index
            .or_else(|| {
                self.pending
                    .iter()
                    .position(|(_, request)| *request == ChordChartRequest::Explicit)
            })
            .unwrap_or_default();
        self.reserved = self.pending.remove(index);
        self.reserved.clone()
    }

    fn yield_to_current(&mut self, current: Option<&str>) -> Option<(String, ChordChartRequest)> {
        let current = current?;
        let (id, _) = self.reserved.as_ref()?;
        if id == current
            || self
                .jobs
                .get(id)
                .is_some_and(|job| job.stage == ChordChartJobStage::Transcribing)
            || !(self.waiting_for_audio.contains_key(current)
                || self.pending.iter().any(|(id, _)| id == current))
        {
            return None;
        }
        self.reserved.take()
    }

    fn take_audio_waiters(&mut self, audio_id: &str) -> Vec<(String, ChordChartRequest)> {
        self.waiting_for_audio
            .extract_if(|_, (source, _)| source == audio_id)
            .map(|(id, (_, request))| (id, request))
            .collect()
    }
}

struct LiveInner {
    config_manager: ConfigManager,
    config_save_lock: Mutex<()>,
    config: RwLock<AppConfig>,
    player: RwLock<PlayerEngineState>,
    innertube: RwLock<Arc<InnerTubeClient>>,
    audio: AudioEngine,
    output_change: Mutex<()>,
    db: LibraryDb,
    resume_persistence: Mutex<ResumePersistence>,
    cache: RwLock<AudioCacheManager>,
    browser_files: RwLock<HashMap<String, PathBuf>>,
    data_dir: PathBuf,
    lyrics: LyricsClient,
    sponsorblock: SponsorBlockClient,
    discord: DiscordRpc,
    http: reqwest::Client,
    palette_http: reqwest::Client,
    web_only: bool,
    portable: bool,
    update_state: RwLock<UpdateStatus>,
    update_lock: tokio::sync::Mutex<()>,
    palette_cache: RwLock<HashMap<String, AdaptivePalette>>,
    active_sponsors: RwLock<ActiveSponsors>,
    /// The playback that has the player. It changes together with what the player shows,
    /// under the player lock, see [`song_change`].
    play_generation: AtomicU64,
    /// Counts what the listener picked, so that a slow answer to an earlier pick is dropped.
    picks: AtomicU64,
    link_request_seq: AtomicU64,
    active_video_seq: AtomicU64,
    sync_epoch: AtomicU64,
    audio_media_id: RwLock<Option<String>>,
    video_mode: RwLock<Option<CinemaVideoMode>>,
    last_video_ended: Mutex<Option<(String, u64)>>,
    gapless_generation: AtomicU64,
    gapless_state: Mutex<GaplessState>,
    sleep_timer: Mutex<SleepTimerState>,
    last_audio_status: Mutex<PlaybackStatus>,
    last_output_recovery: Mutex<Option<Instant>>,
    stall_watchdog: Mutex<StallWatchdogState>,
    midtrack_retry: Mutex<Option<MidtrackRetry>>,
    /// The playback whose end is taken care of. What follows can wait for the network, and
    /// another song started meanwhile has an end of its own.
    eof_handled_gen: AtomicU64,
    ws_hub: OnceLock<Weak<ServerState>>,
    smtc_state: Mutex<SmtcSyncState>,
    last_discord: Mutex<DiscordSyncKey>,
    account_status: RwLock<AccountStatus>,
    auth_session: RwLock<Option<YouTubeAuthSession>>,
    auth_epoch: AtomicU64,
    auth_op_lock: tokio::sync::Mutex<()>,
    native_gpui_shell: AtomicBool,
    desktop_signal: RwLock<Option<DesktopSignalSender>>,
    web_shutdown: OnceLock<DesktopSignalSender>,
    wallpaper_lock: Mutex<()>,
    in_flight_cache_ids: Mutex<HashSet<String>>,
    in_flight_vocal_map: Mutex<HashSet<String>>,
    waveform_epoch_seq: AtomicU64,
    waveform: Mutex<WaveformCoordinator>,
    consecutive_skip_failures: AtomicU32,
    pending_pause_while_loading: AtomicBool,
    last_error_handled_gen: AtomicU64,
    recovery: Mutex<failures::Recovery>,
    autoplay: Mutex<autoplay::Autoplay>,
    listening: Mutex<listening::Listening>,
    listen_writer: Mutex<Option<(u64, i64)>>,
    personal_home: tokio::sync::Mutex<personal_home::PersonalHome>,
    /// Waits for a client that can show it.
    config_problem: Mutex<Option<ConfigProblem>>,
    #[cfg(test)]
    fake_youtube: Mutex<Option<Arc<youtube::fake::FakeYouTube>>>,
    unplayable_ids: RwLock<HashSet<String>>,
    like_sync: tokio::sync::Mutex<()>,
    visitor_warm_started: AtomicBool,
    eq_from_set_eq: AtomicBool,
    stale_eq_baselines: Mutex<Vec<EqSettings>>,
    eq_studio: Mutex<copilot::Studio>,
    last_sleep_emit: Mutex<Option<(String, u64, bool)>>,
    local_endpoint: RwLock<Option<(String, String)>>,
    ai_settings: RwLock<AiProviderSettings>,
    ai_client: AiClient,
    ai_runs: Mutex<Vec<ActiveAiRun>>,
    pending_ui_commands: Mutex<HashMap<String, tokio::sync::oneshot::Sender<serde_json::Value>>>,
    oauth_in_flight: Mutex<Option<JoinHandle<()>>>,
    recommendation_write: Mutex<()>,
    home_cache: RwLock<Option<(Instant, u64, MusicHomeData)>>,
    charts_cache: RwLock<HashMap<(String, Option<String>), (Instant, u64, MusicChartsData)>>,
    catalog: catalog::Catalog,
    feed_cache_gen: AtomicU64,
    home_fetch_lock: Arc<tokio::sync::Mutex<()>>,
    audio_watcher: Mutex<rytm_win::AudioOutputWatcher>,
    output_events: Mutex<output_changes::Changes>,
    output_revision: AtomicU64,
    talk_translate: Arc<PlamoServerManager>,
    sheetsage: Arc<SheetSageServerManager>,
    chord_charts: Mutex<ChordChartCoordinator>,
    next_analysis_generation: AtomicU64,
    last_prefetched_next_id: Mutex<Option<String>>,
    prefetch_waveforms: Mutex<std::collections::HashSet<String>>,
    sidecars_shutting_down: AtomicBool,
    lyrics_locks: Mutex<std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
}

struct UpdateOperation<'a>(&'a RwLock<UpdateStatus>);

impl Drop for UpdateOperation<'_> {
    fn drop(&mut self) {
        let mut status = self.0.write();
        if matches!(
            status.state.as_str(),
            "checking" | "downloading" | "verifying"
        ) {
            status.state = "error".into();
            status.message = None;
            status.error = Some("The update operation was interrupted.".into());
        }
    }
}

struct ActiveAiRun {
    id: String,
    cancel: Option<oneshot::Sender<()>>,
}

struct AiRunRegistration {
    backend: LiveBackend,
    id: String,
}

impl Drop for AiRunRegistration {
    fn drop(&mut self) {
        self.backend
            .inner
            .ai_runs
            .lock()
            .retain(|run| run.id != self.id);
    }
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
        Self::new_with_portable(config_manager, data_dir, initial_axis, web_only, false)
    }

    pub(crate) fn new_with_portable(
        config_manager: ConfigManager,
        data_dir: PathBuf,
        initial_axis: AppAxis,
        web_only: bool,
        portable: bool,
    ) -> Result<Self, String> {
        let (mut config, config_problem) = config_manager.open();
        config.theme = normalize_config_theme(&config.theme);
        config.eq.crossfade_secs = sanitize_crossfade(config.eq.crossfade_secs);
        #[cfg(not(feature = "rustyoutube"))]
        {
            config.youtube_axis_enabled = false;
        }

        std::fs::create_dir_all(&data_dir).map_err(|e| {
            format!(
                "failed to create data directory {}: {e}",
                data_dir.display()
            )
        })?;

        let db_path = data_dir.join("library.db");
        let db = LibraryDb::open(&db_path)
            .map_err(|e| format!("failed to open SQLite library {}: {e}", db_path.display()))?;
        let _ = db.purge_legacy_lyrics_cache();
        let cache = AudioCacheManager::new(&data_dir, config.cache_max_mb, db.clone())
            .map_err(|e| format!("failed to initialize audio cache: {e}"))?;

        let http = http_client_builder(cfg!(test))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;
        let palette_http = build_palette_http()
            .map_err(|e| format!("failed to build palette HTTP client: {e}"))?;
        let ai_http = http_client_builder(cfg!(test))
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|e| format!("failed to build AI HTTP client: {e}"))?;
        let ai_settings = load_ai_settings(&data_dir);

        let innertube = Arc::new(build_innertube(&config, &data_dir));
        let (restored_session, initial_account_status) =
            match rytm_win::dpapi::load_encrypted_session(&data_dir) {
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
                        tracing::warn!("stored DPAPI session holds no valid sign-in");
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

        let native_enabled = !web_only && config.audio_engine.eq_ignore_ascii_case("native");
        let audio = if cfg!(test) || web_only {
            let audio = AudioEngine::new_headless();
            audio.set_bluetooth_music_mode(config.bluetooth_music_mode);
            audio
        } else if native_enabled {
            AudioEngine::for_playback(
                config.audio_output_device.clone(),
                config.wasapi_exclusive,
                config.bluetooth_music_mode,
            )
        } else {
            AudioEngine::standby(config.bluetooth_music_mode)
        };
        audio.set_eq(config.eq.clone());

        let initial_video_mode = if initial_axis == AppAxis::YouTube {
            Some(if native_enabled && config.video_sync_native_audio {
                CinemaVideoMode::SyncedNative
            } else {
                CinemaVideoMode::MuxedBrowser
            })
        } else {
            None
        };

        // A fixed seed would shuffle every session the same way.
        let shuffle_seed = uuid::Uuid::new_v4().as_u128() as u64;
        let mut player = PlayerEngineState::new(shuffle_seed);
        player.apply_eq(config.eq.clone());
        if let Ok(Some((volume, muted))) = db.load_playback_level()
            && (0.0..=1.0).contains(&volume)
        {
            player.set_volume(volume);
            player.set_muted(muted);
            audio.set_volume(volume);
            audio.set_muted(muted);
        }
        let saved_level = (player.snapshot.volume, player.snapshot.muted);
        player.set_axis(initial_axis);
        player.snapshot.audio_engine = if native_enabled {
            "rust-cpal-symphonia".to_string()
        } else {
            "browser-html5".to_string()
        };

        if let Ok(Some((saved_queue, position_ms))) = db.load_queue_with_position() {
            player.snapshot.queue = saved_queue;
            if let Some(idx) = player.snapshot.queue.current_index {
                if let Some(track) = player.snapshot.queue.items.get(idx).cloned() {
                    player.snapshot.duration_ms = track.duration_ms;
                    player.snapshot.position_ms = if track.duration_ms > 0 {
                        position_ms.min(track.duration_ms)
                    } else {
                        position_ms
                    };
                    player.snapshot.current_track = Some(track);
                } else {
                    player.snapshot.queue.current_index = None;
                }
            }
            player = PlayerEngineState::from_snapshot(player.snapshot, shuffle_seed);
        }
        // Not `set_autoplay_radio`: a radio the listener asked for stays, autoplay or not.
        player.snapshot.queue.autoplay_radio = config.autoplay_radio;
        let initial_video_mode =
            initial_video_mode.filter(|_| player.snapshot.current_track.is_none());

        let lyrics = LyricsClient::new(http.clone());
        let sponsorblock = SponsorBlockClient::new(http.clone());
        let discord = DiscordRpc::new(DISCORD_CLIENT_ID);

        let visitor_warm_started = if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let it = innertube.clone();
            rt.spawn(async move {
                it.warm_visitor_data().await;
            });
            true
        } else {
            false
        };

        let sheetsage = Arc::new(SheetSageServerManager::new());
        sheetsage.set_idle_unload_secs(config.sheetsage.idle_unload_secs);
        let backend = Self {
            inner: Arc::new(LiveInner {
                config_manager,
                config_save_lock: Mutex::new(()),
                config: RwLock::new(config),
                player: RwLock::new(player),
                innertube: RwLock::new(innertube),
                audio,
                output_change: Mutex::new(()),
                db,
                resume_persistence: Mutex::new(ResumePersistence {
                    saved_level,
                    ..Default::default()
                }),
                cache: RwLock::new(cache),
                browser_files: RwLock::new(HashMap::new()),
                data_dir,
                lyrics,
                sponsorblock,
                discord,
                http,
                palette_http,
                web_only,
                portable,
                update_state: RwLock::new(updater::initial_status(&InstallTarget::current(false))),
                update_lock: tokio::sync::Mutex::new(()),
                palette_cache: RwLock::new(HashMap::new()),
                active_sponsors: RwLock::new(ActiveSponsors::default()),
                play_generation: AtomicU64::new(0),
                picks: AtomicU64::new(0),
                link_request_seq: AtomicU64::new(0),
                active_video_seq: AtomicU64::new(0),
                sync_epoch: AtomicU64::new(1),
                audio_media_id: RwLock::new(None),
                video_mode: RwLock::new(initial_video_mode),
                last_video_ended: Mutex::new(None),
                gapless_generation: AtomicU64::new(0),
                gapless_state: Mutex::new(GaplessState::default()),
                sleep_timer: Mutex::new(SleepTimerState::default()),
                last_audio_status: Mutex::new(PlaybackStatus::Stopped),
                last_output_recovery: Mutex::new(None),
                stall_watchdog: Mutex::new(StallWatchdogState::default()),
                midtrack_retry: Mutex::new(None),
                eof_handled_gen: AtomicU64::new(u64::MAX),
                ws_hub: OnceLock::new(),
                smtc_state: Mutex::new(SmtcSyncState::default()),
                last_discord: Mutex::new(DiscordSyncKey::default()),
                account_status: RwLock::new(initial_account_status),
                auth_session: RwLock::new(restored_session),
                auth_epoch: AtomicU64::new(1),
                auth_op_lock: tokio::sync::Mutex::new(()),
                native_gpui_shell: AtomicBool::new(false),
                desktop_signal: RwLock::new(None),
                web_shutdown: OnceLock::new(),
                wallpaper_lock: Mutex::new(()),
                in_flight_cache_ids: Mutex::new(HashSet::new()),
                in_flight_vocal_map: Mutex::new(HashSet::new()),
                waveform_epoch_seq: AtomicU64::new(0),
                waveform: Mutex::new(WaveformCoordinator::default()),
                consecutive_skip_failures: AtomicU32::new(0),
                pending_pause_while_loading: AtomicBool::new(false),
                last_error_handled_gen: AtomicU64::new(0),
                recovery: Mutex::default(),
                autoplay: Mutex::default(),
                listening: Mutex::default(),
                listen_writer: Mutex::new(None),
                personal_home: tokio::sync::Mutex::default(),
                config_problem: Mutex::new(config_problem),
                #[cfg(test)]
                fake_youtube: Mutex::default(),
                unplayable_ids: RwLock::new(HashSet::new()),
                like_sync: tokio::sync::Mutex::new(()),
                visitor_warm_started: AtomicBool::new(visitor_warm_started),
                eq_from_set_eq: AtomicBool::new(false),
                stale_eq_baselines: Mutex::new(Vec::new()),
                eq_studio: Mutex::new(copilot::Studio::default()),
                last_sleep_emit: Mutex::new(None),
                local_endpoint: RwLock::new(None),
                ai_settings: RwLock::new(ai_settings),
                ai_client: AiClient::new(ai_http),
                ai_runs: Mutex::new(Vec::new()),
                pending_ui_commands: Mutex::new(HashMap::new()),
                oauth_in_flight: Mutex::new(None),
                recommendation_write: Mutex::new(()),
                home_cache: RwLock::new(None),
                charts_cache: RwLock::new(HashMap::new()),
                catalog: catalog::Catalog::default(),
                feed_cache_gen: AtomicU64::new(1),
                home_fetch_lock: Arc::new(tokio::sync::Mutex::new(())),
                audio_watcher: Mutex::new(rytm_win::AudioOutputWatcher::start()),
                output_events: Mutex::default(),
                output_revision: AtomicU64::new(0),
                talk_translate: Arc::new(PlamoServerManager::new()),
                sheetsage,
                chord_charts: Mutex::default(),
                next_analysis_generation: AtomicU64::new(0),
                last_prefetched_next_id: Mutex::new(None),
                prefetch_waveforms: Mutex::default(),
                sidecars_shutting_down: AtomicBool::new(false),
                lyrics_locks: Mutex::default(),
            }),
        };
        backend.install_waveform_callback();
        Ok(backend)
    }

    async fn check_update_locked(
        &self,
        target: &Result<InstallTarget, String>,
        version: Option<&str>,
        include_prereleases: Option<bool>,
    ) -> BackendResult<Option<ReleaseUpdate>> {
        let mut status = updater::initial_status(target);
        status.state = "checking".into();
        *self.inner.update_state.write() = status.clone();
        let include_prereleases = include_prereleases
            .unwrap_or_else(|| self.inner.config.read().update_include_prereleases);
        let result = updater::check_for_updates(
            updater::API_BASE_URL,
            &mut status,
            include_prereleases,
            version,
        )
        .await;
        *self.inner.update_state.write() = status;
        result.map_err(|error| self.update_failure(BackendError::Upstream(error)))
    }

    fn update_failure(&self, error: BackendError) -> BackendError {
        let mut status = self.inner.update_state.write();
        status.state = "error".into();
        status.error = Some(error.to_string());
        status.message = None;
        error
    }

    /// Record the bound localhost HTTP base URL and session token for AI / MCP bridges.
    pub fn set_local_endpoint(&self, base_url: String, api_token: String) {
        let clean_base = base_url.trim().trim_end_matches('/').to_string();
        *self.inner.local_endpoint.write() = Some((clean_base, api_token));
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

    pub(crate) fn attach_web_shutdown(&self, sender: DesktopSignalSender) {
        let _ = self.inner.web_shutdown.set(sender);
    }

    pub fn set_native_gpui_shell(&self, enabled: bool) {
        let was_native = self.should_use_native_audio();
        self.inner
            .native_gpui_shell
            .store(enabled, Ordering::Release);
        if enabled {
            if !was_native && !self.inner.web_only {
                let _change = self.inner.output_change.lock();
                let cfg = self.inner.config.read();
                if (cfg.audio_output_device.is_some()
                    || cfg.wasapi_exclusive
                    || self.inner.audio.output_unavailable())
                    && let Err(error) = self
                        .inner
                        .audio
                        .set_output_device(cfg.audio_output_device.clone(), cfg.wasapi_exclusive)
                {
                    tracing::warn!(%error, "could not restore the selected audio output");
                }
            }
            let mut mode = self.inner.video_mode.write();
            if *mode == Some(CinemaVideoMode::MuxedBrowser) {
                *mode = Some(CinemaVideoMode::SyncedNative);
            }
            drop(mode);
            self.inner.player.write().snapshot.audio_engine = "native-rust".to_string();
        }
    }

    pub fn auth_epoch(&self) -> u64 {
        self.inner.auth_epoch.load(Ordering::Acquire)
    }

    pub async fn reload_dpapi_session(&self) {
        self.reload_dpapi_session_if_epoch(None).await;
    }

    pub async fn reload_dpapi_session_if_epoch(&self, expected_epoch: Option<u64>) {
        let _guard = self.inner.auth_op_lock.lock().await;
        if expected_epoch.is_some_and(|epoch| epoch != self.auth_epoch()) {
            if self.inner.auth_session.read().is_none() {
                let _ = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir);
            }
            return;
        }
        let bytes = match rytm_win::dpapi::load_encrypted_session(&self.inner.data_dir) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "failed to reload the encrypted sign-in session");
                return;
            }
        };
        let session = match serde_json::from_slice::<YouTubeAuthSession>(&bytes) {
            Ok(session) if session.is_authenticated() => session,
            Ok(_) => {
                tracing::warn!("harvested session holds no valid sign-in");
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "failed to deserialize the harvested session");
                return;
            }
        };
        if self.inner.auth_session.read().as_ref() != Some(&session) {
            drop(_guard);
            self.complete_webview_login_at_epoch(session, expected_epoch)
                .await;
        }
    }

    /// Persist and activate an official YouTube Music session harvested from `rytm`'s
    /// isolated WebView2 sign-in window.
    pub async fn complete_webview_login(&self, session: YouTubeAuthSession) {
        self.complete_webview_login_at_epoch(session, None).await;
    }

    pub async fn complete_webview_login_at_epoch(
        &self,
        session: YouTubeAuthSession,
        expected_epoch: Option<u64>,
    ) {
        if !session.is_authenticated() {
            tracing::warn!("complete_webview_login called without a valid sign-in");
            return;
        }

        let start_epoch = {
            let _guard = self.inner.auth_op_lock.lock().await;
            let current_epoch = self.auth_epoch();
            if expected_epoch.is_some_and(|epoch| epoch != current_epoch) {
                if self.inner.auth_session.read().is_none() {
                    let _ = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir);
                }
                return;
            }
            let next_epoch = self.inner.auth_epoch.fetch_add(1, Ordering::AcqRel) + 1;
            match serde_json::to_vec(&session) {
                Ok(bytes) => {
                    if let Err(err) =
                        rytm_win::dpapi::save_encrypted_session(&self.inner.data_dir, &bytes)
                    {
                        tracing::warn!(error = %err, "failed to persist encrypted DPAPI session");
                    }
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to serialize YouTubeAuthSession");
                }
            }
            self.apply_auth_session(Some(session.clone()));
            next_epoch
        };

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

        {
            let _guard = self.inner.auth_op_lock.lock().await;
            if self.auth_epoch() != start_epoch {
                if self.inner.auth_session.read().is_none() {
                    let _ = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir);
                }
                return;
            }
            let innertube = self.inner.innertube.read();
            let active_session = self.inner.auth_session.read();
            if active_session.as_ref() != Some(&session) {
                return;
            }
            innertube.set_premium(acct.is_premium);
            *self.inner.account_status.write() = acct.clone();
            if acct.is_premium {
                self.inner.unplayable_ids.write().clear();
            }
            self.invalidate_feed_caches();
            self.emit_ws(WsEvent::Auth(acct.clone()));

            let display_name = acct
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("YouTube Music Account");
            let premium = if acct.is_premium { " · Premium" } else { "" };
            self.tell(
                "info",
                format!("Signed in to YouTube Music as {display_name}{premium}"),
                format!("YouTube Music に {display_name} でログインしました{premium}"),
            );
        }
    }

    fn apply_auth_session(&self, session: Option<YouTubeAuthSession>) {
        let is_signed_out = session.is_none();
        let it_guard = self.inner.innertube.read();
        *self.inner.auth_session.write() = session.clone();
        it_guard.set_auth(session);
        if is_signed_out {
            it_guard.set_premium(false);
        }
        self.invalidate_feed_caches();
    }

    fn invalidate_feed_caches(&self) {
        self.inner.feed_cache_gen.fetch_add(1, Ordering::AcqRel);
        *self.inner.home_cache.write() = None;
        self.inner.charts_cache.write().clear();
    }

    fn prepare_home_data(&self, mut data: MusicHomeData) -> BackendResult<MusicHomeData> {
        let hidden = self
            .inner
            .db
            .hidden_recommendation_ids()
            .map_err(map_db_err)?;
        if !hidden.is_empty() {
            data.retain_recommendations(|track| !hidden.contains(&track.id));
        }
        self.filter_unplayable_tracks(&mut data.quick_picks);
        self.hydrate_tracks(&mut data.quick_picks);
        for section in &mut data.sections {
            self.filter_unplayable_tracks(&mut section.items);
            self.hydrate_tracks(&mut section.items);
        }
        data.sections.retain(|s| !s.items.is_empty());
        Ok(data)
    }

    fn prepare_charts_data(&self, data: &mut MusicChartsData) {
        self.filter_unplayable_tracks(&mut data.top_tracks);
        self.filter_unplayable_tracks(&mut data.trending_videos);
        self.hydrate_tracks(&mut data.top_tracks);
        self.hydrate_tracks(&mut data.trending_videos);
    }

    async fn fetch_music_home_cached(&self) -> BackendResult<MusicHomeData> {
        let cache_gen = self.inner.feed_cache_gen.load(Ordering::Acquire);
        if let Some((fetched_at, cached_gen, cached)) = self.inner.home_cache.read().as_ref() {
            if *cached_gen == cache_gen && fetched_at.elapsed() < HOME_CACHE_TTL {
                return self.prepare_home_data(cached.clone());
            }
        }

        let _flight = self.inner.home_fetch_lock.lock().await;
        let cache_gen = self.inner.feed_cache_gen.load(Ordering::Acquire);
        if let Some((fetched_at, cached_gen, cached)) = self.inner.home_cache.read().as_ref() {
            if *cached_gen == cache_gen && fetched_at.elapsed() < HOME_CACHE_TTL {
                return self.prepare_home_data(cached.clone());
            }
        }

        let mut data = self
            .innertube()
            .music_home()
            .await
            .map_err(map_innertube_err)?;
        if data.quick_picks.is_empty() && data.sections.is_empty() {
            // YouTube greets some new visitors with playlists only. The charts have songs.
            let locale = self.resolved_locale();
            let country = match locale {
                Locale::Ja => "JP",
                Locale::En => "US",
            };
            match self.fetch_charts_cached(country.into(), None, None).await {
                Ok(charts) => personal_home::fill_with_charts(&mut data, charts, locale),
                Err(error) => {
                    tracing::warn!(%error, "Home came without songs, and so did the charts")
                }
            }
        }
        let current_gen = self.inner.feed_cache_gen.load(Ordering::Acquire);
        if current_gen == cache_gen && (!data.quick_picks.is_empty() || !data.sections.is_empty()) {
            *self.inner.home_cache.write() = Some((Instant::now(), current_gen, data.clone()));
        }
        self.prepare_home_data(data)
    }

    async fn fetch_charts_cached(
        &self,
        country: String,
        genre: Option<String>,
        genre_params: Option<String>,
    ) -> BackendResult<MusicChartsData> {
        let cc = {
            let trimmed = country.trim().to_ascii_uppercase();
            if trimmed.is_empty() {
                "US".to_string()
            } else {
                trimmed
            }
        };
        let genre_key = genre
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let cache_key = (
            cc.clone(),
            genre_key.as_deref().map(|g| g.to_ascii_lowercase()),
        );
        let cache_gen = self.inner.feed_cache_gen.load(Ordering::Acquire);
        if let Some((fetched_at, cached_gen, cached)) =
            self.inner.charts_cache.read().get(&cache_key)
        {
            if *cached_gen == cache_gen && fetched_at.elapsed() < CHARTS_CACHE_TTL {
                let mut out = cached.clone();
                self.prepare_charts_data(&mut out);
                return Ok(out);
            }
        }

        let mut data = if let Some(ref g) = genre_key {
            self.innertube()
                .music_genre_charts(&cc, g, genre_params.as_deref())
                .await
                .map_err(map_innertube_err)?
        } else {
            self.innertube()
                .music_charts(&cc)
                .await
                .map_err(map_innertube_err)?
        };
        if data.country.is_empty() {
            data.country = cc.clone();
        }
        if genre_key.is_some() && data.genre.is_none() {
            data.genre = genre_key;
        }

        let current_gen = self.inner.feed_cache_gen.load(Ordering::Acquire);
        if current_gen == cache_gen
            && (!data.top_tracks.is_empty() || !data.trending_videos.is_empty())
        {
            let mut guard = self.inner.charts_cache.write();
            if guard.len() >= MAX_CHARTS_CACHE_ENTRIES && !guard.contains_key(&cache_key) {
                guard.retain(|_, (ts, g, _)| *g == current_gen && ts.elapsed() < CHARTS_CACHE_TTL);
                if guard.len() >= MAX_CHARTS_CACHE_ENTRIES {
                    if let Some(oldest_key) = guard
                        .iter()
                        .min_by_key(|(_, (ts, _, _))| *ts)
                        .map(|(k, _)| k.clone())
                    {
                        guard.remove(&oldest_key);
                    }
                }
            }
            guard.insert(cache_key, (Instant::now(), current_gen, data.clone()));
        }

        self.prepare_charts_data(&mut data);
        Ok(data)
    }

    async fn clear_expired_restored_session(
        &self,
        start_epoch: u64,
        restored_session: Option<&YouTubeAuthSession>,
    ) -> bool {
        let _guard = self.inner.auth_op_lock.lock().await;
        if self.auth_epoch() != start_epoch {
            return false;
        }
        let still_restoring = self.inner.account_status.read().auth_source == "dpapi_restoring";
        if !still_restoring {
            return false;
        }
        tracing::info!("restored DPAPI YouTube Music session expired; clearing auth state");
        let deleted =
            match rytm_win::dpapi::delete_encrypted_session_if(&self.inner.data_dir, |bytes| {
                serde_json::from_slice::<YouTubeAuthSession>(bytes)
                    .ok()
                    .as_ref()
                    == restored_session
            }) {
                Ok(deleted) => deleted,
                Err(error) => {
                    tracing::warn!(%error, "failed checking or deleting expired encrypted session");
                    false
                }
            };
        self.apply_auth_session(None);
        self.innertube().set_premium(false);
        let signed_out = AccountStatus::default();
        *self.inner.account_status.write() = signed_out.clone();
        self.emit_ws(WsEvent::Auth(signed_out));
        deleted
    }

    async fn hydrate_restored_auth(&self) {
        let (start_epoch, restored_session) =
            (self.auth_epoch(), self.inner.auth_session.read().clone());
        if restored_session.is_none() || !self.innertube().is_authenticated() {
            return;
        }
        match self.innertube().music.account_menu().await {
            Ok(mut acct) if acct.signed_in => {
                let _guard = self.inner.auth_op_lock.lock().await;
                if self.auth_epoch() != start_epoch || !self.innertube().is_authenticated() {
                    return;
                }
                acct.auth_source = "official_webview".to_string();
                if acct.name.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    acct.name = Some("YouTube Music Account".to_string());
                }
                self.innertube().set_premium(acct.is_premium);
                if acct.is_premium {
                    self.inner.unplayable_ids.write().clear();
                }
                *self.inner.account_status.write() = acct.clone();
                self.emit_ws(WsEvent::Auth(acct));
            }
            Ok(_) => {
                self.clear_expired_restored_session(start_epoch, restored_session.as_ref())
                    .await;
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to hydrate restored YouTube Music account profile");
                let _guard = self.inner.auth_op_lock.lock().await;
                if self.auth_epoch() != start_epoch {
                    return;
                }
                let still_restoring =
                    self.inner.account_status.read().auth_source == "dpapi_restoring";
                if still_restoring && self.innertube().is_authenticated() {
                    self.innertube().set_premium(false);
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

    pub async fn shutdown_sidecars(&self) {
        self.inner
            .sidecars_shutting_down
            .store(true, Ordering::Release);
        self.inner.sheetsage.shutdown();
        self.inner.talk_translate.shutdown();
    }

    /// Push a [`WsEvent`] to all connected WebSocket sessions.
    pub fn emit_ws(&self, event: WsEvent) {
        if let Some(hub) = self.inner.ws_hub.get().and_then(Weak::upgrade) {
            hub.ws.send(event);
        }
    }

    fn has_ws_listeners(&self) -> bool {
        self.inner
            .ws_hub
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|hub| hub.ws.has_listeners())
    }

    fn lightweight_media_snapshot(&self) -> PlaybackSnapshot {
        let player = self.inner.player.read();
        let snap = &player.snapshot;
        PlaybackSnapshot {
            axis: snap.axis,
            status: snap.status.clone(),
            position_ms: snap.position_ms,
            duration_ms: snap.duration_ms,
            current_track: snap.current_track.clone(),
            current_video: snap.current_video.clone(),
            ..Default::default()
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
        let (status, has_track, has_video, axis) = {
            let player = self.inner.player.read();
            (
                player.snapshot.status.clone(),
                player.snapshot.current_track.is_some(),
                player.snapshot.current_video.is_some(),
                player.snapshot.axis,
            )
        };
        match status {
            PlaybackStatus::Playing | PlaybackStatus::Loading => self.pause().await,
            PlaybackStatus::Paused => self.resume().await,
            PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
                if (axis == AppAxis::Music && has_track)
                    || (axis == AppAxis::YouTube && has_video)
                    || has_track
                {
                    self.resume().await
                } else {
                    self.next().await
                }
            }
        }
    }

    /// Stop audio playback cleanly (used on app shutdown or SMTC Stop).
    pub fn stop_playback(&self) {
        // A list that is still loading must not start after this.
        self.begin_pick();
        // The engine may have gone over to the next song by itself a moment ago.
        self.handle_gapless_promotions();
        self.checkpoint_playback(Checkpoint::Boundary);
        self.save_listen();
        self.flush_listens_sync();
        *self.inner.last_prefetched_next_id.lock() = None;
        {
            let mut gapless = self.inner.gapless_state.lock();
            let mut player = self.inner.player.write();
            self.drop_standby(&mut gapless);
            self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
            self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel);
            self.inner
                .pending_pause_while_loading
                .store(false, Ordering::Release);
            self.inner.audio.stop();
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            *self.inner.audio_media_id.write() = None;
            player.set_status(PlaybackStatus::Stopped);
            if player.snapshot.current_video.is_some() && self.inner.video_mode.read().is_some() {
                player.snapshot.position_ms = 0;
            }
        }
        self.reset_music_recovery();
        self.stop_waveform_pipeline();
        self.inner.discord.disconnect();
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.emit_ws(WsEvent::State(snap));
    }

    /// Switch axis directly without stopping or restarting active playback.
    pub async fn switch_axis(&self, axis: AppAxis) -> BackendResult<PlaybackSnapshot> {
        if axis == AppAxis::YouTube {
            self.ensure_youtube_enabled()?;
        }
        {
            let mut player = self.inner.player.write();
            player.show_axis(axis);
        }
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.emit_ws(WsEvent::State(snap.clone()));
        Ok(snap)
    }

    /// Spawn the lightweight background ticker that syncs audio engine metrics,
    /// handles gapless promotions & EOF (including Infinite Autoplay Radio),
    /// SponsorBlock auto-skip, AB-loop enforcement, Discord RPC, SMTC state,
    /// loudness/signal-path telemetry, Cinema `VideoSync`, and live spectrum frames.
    pub fn spawn_background_ticker(&self) -> JoinHandle<()> {
        if !self.inner.visitor_warm_started.swap(true, Ordering::AcqRel) {
            let it = self.innertube();
            tokio::spawn(async move {
                it.warm_visitor_data().await;
            });
        }
        if self.inner.account_status.read().auth_source == "dpapi_restoring" {
            let auth_bg = self.clone();
            tokio::spawn(async move {
                auth_bg.hydrate_restored_auth().await;
            });
        }
        if self.current_axis() == AppAxis::Music {
            let home_bg = self.clone();
            tokio::spawn(async move {
                let _ = home_bg.fetch_music_home_cached().await;
            });
        }

        let backend = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(50));
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut tick_count: u64 = 0;
            let mut last_tick = SystemTime::now();

            loop {
                interval.tick().await;
                let now = SystemTime::now();
                backend.notice_sleep(now.duration_since(last_tick).unwrap_or_default());
                last_tick = now;
                tick_count = tick_count.wrapping_add(1);
                backend.ticker_step(tick_count).await;
            }
        })
    }

    /// Pauses playback. With `only_video` it pauses only while that video is the one in the
    /// player. The player lock is held from that check to the last change the pause makes,
    /// because a new video takes over under the same lock: a pause sent for one video must
    /// not land on the next, not even as a pause that waits for it to load.
    fn pause_playback(&self, only_video: Option<&str>) -> PlaybackSnapshot {
        self.checkpoint_playback(Checkpoint::Boundary);
        let native_audio = self.should_use_native_audio();
        {
            let mut player = self.inner.player.write();
            let current = player.snapshot.current_video.as_ref();
            if only_video.is_some_and(|id| current.is_none_or(|video| video.id != id)) {
                drop(player);
                return self.current_snapshot();
            }
            if player.snapshot.status == PlaybackStatus::Loading {
                self.inner
                    .pending_pause_while_loading
                    .store(true, Ordering::Release);
            }
            if native_audio && self.native_audio_carries(player.snapshot.axis) {
                self.inner.audio.pause();
            }
            player.set_status(PlaybackStatus::Paused);
        }
        *self.inner.stall_watchdog.lock() = StallWatchdogState::default();
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.maybe_update_discord(&snap);
        if snap.axis == AppAxis::YouTube && snap.video_mode == Some(CinemaVideoMode::SyncedNative) {
            let mut frame = self.inner.audio.sync_clock();
            frame.sync_epoch = snap.sync_epoch;
            frame.running = false;
            self.emit_ws(WsEvent::VideoSync(frame));
        }
        self.emit_ws(WsEvent::State(snap.clone()));
        snap
    }

    fn reset_music_recovery(&self) {
        *self.inner.stall_watchdog.lock() = StallWatchdogState::default();
        self.forget_interruptions();
    }

    fn on_music_seek(&self, position_ms: u64) {
        self.listen_jumps();
        *self.inner.stall_watchdog.lock() = StallWatchdogState::default();
        if let Some(retry) = self.inner.midtrack_retry.lock().as_mut() {
            retry.position_ms = position_ms;
        }
    }

    fn watch_music_progress(&self, id: &str, metrics: &AudioMetrics, just_started: bool) {
        self.note_progress(id, metrics.position_ms);

        let now = Instant::now();
        let Some(attempt) =
            self.inner
                .stall_watchdog
                .lock()
                .observe(id, metrics, just_started, now)
        else {
            return;
        };
        let Some(track) = self
            .inner
            .player
            .read()
            .snapshot
            .current_track
            .clone()
            .filter(|t| t.id == id)
        else {
            return;
        };
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        let position_ms = metrics.position_ms;
        let bg = self.clone();
        tokio::spawn(async move {
            let current = bg.inner.audio.snapshot_metrics();
            if bg.inner.play_generation.load(Ordering::Acquire) != play_gen
                || bg.inner.stall_watchdog.lock().last_progress_at != now
                || current.status != PlaybackStatus::Playing
                || current.position_ms != position_ms
            {
                return;
            }
            if attempt == 1
                && bg.inner.audio.has_buffered_frames()
                && !bg.inner.audio.active_output_info().2
            {
                let Some(_change) = bg.inner.output_change.try_lock() else {
                    return;
                };
                let mut last = bg.inner.last_output_recovery.lock();
                if last
                    .is_none_or(|at| now.saturating_duration_since(at) >= OUTPUT_RECOVERY_COOLDOWN)
                {
                    *last = Some(now);
                    drop(last);
                    match bg.inner.audio.recover_output_route() {
                        Ok(handoff) => {
                            bg.finish_output_switch(handoff);
                            bg.publish_output_change();
                            return;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "stalled audio output could not be reopened");
                            if bg.inner.audio.output_unavailable() {
                                if bg.pause_for_output_loss() {
                                    bg.notify_output_loss(true);
                                }
                                bg.publish_output_change();
                                return;
                            }
                        }
                    }
                }
            }
            tracing::warn!(track_id = %track.id, position_ms, "restarting stalled playback");
            if attempt > 1 {
                bg.evict_broken_cache(&track.id);
            }
            bg.reload_song(play_gen).await;
        });
    }

    async fn ticker_step(&self, tick_count: u64) {
        self.expire_eq_preview(Instant::now());
        self.tick_sleep_timer().await;
        self.measure_listen();
        if tick_count.is_multiple_of(10) {
            self.keep_music_going();
            self.maybe_prefetch_next_track_stream();
        }
        // Two seconds in, the window is up and can show a message.
        if tick_count >= 40 && tick_count.is_multiple_of(20) {
            self.report_config_problem();
        }

        let use_native = self.should_use_native_audio();
        self.poll_audio_outputs(use_native);

        let (axis, video_mode, mut audio_media_id) = {
            let axis = self.inner.player.read().snapshot.axis;
            let vm = *self.inner.video_mode.read();
            let media_id = self.inner.audio_media_id.read().clone();
            (axis, vm, media_id)
        };
        let is_synced_cinema = video_mode == Some(CinemaVideoMode::SyncedNative);
        let is_music_audio =
            video_mode.is_none() && (axis == AppAxis::Music || audio_media_id.is_some());
        let native_active = use_native && (is_music_audio || is_synced_cinema);

        if native_active {
            let mut state_changed = false;

            if is_music_audio && self.handle_gapless_promotions() {
                audio_media_id = self.inner.audio_media_id.read().clone();
                state_changed = true;
            }

            let play_generation = self.inner.play_generation.load(Ordering::Acquire);
            let video_session = self.inner.active_video_seq.load(Ordering::Acquire);
            let video_epoch = is_synced_cinema.then(|| self.current_sync_epoch());
            let metrics;
            let prev_audio_status;

            let mut eof_detected = false;
            let mut ab_wrap_to: Option<u64> = None;
            let mut active_ab_loop: Option<(u64, u64)> = None;
            let mut seek_refused = false;
            let mut cinema_fallback_id: Option<String> = None;
            let mut music_failure = None;
            let mut queue_hydrated = false;
            let mut pause_enforced = false;
            let mut seeked = false;
            let current_media_id: Option<String>;

            {
                let mut player = self.inner.player.write();
                // Pause and Play change engine and player under this lock. An older look at the
                // engine would take the listener's last word back.
                metrics = self.inner.audio.snapshot_metrics();
                current_media_id = if is_synced_cinema {
                    player.snapshot.current_video.as_ref().map(|v| v.id.clone())
                } else {
                    player.snapshot.current_track.as_ref().map(|t| t.id.clone())
                };
                if current_media_id.is_none() && player.snapshot.status == PlaybackStatus::Stopped {
                    return;
                }
                if self.inner.play_generation.load(Ordering::Acquire) != play_generation
                    || current_media_id != audio_media_id
                    || video_mode != *self.inner.video_mode.read()
                {
                    return;
                }
                prev_audio_status = std::mem::replace(
                    &mut *self.inner.last_audio_status.lock(),
                    metrics.status.clone(),
                );

                if is_music_audio && metrics.duration_ms > 0 && audio_media_id == current_media_id {
                    queue_hydrated =
                        hydrate_current_duration(&mut player.snapshot, metrics.duration_ms);
                }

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
                    if metrics.status != PlaybackStatus::Loading || metrics.position_ms != 0 {
                        player.snapshot.position_ms = metrics.position_ms;
                    }

                    if metrics.status == PlaybackStatus::Playing
                        && self
                            .inner
                            .pending_pause_while_loading
                            .swap(false, Ordering::AcqRel)
                    {
                        pause_enforced = true;
                        player.snapshot.status = PlaybackStatus::Paused;
                        state_changed = true;
                    } else {
                        if metrics.status == PlaybackStatus::Playing && is_music_audio {
                            self.inner
                                .consecutive_skip_failures
                                .store(0, Ordering::Release);
                        }
                        if player.snapshot.status != metrics.status {
                            player.snapshot.status = metrics.status.clone();
                            state_changed = true;
                        }
                    }

                    active_ab_loop = player.snapshot.ab_loop.filter(|&(a, b)| b > a);
                    if let Some((a, b)) = active_ab_loop
                        && !pause_enforced
                        && metrics.status == PlaybackStatus::Playing
                        && metrics.raw_position_ms >= b
                    {
                        if is_synced_cinema {
                            let full_video = a == 0
                                && (b == player.snapshot.duration_ms
                                    || player
                                        .snapshot
                                        .current_video
                                        .as_ref()
                                        .is_some_and(|v| b == v.duration_ms));
                            if !full_video
                                && let Some(id) = current_media_id.as_deref()
                                && self.inner.audio.seek_ms_for_media(id, a)
                                    == MediaSeekResult::Applied
                            {
                                player.snapshot.position_ms = a;
                                seeked = true;
                            }
                        } else if b < player.snapshot.duration_ms
                            || !matches!(
                                self.inner.sleep_timer.lock().mode,
                                SleepTimerMode::EndOfTrack
                            )
                        {
                            ab_wrap_to = Some(a);
                            player.snapshot.position_ms = a;
                        }
                    }
                } else if let PlaybackStatus::Error(ref message) = metrics.status {
                    if let Some(confirmed) = metrics.seek_rollback_ms {
                        if player.snapshot.status != metrics.status {
                            tracing::warn!(error = %message, "seek failed");
                            player.snapshot.position_ms = confirmed;
                            player.snapshot.status = metrics.status.clone();
                            seek_refused = true;
                            state_changed = true;
                        }
                    } else if is_synced_cinema {
                        cinema_fallback_id = current_media_id.clone();
                        tracing::warn!(error = %message, "synced native cinema audio failed; falling back to muxed browser");
                    } else {
                        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
                        let should_handle = self
                            .inner
                            .last_error_handled_gen
                            .swap(play_gen, Ordering::AcqRel)
                            != play_gen;
                        if should_handle && let Some(track) = player.snapshot.current_track.clone()
                        {
                            tracing::warn!(track_id = %track.id, error = %message, "playback broke off");
                            player.set_status(PlaybackStatus::Loading);
                            player.snapshot.position_ms =
                                player.snapshot.position_ms.max(metrics.position_ms);
                            music_failure = Some((track, play_gen));
                        }
                    }
                } else if metrics.status == PlaybackStatus::Stopped
                    // After a pause the rest of a song can be shorter than a tick.
                    && ((matches!(
                        prev_audio_status,
                        PlaybackStatus::Playing | PlaybackStatus::Paused
                    ) && player.snapshot.status == PlaybackStatus::Playing)
                        || (is_synced_cinema
                            && metrics.raw_position_ms > 0
                            && matches!(
                                player.snapshot.status,
                                PlaybackStatus::Playing | PlaybackStatus::Loading
                            )))
                {
                    eof_detected = true;
                } else if metrics.status == PlaybackStatus::Stopped
                    && prev_audio_status == PlaybackStatus::Loading
                    && !matches!(
                        player.snapshot.status,
                        PlaybackStatus::Error(_) | PlaybackStatus::Stopped
                    )
                {
                    if is_synced_cinema {
                        cinema_fallback_id = current_media_id.clone();
                    } else if is_music_audio && metrics.position_ms > 0 {
                        player.snapshot.position_ms = metrics.position_ms;
                        eof_detected = true;
                    } else {
                        player.snapshot.status = PlaybackStatus::Stopped;
                        state_changed = true;
                    }
                }
            }

            if let Some(confirmed) = metrics.seek_rollback_ms
                && seek_refused
            {
                self.checkpoint_playback(Checkpoint::Seek {
                    position_ms: confirmed,
                    generation: play_generation,
                });
            }
            if queue_hydrated {
                self.persist_queue_best_effort();
                state_changed = true;
            }

            if pause_enforced {
                self.inner.audio.pause();
            }

            if let Some(vid) = cinema_fallback_id {
                self.fallback_cinema_to_muxed(&vid, video_session);
                return;
            }

            if let Some((failed_track, play_gen)) = music_failure {
                let bg = self.clone();
                tokio::spawn(async move {
                    bg.song_failed(failed_track, PlayFailure::Broken, play_gen)
                        .await;
                });
                return;
            }

            if let Some(target_ms) = ab_wrap_to {
                seeked = true;
                self.on_music_seek(target_ms);
                self.invalidate_gapless_standby();
                self.inner.audio.seek_ms(target_ms);
            }

            if seek_refused {
                self.tell(
                    "error",
                    "Could not jump to that position.",
                    "その位置には移動できませんでした。",
                );
            }

            // SponsorBlock auto-skip on Music axis (at most one automatic seek per tick).
            if !seeked
                && is_music_audio
                && !pause_enforced
                && metrics.status == PlaybackStatus::Playing
                && self.inner.config.read().sponsorblock_music_skip
                && let Some(media_id) = current_media_id.as_deref()
                && self.maybe_apply_sponsor_skip(media_id, metrics.raw_position_ms, active_ab_loop)
            {
                seeked = true;
                state_changed = true;
            }

            // Gapless next-track pre-resolve at >= 75% progress on Music axis.
            if is_music_audio && !pause_enforced && metrics.status == PlaybackStatus::Playing {
                if !seeked && let Some(id) = current_media_id.as_deref() {
                    self.watch_music_progress(
                        id,
                        &metrics,
                        prev_audio_status != PlaybackStatus::Playing,
                    );
                }
                self.maybe_prepare_gapless_next(metrics.position_ms, metrics.duration_ms);
            }

            // Push live 64-band FFT spectrum while playing.
            if !pause_enforced
                && metrics.status == PlaybackStatus::Playing
                && self.has_ws_listeners()
            {
                let (bands, peak) = self.inner.audio.spectrum();
                self.emit_ws(WsEvent::Spectrum {
                    bands,
                    peak,
                    position_ms: metrics.position_ms,
                });
            }

            // Push ~10 Hz loudness meter and Cinema VideoSync clock frames.
            if tick_count % 2 == 0 && self.has_ws_listeners() {
                if !pause_enforced && metrics.status == PlaybackStatus::Playing {
                    self.emit_ws(WsEvent::Loudness(self.inner.audio.loudness()));
                }
                if is_synced_cinema && (metrics.status == PlaybackStatus::Playing || state_changed)
                {
                    let mut frame = self.inner.audio.sync_clock();
                    frame.sync_epoch = self.current_sync_epoch();
                    if frame.media_id.is_empty() {
                        if let Some(id) = current_media_id.as_ref() {
                            frame.media_id = id.clone();
                        }
                    }
                    self.emit_ws(WsEvent::VideoSync(frame));
                }
            }

            if (state_changed
                || (metrics.status == PlaybackStatus::Playing && tick_count % 10 == 0))
                && self.has_ws_listeners()
            {
                self.emit_ws(WsEvent::SignalPath(self.inner.audio.signal_path()));
            }

            if eof_detected {
                let handled = &self.inner.eof_handled_gen;
                if is_music_audio
                    && handled.swap(play_generation, Ordering::AcqRel) != play_generation
                {
                    let bg = self.clone();
                    let silent_from = silent_from(&metrics);
                    tokio::spawn(async move {
                        bg.handle_track_eof(play_generation, silent_from).await;
                    });
                } else if let (Some(epoch), Some(id)) = (video_epoch, current_media_id.as_deref()) {
                    state_changed |= self.finish_native_video(id, video_session, epoch);
                }
            }

            if state_changed || tick_count % 10 == 0 {
                let emit_state = (state_changed
                    || (metrics.status == PlaybackStatus::Playing && tick_count % 10 == 0))
                    && self.has_ws_listeners();
                if emit_state {
                    let snap = self.current_snapshot();
                    self.refresh_smtc_state(&snap);
                    self.maybe_update_discord(&snap);
                    self.emit_ws(WsEvent::State(snap));
                } else {
                    let snap = self.lightweight_media_snapshot();
                    self.refresh_smtc_state(&snap);
                    self.maybe_update_discord(&snap);
                }
            }
        } else if tick_count % 12 == 0 {
            let snap = self.lightweight_media_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
        }
        if tick_count.is_multiple_of(100) {
            self.checkpoint_playback(Checkpoint::Periodic);
        }
    }

    async fn tick_sleep_timer(&self) {
        let action = {
            let mut timer = self.inner.sleep_timer.lock();
            match &timer.mode {
                SleepTimerMode::Off => None,
                SleepTimerMode::EndOfTrack => Some(Some(1.0)),
                SleepTimerMode::Minutes { deadline, .. } => {
                    let remaining_ms = deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis() as u64;
                    if remaining_ms == 0 {
                        timer.mode = SleepTimerMode::Off;
                        Some(None)
                    } else if remaining_ms <= 15_000 {
                        let progress = 1.0 - (remaining_ms as f64 / 15_000.0);
                        let gain = (0.5 * (1.0 + (std::f64::consts::PI * progress).cos())) as f32;
                        Some(Some(gain.clamp(0.0, 1.0)))
                    } else {
                        Some(Some(1.0))
                    }
                }
            }
        };

        match action {
            Some(Some(gain)) => {
                self.inner.audio.set_sleep_fade_gain(gain);
                let status = self.compute_sleep_status();
                let key = (
                    status.mode.clone(),
                    status.remaining_ms / 1000,
                    status.fading,
                );
                let should_emit = {
                    let mut last = self.inner.last_sleep_emit.lock();
                    if last.as_ref() != Some(&key) {
                        *last = Some(key);
                        true
                    } else {
                        false
                    }
                };
                if should_emit {
                    self.emit_ws(WsEvent::SleepTimer(status));
                }
            }
            Some(None) => {
                let _ = self.pause().await;
                self.inner.audio.set_sleep_fade_gain(1.0);
                self.emit_sleep_timer_fired();
                self.emit_ws(WsEvent::Toast {
                    level: "info".to_string(),
                    message: self.sleep_timer_message(false).to_owned(),
                });
            }
            None => {}
        }
    }

    fn report_config_problem(&self) {
        let hub = self.inner.ws_hub.get().and_then(Weak::upgrade);
        if !hub.is_some_and(|hub| hub.ws.has_listeners()) {
            return;
        }
        let (en, ja) = match self.inner.config_problem.lock().take() {
            None => return,
            Some(ConfigProblem::Repaired { lost }) if lost.is_empty() => return,
            Some(ConfigProblem::Repaired { .. }) => (
                "Some settings could not be read and are back at their defaults. The old file is kept as config.toml.bad.",
                "設定の一部を読み取れなかったため、初期設定に戻しました。元のファイルは config.toml.bad に残しています。",
            ),
            Some(ConfigProblem::NotSaving) => (
                "Your settings could not be opened. Changes are not saved this time.",
                "設定を開けませんでした。今回の変更は保存されません。",
            ),
        };
        self.tell("warn", en, ja);
    }

    fn sleep_timer_message(&self, at_end: bool) -> &'static str {
        match (self.resolved_locale(), at_end) {
            (Locale::Ja, true) => "曲が終わったので、スリープタイマーで一時停止しました。",
            (Locale::Ja, false) => "スリープタイマーで一時停止しました。",
            (Locale::En, true) => "Sleep timer paused playback at end of track.",
            (Locale::En, false) => "Sleep timer paused playback.",
        }
    }

    fn take_end_of_track_sleep_timer(&self) -> bool {
        let mut timer = self.inner.sleep_timer.lock();
        if matches!(timer.mode, SleepTimerMode::EndOfTrack) {
            timer.mode = SleepTimerMode::Off;
            true
        } else {
            false
        }
    }

    fn disarm_end_of_track_sleep_timer(&self) -> bool {
        let disarmed = self.take_end_of_track_sleep_timer();
        if disarmed {
            self.emit_sleep_timer_fired();
        }
        disarmed
    }

    /// Reports the timer that just went off by itself. A client that holds something back
    /// for a timer that fired can tell this from a timer that was switched off, which reports
    /// through `set_sleep_timer` without the mark.
    fn emit_sleep_timer_fired(&self) {
        *self.inner.last_sleep_emit.lock() = None;
        self.emit_ws(WsEvent::SleepTimer(SleepTimerStatus {
            fired: true,
            ..self.compute_sleep_status()
        }));
    }

    fn compute_sleep_status(&self) -> SleepTimerStatus {
        let mode = self.inner.sleep_timer.lock().mode.clone();
        match mode {
            SleepTimerMode::Off => SleepTimerStatus {
                active: false,
                mode: "off".to_string(),
                minutes: None,
                remaining_ms: 0,
                fading: false,
                fired: false,
            },
            SleepTimerMode::Minutes {
                deadline,
                minutes,
                mode_label,
            } => {
                let remaining_ms = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64;
                SleepTimerStatus {
                    active: true,
                    mode: mode_label,
                    minutes: Some(minutes),
                    remaining_ms,
                    fading: remaining_ms > 0 && remaining_ms <= 15_000,
                    fired: false,
                }
            }
            SleepTimerMode::EndOfTrack => {
                let remaining_ms = {
                    let player = self.inner.player.read();
                    if matches!(
                        player.snapshot.status,
                        PlaybackStatus::Playing | PlaybackStatus::Paused | PlaybackStatus::Loading
                    ) {
                        player
                            .snapshot
                            .duration_ms
                            .saturating_sub(player.snapshot.position_ms)
                    } else {
                        0
                    }
                };
                SleepTimerStatus {
                    active: true,
                    mode: "end_of_track".to_string(),
                    minutes: None,
                    remaining_ms,
                    fading: false,
                    fired: false,
                }
            }
        }
    }

    fn handle_gapless_promotions(&self) -> bool {
        self.apply_gapless_promotions(&mut self.inner.gapless_state.lock())
    }

    fn apply_gapless_promotions(&self, state: &mut GaplessState) -> bool {
        let promotions = self.inner.audio.drain_promotions();
        if promotions.is_empty() {
            return false;
        }
        let mut promoted_any = false;
        let allow_music = self.inner.video_mode.read().is_none();
        for promo in promotions {
            let sleep_triggered = self.disarm_end_of_track_sleep_timer();
            let (next_track, outcome) = {
                let mut player = self.inner.player.write();
                if player.snapshot.axis != AppAxis::Music && !allow_music {
                    continue;
                }
                let was_paused = player.snapshot.status == PlaybackStatus::Paused;
                let outcome = player.next();
                if outcome != Advance::Stopped {
                    self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
                    if let Some(track) = &player.snapshot.current_track {
                        *self.inner.audio_media_id.write() = Some(track.id.clone());
                    }
                    self.inner
                        .consecutive_skip_failures
                        .store(0, Ordering::Release);
                    if promo.duration_ms > 0 {
                        player.snapshot.duration_ms = promo.duration_ms;
                        hydrate_current_duration(&mut player.snapshot, promo.duration_ms);
                    }
                    if !promo.codec_info.is_empty() {
                        player.snapshot.codec_info = promo.codec_info.clone();
                    }
                    player.snapshot.position_ms = 0;
                    player.snapshot.status = if sleep_triggered || was_paused {
                        PlaybackStatus::Paused
                    } else {
                        PlaybackStatus::Playing
                    };
                }
                (player.snapshot.current_track.clone(), outcome)
            };
            self.reset_music_recovery();

            if sleep_triggered {
                self.inner.audio.pause();
                self.inner.audio.set_sleep_fade_gain(1.0);
                self.emit_ws(WsEvent::Toast {
                    level: "info".to_string(),
                    message: self.sleep_timer_message(true).to_owned(),
                });
            }

            self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
            state.reset();

            if outcome != Advance::Stopped {
                if let Some(mut track) = next_track {
                    self.hydrate_track(&mut track);
                    {
                        let mut player = self.inner.player.write();
                        let shown = player.snapshot.current_track.as_mut();
                        if let Some(shown) = shown.filter(|shown| shown.id == track.id) {
                            *shown = track.clone();
                            player.snapshot.cache_hit = track.is_cached;
                        }
                    }
                    self.bump_sync_epoch();
                    tracing::info!(track_id = %track.id, "song follows without a gap");
                    self.announce_stand_in(&track);
                    let capture = self.inner.audio.live_waveform_snapshot();
                    let capture_epoch = capture.map(|capture| capture.capture_epoch);
                    self.song_is_on(&track, 0, WaveformCaptureMode::Promoted(capture_epoch));
                } else {
                    self.stop_waveform_pipeline();
                }
                self.persist_queue_best_effort();
                promoted_any = true;
            } else {
                self.stop_waveform_pipeline();
            }
        }
        promoted_any
    }

    fn maybe_apply_sponsor_skip(
        &self,
        media_id: &str,
        raw_position_ms: u64,
        active_ab_loop: Option<(u64, u64)>,
    ) -> bool {
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        self.maybe_apply_sponsor_skip_with_play_gen(
            media_id,
            raw_position_ms,
            active_ab_loop,
            play_gen,
        )
    }

    fn maybe_apply_sponsor_skip_with_play_gen(
        &self,
        media_id: &str,
        raw_position_ms: u64,
        active_ab_loop: Option<(u64, u64)>,
        play_gen: u64,
    ) -> bool {
        let candidate = {
            let sponsors = self.inner.active_sponsors.read();
            if sponsors.media_id != media_id {
                return false;
            }
            let Some(seg) = rytm_services::find_active_segment(&sponsors.segments, raw_position_ms)
            else {
                return false;
            };
            let target_ms =
                rytm_services::sponsorblock::skip_target_ms(&sponsors.segments, raw_position_ms)
                    .unwrap_or(seg.end_ms);
            if !sponsor_skip_allowed(false, raw_position_ms, target_ms, active_ab_loop)
                || sponsors.skipped_uuids.contains(&seg.uuid)
            {
                return false;
            }
            let covered_uuids: Vec<String> = sponsors
                .segments
                .iter()
                .filter(|s| s.start_ms < target_ms && s.end_ms > raw_position_ms)
                .map(|s| s.uuid.clone())
                .collect();
            (seg.category.clone(), target_ms, covered_uuids)
        };

        let (category, target_ms, covered_uuids) = candidate;
        let effective_ms = {
            let player = self.inner.player.read();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return false;
            }
            let same_track = player
                .snapshot
                .current_track
                .as_ref()
                .is_some_and(|t| t.id == media_id);
            if !same_track {
                return false;
            }
            let live_ab_loop = player.snapshot.ab_loop.filter(|&(a, b)| b > a);
            if !sponsor_skip_allowed(false, raw_position_ms, target_ms, live_ab_loop) {
                return false;
            }
            player.preview_seek_effective(target_ms)
        };

        if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
            return false;
        }
        if self.inner.audio.seek_ms_for_media(media_id, effective_ms)
            == MediaSeekResult::MediaMismatch
        {
            return false;
        }

        let effective_ms = {
            let mut player = self.inner.player.write();
            if self.inner.play_generation.load(Ordering::Acquire) != play_gen {
                return false;
            }
            let same_track = player
                .snapshot
                .current_track
                .as_ref()
                .is_some_and(|t| t.id == media_id);
            if !same_track {
                return false;
            }
            let live_ab_loop = player.snapshot.ab_loop.filter(|&(a, b)| b > a);
            if !sponsor_skip_allowed(false, raw_position_ms, target_ms, live_ab_loop) {
                return false;
            }
            player.seek_effective(target_ms)
        };

        {
            let mut sponsors = self.inner.active_sponsors.write();
            if sponsors.media_id == media_id {
                sponsors.skipped_uuids.extend(covered_uuids);
            }
        }

        let saved_ms = effective_ms.saturating_sub(raw_position_ms);
        self.on_music_seek(effective_ms);
        self.invalidate_gapless_standby_if_play_gen(play_gen);
        self.emit_ws(WsEvent::SponsorSkipped { category, saved_ms });
        true
    }

    fn edit_music_queue<T>(&self, edit: impl FnOnce(&mut PlayerEngineState) -> T) -> T {
        let mut state = self.inner.gapless_state.lock();
        self.inner.audio.cancel_next();
        // A promotion that beat cancellation belongs to the pre-edit queue order.
        self.apply_gapless_promotions(&mut state);
        self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
        state.reset();
        let result = edit(&mut self.inner.player.write());
        self.schedule_next_analysis();
        self.maybe_prefetch_next_track_stream();
        result
    }

    fn invalidate_gapless_standby(&self) {
        let mut guard = self.inner.gapless_state.lock();
        self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
        self.inner.audio.cancel_next();
        guard.reset();
    }

    fn invalidate_gapless_standby_if_play_gen(&self, expected_play_gen: u64) {
        let mut guard = self.inner.gapless_state.lock();
        if self.inner.play_generation.load(Ordering::Acquire) != expected_play_gen {
            return;
        }
        self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
        self.inner.audio.cancel_next();
        guard.reset();
    }

    fn try_reserve_gapless_next(
        &self,
        next_track_id: &str,
        play_gen: u64,
        gapless_gen: u64,
        now: Instant,
    ) -> bool {
        let mut state = self.inner.gapless_state.lock();
        if self.inner.play_generation.load(Ordering::Acquire) != play_gen
            || self.inner.gapless_generation.load(Ordering::Acquire) != gapless_gen
        {
            return false;
        }
        if state.installed_id.as_deref() == Some(next_track_id) {
            let health = self.inner.audio.standby_health();
            if health.failed {
                self.inner.audio.cancel_next();
                state.installed_id = None;
                state.record_failure(next_track_id.to_string(), gapless_gen, now);
            } else if !health.present {
                state.installed_id = None;
            } else if health.ready {
                state.clear_failures(next_track_id, gapless_gen);
            }
        }
        state.try_reserve(next_track_id, gapless_gen, now)
    }

    fn maybe_prepare_gapless_next(&self, position_ms: u64, duration_ms: u64) {
        if duration_ms <= 5_000 || position_ms.saturating_mul(100) < duration_ms.saturating_mul(75)
        {
            return;
        }
        let play_gen = self.inner.play_generation.load(Ordering::Acquire);
        let gapless_gen = self.inner.gapless_generation.load(Ordering::Acquire);
        let is_music_axis_or_bg = {
            let axis = self.inner.player.read().snapshot.axis;
            axis == AppAxis::Music
                || (axis == AppAxis::YouTube && self.inner.video_mode.read().is_none())
        };
        if !is_music_axis_or_bg {
            return;
        }
        let next_track = {
            let player = self.inner.player.read();
            if player.snapshot.ab_loop.is_some() {
                return;
            }
            match player.peek_next() {
                Some(t) => t,
                None => return,
            }
        };
        if next_track.source == MediaSource::Local && next_track.local_path.is_none() {
            return;
        }

        if !self.try_reserve_gapless_next(&next_track.id, play_gen, gapless_gen, Instant::now()) {
            return;
        }

        let bg = self.clone();
        let next_id = next_track.id.clone();
        let next_duration_ms = next_track.duration_ms;
        let local_path = (next_track.source == MediaSource::Local)
            .then_some(next_track.local_path.clone())
            .flatten();

        tokio::spawn(async move {
            let candidate_still_valid = || {
                if bg.inner.play_generation.load(Ordering::Acquire) != play_gen
                    || bg.inner.gapless_generation.load(Ordering::Acquire) != gapless_gen
                {
                    return false;
                }
                let player = bg.inner.player.read();
                player.snapshot.ab_loop.is_none()
                    && player.peek_next().is_some_and(|track| track.id == next_id)
            };

            let install_standby = |input: AudioInput, codec: String, loudness: Option<f32>| {
                if !candidate_still_valid() {
                    bg.inner
                        .gapless_state
                        .lock()
                        .clear_in_flight_if_matches(&next_id, gapless_gen);
                    return;
                }
                let mut state = bg.inner.gapless_state.lock();
                let still_reserved = bg.inner.play_generation.load(Ordering::Acquire) == play_gen
                    && bg.inner.gapless_generation.load(Ordering::Acquire) == gapless_gen
                    && state
                        .in_flight
                        .as_ref()
                        .is_some_and(|f| f.track_id == next_id && f.generation == gapless_gen);
                if !still_reserved {
                    state.clear_in_flight_if_matches(&next_id, gapless_gen);
                    return;
                }
                match bg.inner.audio.prepare_next_with_id(
                    input,
                    next_duration_ms,
                    codec,
                    loudness,
                    Some(next_id.clone()),
                ) {
                    Ok(()) => state.mark_installed(next_id.clone(), gapless_gen),
                    Err(err) => {
                        tracing::debug!(track_id = %next_id, error = %err, "gapless prepare standby failed");
                        state.record_failure(next_id.clone(), gapless_gen, Instant::now());
                    }
                }
            };

            if let Some(lp) = local_path {
                let path = PathBuf::from(&lp);
                if path.is_file() {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_uppercase())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "FILE".to_string());
                    let codec = format!("Local · {ext}");
                    install_standby(AudioInput::File(path), codec, None);
                } else {
                    bg.inner.gapless_state.lock().record_failure(
                        next_id,
                        gapless_gen,
                        Instant::now(),
                    );
                }
                return;
            }

            let cached = bg
                .inner
                .cache
                .read()
                .get_cached_file(&bg.audio_id(&next_id));
            if let Some((path, mime)) = cached {
                let codec = format!("Cached · {mime}");
                install_standby(AudioInput::File(path), codec, None);
                return;
            }

            match bg.resolve_song(&next_track).await {
                Ok((audio_id, stream)) => {
                    bg.spawn_offline_cache_population(audio_id.clone(), &stream, next_duration_ms);
                    let codec_info = format_codec_info(&stream);
                    let input = bg.url_input_with_refresh(&audio_id, stream.url, stream.user_agent);
                    install_standby(input, codec_info, stream.loudness_lkfs);
                }
                Err(_) => {
                    bg.inner.gapless_state.lock().record_failure(
                        next_id,
                        gapless_gen,
                        Instant::now(),
                    );
                }
            }
        });
    }

    fn should_use_native_audio(&self) -> bool {
        self.inner.native_gpui_shell.load(Ordering::Acquire)
            || (!self.inner.web_only
                && self
                    .inner
                    .config
                    .read()
                    .audio_engine
                    .eq_ignore_ascii_case("native"))
    }

    fn should_use_browser_audio(&self) -> bool {
        !self.should_use_native_audio()
    }

    fn should_use_synced_cinema_audio(&self) -> bool {
        self.inner.native_gpui_shell.load(Ordering::Acquire)
            || (!self.should_use_browser_audio()
                && self.inner.config.read().video_sync_native_audio)
    }

    fn is_native_playback_active(&self, axis: AppAxis) -> bool {
        self.should_use_native_audio() && self.native_audio_carries(axis)
    }

    /// Whether the native audio engine carries what plays on `axis`, given that native audio
    /// is in use. It reads no configuration, so it may run under the player lock.
    fn native_audio_carries(&self, axis: AppAxis) -> bool {
        axis == AppAxis::Music
            || (axis == AppAxis::YouTube
                && (*self.inner.video_mode.read() == Some(CinemaVideoMode::SyncedNative)
                    || (self.inner.video_mode.read().is_none()
                        && self.inner.audio_media_id.read().is_some())))
    }

    fn bump_sync_epoch(&self) -> u64 {
        let audio_epoch = self.inner.audio.sync_clock().sync_epoch;
        let next = self.inner.sync_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let target = next.max(audio_epoch + 1);
        self.inner.sync_epoch.fetch_max(target, Ordering::AcqRel);
        target
    }

    fn current_sync_epoch(&self) -> u64 {
        let audio_epoch = self.inner.audio.sync_clock().sync_epoch;
        self.inner
            .sync_epoch
            .fetch_max(audio_epoch, Ordering::AcqRel)
            .max(audio_epoch)
    }

    fn url_input_with_refresh(
        &self,
        media_id: &str,
        url: String,
        user_agent: Option<String>,
    ) -> AudioInput {
        let allowed_origin = self
            .inner
            .config
            .read()
            .invidious_url
            .as_deref()
            .and_then(|s| reqwest::Url::parse(s.trim()).ok())
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            .map(|u| u.origin().ascii_serialization());
        let refresh = tokio::runtime::Handle::try_current().ok().map(|rt| {
            let backend = self.clone();
            let id = media_id.to_string();
            let refresh: UrlRefreshWithHeadersFn = Arc::new(move || {
                backend.innertube().invalidate_stream(&id);
                rt.block_on(async {
                    let stream = backend.ask_audio(&id).await.ok()?;
                    Some(RefreshedUrl {
                        url: stream.url,
                        user_agent: stream.user_agent,
                    })
                })
            });
            refresh
        });
        AudioInput::UrlWithHeaders {
            url,
            user_agent,
            refresh,
            allowed_origin,
        }
    }

    fn current_audio_output_state(&self) -> AudioOutputState {
        let (dev_id, dev_name, exclusive_active) = self.inner.audio.active_output_info();
        let mut devices = self.inner.audio.list_output_devices();
        for dev in &mut devices {
            if dev.id != "default" && dev.device_kind.is_empty() {
                let (kind, iface) = rytm_win::classify_audio_device(&dev.name);
                dev.device_kind = kind.to_string();
                if dev.interface_kind.is_empty() && iface != "bluetooth" {
                    dev.interface_kind = iface.to_string();
                }
            }
        }
        AudioOutputState {
            active_device: dev_id.unwrap_or(dev_name),
            exclusive_active,
            devices,
        }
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

    /// Shows a new like everywhere the song is, and tells YouTube Music.
    fn like_changed(&self, id: &str, liked: bool) {
        let is_current = {
            let mut player = self.inner.player.write();
            for item in &mut player.snapshot.queue.items {
                if item.id == id {
                    item.is_liked = liked;
                }
            }
            let current = player.snapshot.current_track.as_mut();
            current.filter(|track| track.id == id).map(|track| {
                track.is_liked = liked;
            })
        };
        if is_current.is_some() {
            self.emit_ws(WsEvent::State(self.current_snapshot()));
        }
        // A sign-in while the like waits for its turn must not give it to another account.
        let account = self.innertube().music.for_this_account();
        if account.is_authenticated() {
            let (bg, id, epoch) = (self.clone(), id.to_owned(), self.auth_epoch());
            tokio::spawn(async move {
                // One after the other, and each sends what holds by then: the answer to a first
                // click must not arrive after the answer to a second one.
                let _one_at_a_time = bg.inner.like_sync.lock().await;
                if bg.auth_epoch() != epoch {
                    return;
                }
                let Ok(liked) = bg.inner.db.is_liked(&id) else {
                    return;
                };
                if let Err(error) = account.set_like_status(&id, liked).await {
                    tracing::debug!(video_id = %id, liked, %error, "cloud like status sync failed");
                }
            });
        }
    }

    fn begin_link_lookup(&self) -> impl Fn() -> bool + '_ {
        let seq = self
            .inner
            .link_request_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let generation = self.inner.play_generation.load(Ordering::Acquire);
        let session = self.inner.active_video_seq.load(Ordering::Acquire);
        move || {
            self.inner.link_request_seq.load(Ordering::Acquire) == seq
                && self.inner.play_generation.load(Ordering::Acquire) == generation
                && self.inner.active_video_seq.load(Ordering::Acquire) == session
        }
    }

    /// Whether the listener picked nothing else since [`RytmBackend::begin_pick`] gave `pick`.
    fn is_latest_pick(&self, pick: u64) -> bool {
        self.inner.picks.load(Ordering::Acquire) == pick
    }

    fn hydrate_track(&self, track: &mut Track) {
        track.is_liked = self.inner.db.is_liked(&track.id).unwrap_or(false);
        track.is_cached = self.inner.cache.read().get_cached_file(&track.id).is_some();
    }

    fn hydrate_tracks(&self, tracks: &mut [Track]) {
        if let Err(err) = self.inner.cache.read().annotate_tracks(tracks) {
            tracing::warn!(error = %err, "failed to read track availability");
            for track in tracks {
                track.is_cached = false;
                track.is_liked = false;
            }
        }
    }

    fn current_snapshot(&self) -> PlaybackSnapshot {
        let mut snap = self.inner.player.read().snapshot_with_neighbors();
        let native = self.should_use_native_audio();
        let (_dev_id, dev_name, excl_active) = self.inner.audio.active_output_info();
        snap.ram_mb = rytm_win::memory::current_process_ram_mb();
        snap.audio_engine = if native {
            "rust-cpal-symphonia".to_string()
        } else {
            "browser-html5".to_string()
        };
        snap.sync_epoch = self.current_sync_epoch();
        snap.audio_media_id = if native {
            self.inner.audio_media_id.read().clone()
        } else {
            None
        };
        snap.video_mode = if snap.axis == AppAxis::YouTube {
            *self.inner.video_mode.read()
        } else {
            None
        };
        snap.signal_path = Some(if native {
            self.inner.audio.signal_path()
        } else {
            browser_signal_path(&snap)
        });
        snap.loudness = if native {
            Some(self.inner.audio.loudness())
        } else {
            None
        };
        snap.output_device = Some(if native {
            dev_name
        } else {
            "Browser Audio Output".to_string()
        });
        snap.output_revision = self.inner.output_revision.load(Ordering::Acquire);
        snap.wasapi_exclusive_active = native && excl_active;
        snap
    }

    fn persist_queue_best_effort(&self) {
        self.persist_edited_queue(false);
    }

    fn persist_edited_queue(&self, removed_focus: bool) {
        let _guard = self.inner.resume_persistence.lock();
        let player = self.inner.player.read();
        let snap = &player.snapshot;
        let video_owns_clock =
            snap.current_video.is_some() && self.inner.video_mode.read().is_some();
        let position = if !video_owns_clock && focused_music_item(snap).is_some() {
            Some(snap.position_ms)
        } else {
            removed_focus.then_some(0)
        };
        let queue = player.queue_to_save();
        drop(player);
        if let Err(err) = self.inner.db.save_queue_with_position(&queue, position) {
            tracing::debug!(error = %err, "failed to persist queue snapshot");
        }
    }

    fn apply_seek_rollback(&self, generation: u64, confirmed: u64) -> bool {
        let mut player = self.inner.player.write();
        if self.inner.play_generation.load(Ordering::Acquire) != generation {
            return false;
        }
        let snap = &mut player.snapshot;
        let id = match *self.inner.video_mode.read() {
            Some(CinemaVideoMode::SyncedNative) => snap.current_video.as_ref().map(|v| &v.id),
            Some(_) => None,
            None => snap.current_track.as_ref().map(|t| &t.id),
        };
        if id.is_none() || id != self.inner.audio_media_id.read().as_ref() {
            return false;
        }
        snap.position_ms = confirmed;
        true
    }

    fn checkpoint_playback(&self, mut reason: Checkpoint) {
        let mut state = self.inner.resume_persistence.lock();
        // A user can pause, switch or quit before the next player tick.
        if reason == Checkpoint::Boundary {
            let generation = self.inner.play_generation.load(Ordering::Acquire);
            if let Some(confirmed) = self.inner.audio.snapshot_metrics().seek_rollback_ms
                && self.apply_seek_rollback(generation, confirmed)
            {
                reason = Checkpoint::Seek {
                    position_ms: confirmed,
                    generation,
                };
            }
        }
        let level = {
            let player = self.inner.player.read();
            (player.snapshot.volume, player.snapshot.muted)
        };
        if level != state.saved_level {
            match self.inner.db.save_playback_level(level.0, level.1) {
                Ok(()) => state.saved_level = level,
                Err(err) => tracing::warn!(error = %err, "failed to save volume and mute"),
            }
        }
        let player = self.inner.player.read();
        let snap = &player.snapshot;
        if reason == Checkpoint::Periodic && snap.status != PlaybackStatus::Playing {
            return;
        }
        let position = match reason {
            Checkpoint::Seek {
                position_ms,
                generation,
            } => {
                if generation != self.inner.play_generation.load(Ordering::Acquire) {
                    return;
                }
                position_ms
            }
            _ => snap.position_ms,
        };
        let mode = *self.inner.video_mode.read();
        let result = if let Some(video) = snap.current_video.as_ref().filter(|_| mode.is_some()) {
            // Muxed browser playback reports its own clock through youtube_save_progress.
            if mode != Some(CinemaVideoMode::SyncedNative)
                || self.inner.audio_media_id.read().as_deref() != Some(video.id.as_str())
            {
                return;
            }
            let session = self.inner.active_video_seq.load(Ordering::Acquire);
            if video.duration_ms == 0
                || !valid_video_id(&video.id)
                || state.ignore_video_progress(&video.id, session)
            {
                return;
            }
            let started = position > 0
                && matches!(
                    snap.status,
                    PlaybackStatus::Playing | PlaybackStatus::Paused
                )
                && self.inner.audio.is_carrying(&video.id);
            if !matches!(reason, Checkpoint::Seek { .. }) && !started {
                return;
            }
            let video = video.clone();
            drop(player);
            self.inner
                .db
                .save_video_progress(&video.id, position, video.duration_ms, Some(&video))
                .map(|_| ())
        } else {
            let Some((index, track)) = focused_music_item(snap) else {
                return;
            };
            if snap.status == PlaybackStatus::Stopped && !matches!(reason, Checkpoint::Seek { .. })
            {
                return;
            }
            let id = track.id.clone();
            drop(player);
            self.inner.db.update_queue_position(index, &id, position)
        };
        if let Err(err) = result {
            tracing::warn!(error = %err, "failed to persist playback position");
        }
    }

    fn finish_video_progress(&self, id: &str) {
        let mut state = self.inner.resume_persistence.lock();
        if self
            .inner
            .player
            .read()
            .snapshot
            .current_video
            .as_ref()
            .is_some_and(|v| v.id == id)
        {
            self.clear_finished_video(&mut state, id);
        }
    }

    fn clear_finished_video(&self, state: &mut ResumePersistence, id: &str) {
        if let Err(err) = self.inner.db.delete_video_progress(id) {
            tracing::warn!(error = %err, "failed to clear finished video");
        } else {
            state.dismissed_video_session = Some((
                id.to_owned(),
                self.inner.active_video_seq.load(Ordering::Acquire),
            ));
        }
    }

    /// Gives the player once more to what is over in the engine, if the listener has just gone
    /// back and nobody has noticed the end yet. Belongs under the same player lock as the new
    /// position. In between, the end could take the step back away, or a pause could be lost.
    fn give_player_again(&self, player: &mut PlayerEngineState) -> Option<Again> {
        let engine = self.inner.audio.snapshot_metrics();
        let snap = &player.snapshot;
        // Some files hold more audio than they state, and a jump to the stated end is no step back.
        let end_ms = match snap.duration_ms {
            0 => engine.raw_position_ms,
            stated => stated.min(engine.raw_position_ms),
        };
        let goes_back = engine.status == PlaybackStatus::Stopped
            && snap.position_ms < end_ms
            && matches!(
                snap.status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            );
        if !goes_back {
            return None;
        }
        let synced = *self.inner.video_mode.read() == Some(CinemaVideoMode::SyncedNative);
        if let Some(video) = snap.current_video.clone().filter(|_| synced) {
            let start = CinemaStart::Reopen {
                session: self.inner.active_video_seq.load(Ordering::Acquire),
                repeat: false,
            };
            let turn = self.give_player_to_video(player, video, None, false, start)?;
            Some(Again::Video(turn))
        } else {
            let turn = Turn::Start(snap.current_track.clone()?, snap.position_ms);
            Some(Again::Song(self.give_player(player, turn, true, false)))
        }
    }

    fn finish_native_video(&self, id: &str, session: u64, epoch: u64) -> bool {
        let (repeat_video, sleep, frame) = {
            let mut state = self.inner.resume_persistence.lock();
            let mut player = self.inner.player.write();
            if self.current_sync_epoch() != epoch
                || *self.inner.video_mode.read() != Some(CinemaVideoMode::SyncedNative)
                || self.inner.audio_media_id.read().as_deref() != Some(id)
                || player
                    .snapshot
                    .current_video
                    .as_ref()
                    .is_none_or(|v| v.id != id)
                || !matches!(
                    player.snapshot.status,
                    PlaybackStatus::Playing | PlaybackStatus::Loading
                )
                || self
                    .inner
                    .active_video_seq
                    .compare_exchange(session, session + 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                return false;
            }
            self.clear_finished_video(&mut state, id);
            let sleep = self.take_end_of_track_sleep_timer();
            drop_silent_loop(
                &mut player,
                silent_from(&self.inner.audio.snapshot_metrics()),
            );
            let repeat_video = if !sleep && player.snapshot.ab_loop.is_some() {
                player.snapshot.current_video.clone()
            } else {
                None
            };
            self.inner.audio.stop();
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            *self.inner.audio_media_id.write() = None;
            self.stop_waveform_pipeline();
            player.set_status(PlaybackStatus::Stopped);
            player.snapshot.position_ms = player.snapshot.duration_ms;
            let mut frame = self.inner.audio.sync_clock();
            frame.media_id = id.to_owned();
            frame.media_pts_ms = player.snapshot.position_ms;
            frame.sync_epoch = self.current_sync_epoch();
            (repeat_video, sleep, frame)
        };
        self.emit_ws(WsEvent::VideoSync(frame));
        if sleep {
            self.inner.audio.set_sleep_fade_gain(1.0);
            self.emit_sleep_timer_fired();
            self.emit_ws(WsEvent::Toast {
                level: "info".to_string(),
                message: self.sleep_timer_message(true).to_owned(),
            });
        } else if let Some(video) = repeat_video {
            self.start_youtube_synced_audio(
                video,
                None,
                false,
                CinemaStart::Reopen {
                    session: session + 1,
                    repeat: true,
                },
            );
        }
        true
    }

    #[cfg(feature = "rustyoutube")]
    fn note_video_details(&self, details: &VideoDetails) {
        let mut state = self.inner.resume_persistence.lock();
        let video = &details.video;
        if details.is_live {
            state.live_video_ids.insert(video.id.clone());
            if let Err(err) = self.inner.db.delete_video_progress(&video.id) {
                tracing::warn!(error = %err, "failed to clear live video position");
            }
        } else {
            state.live_video_ids.remove(&video.id);
            let mut player = self.inner.player.write();
            if let Some(active) = &mut player.snapshot.current_video
                && active.id == video.id
                && active.duration_ms == 0
            {
                active.duration_ms = video.duration_ms;
            }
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
                    guard.cover_url = Some(track.thumbnail_url.clone()).filter(|s| !s.is_empty());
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
                    guard.album = Some("YouTube".to_string());
                    guard.cover_url = Some(video.thumbnail_url.clone()).filter(|s| !s.is_empty());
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
                    large_text: track
                        .album
                        .clone()
                        .or_else(|| Some("UltraFastYT Music".into())),
                    small_image: None,
                    small_text: Some(if snap.status == PlaybackStatus::Playing {
                        "Listening on UltraFastYT".into()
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
                    large_text: Some("YouTube Cinema".into()),
                    small_image: None,
                    small_text: Some(if snap.status == PlaybackStatus::Playing {
                        "Watching on UltraFastYT".into()
                    } else {
                        "Paused".into()
                    }),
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
                        AppAxis::Music => player
                            .snapshot
                            .current_track
                            .as_ref()
                            .map(|t| t.id.as_str()),
                        AppAxis::YouTube => player
                            .snapshot
                            .current_video
                            .as_ref()
                            .map(|v| v.id.as_str()),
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
        self.expect_sponsors_of(&id);
        let bg = self.clone();
        tokio::spawn(async move {
            if let Ok(segments) = bg.fetch_sponsorblock_internal(&id, axis).await {
                let mut sponsors = bg.inner.active_sponsors.write();
                if sponsors.media_id == id {
                    sponsors.segments = segments;
                }
            }
        });
    }

    /// What is known about sponsors so far belongs to other media, unless `id` is still on.
    fn expect_sponsors_of(&self, id: &str) {
        let mut sponsors = self.inner.active_sponsors.write();
        if sponsors.media_id != id {
            sponsors.media_id = id.to_owned();
            sponsors.segments.clear();
        }
        sponsors.skipped_uuids.clear();
    }

    fn filter_unplayable_tracks(&self, tracks: &mut Vec<Track>) {
        if self.innertube().is_premium() {
            return;
        }
        let unplayable = self.inner.unplayable_ids.read();
        if !unplayable.is_empty() {
            tracks.retain(|t| !unplayable.contains(&t.id));
        }
    }

    fn current_chart_track(&self) -> Option<String> {
        let player = self.inner.player.read();
        match player.snapshot.axis {
            AppAxis::Music => player
                .snapshot
                .current_track
                .as_ref()
                .map(|track| track.id.clone()),
            AppAxis::YouTube => player
                .snapshot
                .current_video
                .as_ref()
                .map(|video| video.id.clone()),
        }
    }

    fn automatic_chart_mode(&self, bundle: &LyricsBundle) -> bool {
        let config = self.inner.config.read();
        config.sheetsage.enabled
            && (matches!(config.stage.lyrics, LyricsDisplayMode::ChordChart)
                || matches!(config.stage.focus_lyrics, LyricsDisplayMode::ChordChart)
                || (config.sheetsage.auto_switch_no_lyrics
                    && (bundle.instrumental || !bundle_has_lyrics(bundle))))
    }

    fn maybe_enqueue_current_chart(&self, bundle: &LyricsBundle) {
        if self.automatic_chart_mode(bundle)
            && self.current_chart_track().as_deref() == Some(bundle.track_id.as_str())
        {
            self.ensure_chord_chart(&bundle.track_id, ChordChartRequest::Active, true);
        }
    }

    fn check_current_chart(&self, id: String, title: String, artist: String, duration_ms: u64) {
        if !self.inner.config.read().sheetsage.enabled {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let bg = self.clone();
        rt.spawn(async move {
            if bg.current_chart_track().as_deref() != Some(id.as_str()) {
                return;
            }
            let chart_mode = {
                let config = bg.inner.config.read();
                config.stage.lyrics == LyricsDisplayMode::ChordChart
                    || config.stage.focus_lyrics == LyricsDisplayMode::ChordChart
            };
            if chart_mode {
                bg.ensure_chord_chart(&id, ChordChartRequest::Active, true);
            } else {
                let _ = bg
                    .lyrics(id, Some(title), Some(artist), Some(duration_ms))
                    .await;
            }
        });
    }

    fn chord_cache_key(audio_id: &str) -> String {
        format!("chord-source/v1/{audio_id}")
    }

    fn cached_chord_chart(&self, audio_id: &str) -> Option<rytm_core::TrackChordChart> {
        let (version, json) = self
            .inner
            .db
            .get_chord_chart(&Self::chord_cache_key(audio_id))
            .ok()??;
        let mut chart = serde_json::from_str::<rytm_core::TrackChordChart>(&json).ok()?;
        if version != CHORD_CHART_VERSION || chart.version != CHORD_CHART_VERSION {
            return None;
        }
        chart.sanitize();
        Some(chart)
    }

    fn ensure_chord_chart(
        &self,
        id: &str,
        request: ChordChartRequest,
        transcribe: bool,
    ) -> Option<ChordChartUpdate> {
        let mut coordinator = self.inner.chord_charts.lock();
        if let Some(chart) = self.cached_chord_chart(&self.audio_id(id)) {
            return Some(ChordChartUpdate {
                track_id: id.into(),
                stage: ChordChartJobStage::Ready,
                message: None,
                chart: Some(chart),
            });
        }

        if transcribe {
            if let Some((_, queued_request)) = coordinator
                .pending
                .iter_mut()
                .find(|(track_id, _)| track_id == id)
            {
                *queued_request = (*queued_request).max(request);
            }
            if let Some((source, waiting_request)) = coordinator.waiting_for_audio.get_mut(id) {
                *waiting_request = (*waiting_request).max(request);
                if *source != self.audio_id(id) {
                    let priority = *waiting_request;
                    coordinator.waiting_for_audio.remove(id);
                    self.requeue_chord_job(&mut coordinator, id, priority);
                }
            }
            if let Some((reserved_id, priority)) = coordinator.reserved.as_mut()
                && reserved_id == id
            {
                *priority = (*priority).max(request);
            }
        }
        if let Some(update) = coordinator.jobs.get(id)
            && (!transcribe || update.stage != ChordChartJobStage::Failed)
        {
            let update = update.clone();
            if transcribe {
                self.dispatch_chord_worker(&mut coordinator);
            }
            return Some(update);
        }
        if !transcribe
            || !self.inner.config.read().sheetsage.enabled
            || self.inner.sidecars_shutting_down.load(Ordering::Acquire)
        {
            return coordinator.jobs.get(id).cloned();
        }
        if coordinator.jobs.len() >= 128 {
            coordinator
                .jobs
                .retain(|_, update| update.stage != ChordChartJobStage::Failed);
        }
        let update = ChordChartUpdate {
            track_id: id.into(),
            stage: ChordChartJobStage::Queued,
            message: None,
            chart: None,
        };
        coordinator.jobs.insert(id.into(), update.clone());
        self.emit_ws(WsEvent::ChordChartUpdated(update));
        self.queue_chord_job(&mut coordinator, id, request);
        self.dispatch_chord_worker(&mut coordinator);
        coordinator.jobs.get(id).cloned()
    }

    fn queue_chord_job(
        &self,
        coordinator: &mut ChordChartCoordinator,
        id: &str,
        request: ChordChartRequest,
    ) {
        coordinator.pending.push_back((id.into(), request));
        if coordinator.pending.len() > MAX_PENDING_CHORD_JOBS {
            let current = self.current_chart_track();
            let index = coordinator
                .pending
                .iter()
                .enumerate()
                .min_by_key(|(_, (id, request))| (Some(id) == current.as_ref(), *request))
                .map(|(index, _)| index)
                .expect("nonempty chord queue");
            let (evicted, _) = coordinator.pending.remove(index).unwrap();
            if let Some(update) = coordinator.jobs.get_mut(&evicted) {
                update.stage = ChordChartJobStage::Failed;
                update.message = Some("Chord transcription queue is full".into());
                self.emit_ws(WsEvent::ChordChartUpdated(update.clone()));
            }
        }
    }

    fn dispatch_chord_worker(&self, coordinator: &mut ChordChartCoordinator) {
        if coordinator.worker_running || coordinator.pending.is_empty() {
            return;
        }
        coordinator.worker_running = true;
        let bg = self.clone();
        let guard = ChordWorkerGuard(Some(self.clone()));
        tokio::spawn(async move { bg.run_chord_worker(guard).await });
    }

    async fn run_chord_worker(&self, mut guard: ChordWorkerGuard) {
        while let Some((id, request)) = self.next_chord_job(&mut guard) {
            let active = self.current_chart_track().as_deref() == Some(id.as_str());
            let next = self
                .inner
                .player
                .read()
                .peek_next()
                .is_some_and(|track| track.id == id);
            let eligible = active
                || next
                || (request == ChordChartRequest::Explicit
                    && self
                        .inner
                        .db
                        .list_history(MAX_PENDING_CHORD_JOBS)
                        .is_ok_and(|tracks| tracks.iter().any(|track| track.id == id)));
            let audio_id = self.audio_id(&id);
            let result = if eligible {
                self.run_chord_job(&id, &audio_id).await
            } else {
                Err("Track is no longer eligible for chord transcription".into())
            };
            self.finish_chord_job(&id, &audio_id, result);
        }
    }

    fn finish_chord_job(
        &self,
        id: &str,
        audio_id: &str,
        result: Result<Option<rytm_core::TrackChordChart>, String>,
    ) {
        let mut coordinator = self.inner.chord_charts.lock();
        let Some((_, request)) = coordinator.reserved.take() else {
            return;
        };
        if self.audio_id(id) != audio_id {
            self.requeue_chord_job(&mut coordinator, id, request);
            return;
        }
        let (stage, message, chart) = match result {
            Ok(Some(chart)) => (ChordChartJobStage::Ready, None, Some(chart)),
            Err(message) => (ChordChartJobStage::Failed, Some(message), None),
            Ok(None) => unreachable!("deferred jobs release their reservation"),
        };
        self.set_chord_stage(&mut coordinator, id, stage, message, chart);
    }

    fn next_chord_job(&self, guard: &mut ChordWorkerGuard) -> Option<(String, ChordChartRequest)> {
        let active = self.current_chart_track();
        let mut coordinator = self.inner.chord_charts.lock();
        let job = coordinator.reserve_next(active.as_deref());
        if job.is_none() {
            coordinator.worker_running = false;
            guard.0 = None;
        }
        job
    }

    fn set_chord_stage(
        &self,
        coordinator: &mut ChordChartCoordinator,
        id: &str,
        stage: ChordChartJobStage,
        message: Option<String>,
        chart: Option<rytm_core::TrackChordChart>,
    ) {
        let update = ChordChartUpdate {
            track_id: id.into(),
            stage,
            message,
            chart,
        };
        if stage == ChordChartJobStage::Ready {
            coordinator.jobs.remove(id);
        } else {
            coordinator.jobs.insert(id.into(), update.clone());
        }
        self.emit_ws(WsEvent::ChordChartUpdated(update));
    }

    fn resume_chart_after_audio(&self, audio_id: &str, committed: bool) {
        let mut coordinator = self.inner.chord_charts.lock();
        let waiters = coordinator.take_audio_waiters(audio_id);
        if waiters.is_empty() {
            return;
        }
        for (id, request) in waiters {
            if committed || self.audio_id(&id) != audio_id {
                self.requeue_chord_job(&mut coordinator, &id, request);
            } else if let Some(update) = coordinator.jobs.get_mut(&id) {
                update.stage = ChordChartJobStage::Failed;
                update.message = Some("Could not cache audio for transcription".into());
                self.emit_ws(WsEvent::ChordChartUpdated(update.clone()));
            }
        }
        self.dispatch_chord_worker(&mut coordinator);
    }

    fn requeue_chord_job(
        &self,
        coordinator: &mut ChordChartCoordinator,
        id: &str,
        request: ChordChartRequest,
    ) {
        if let Some(update) = coordinator.jobs.get_mut(id) {
            update.stage = ChordChartJobStage::Queued;
            self.emit_ws(WsEvent::ChordChartUpdated(update.clone()));
        }
        self.queue_chord_job(coordinator, id, request);
    }

    fn keep_chord_reservation(
        &self,
        id: &str,
        audio_id: &str,
        submit: bool,
    ) -> Result<bool, String> {
        let mut coordinator = self.inner.chord_charts.lock();
        let current = self.current_chart_track();
        if let Some((deferred, request)) = coordinator.yield_to_current(current.as_deref()) {
            self.requeue_chord_job(&mut coordinator, &deferred, request);
            return Ok(false);
        }
        let Some((_, request)) = coordinator.reserved.as_ref() else {
            return Ok(false);
        };
        if current.as_deref() != Some(id)
            && *request != ChordChartRequest::Explicit
            && !self
                .inner
                .player
                .read()
                .peek_next()
                .is_some_and(|track| track.id == id)
        {
            return Err("Track is no longer eligible for chord transcription".into());
        }
        if self.audio_id(id) != audio_id {
            let (_, request) = coordinator.reserved.take().unwrap();
            self.requeue_chord_job(&mut coordinator, id, request);
            return Ok(false);
        }
        if submit {
            let update = coordinator.jobs.get_mut(id).expect("reserved chord job");
            update.stage = ChordChartJobStage::Transcribing;
            self.emit_ws(WsEvent::ChordChartUpdated(update.clone()));
        }
        Ok(true)
    }

    async fn run_chord_job(
        &self,
        id: &str,
        audio_id: &str,
    ) -> Result<Option<rytm_core::TrackChordChart>, String> {
        let stop_epoch = self.inner.sheetsage.stop_epoch();
        let config = self.inner.config.read().sheetsage.clone();
        if !config.enabled || self.inner.sidecars_shutting_down.load(Ordering::Acquire) {
            return Err("SheetSage2 is disabled".into());
        }
        if let Some(chart) = self.cached_chord_chart(audio_id) {
            return Ok(Some(chart));
        }
        let cached_audio = || {
            let cached = self.inner.cache.read().get_cached_file(audio_id);
            cached.or_else(|| {
                id.starts_with("local:")
                    .then(|| self.resolve_local_audio_path_for_analysis(id))
                    .flatten()
                    .map(|path| (path, "application/octet-stream".into()))
            })
        };
        let Some((path, mime)) = cached_audio() else {
            if id.starts_with("local:") {
                return Err("Local audio file is unavailable".into());
            }
            {
                let mut coordinator = self.inner.chord_charts.lock();
                let update = ChordChartUpdate {
                    track_id: id.into(),
                    stage: ChordChartJobStage::CachingAudio,
                    message: None,
                    chart: None,
                };
                let (_, request) = coordinator.reserved.take().expect("reserved chord job");
                coordinator
                    .waiting_for_audio
                    .insert(id.into(), (audio_id.to_owned(), request));
                coordinator.jobs.insert(id.into(), update.clone());
                self.emit_ws(WsEvent::ChordChartUpdated(update));
            }
            if cached_audio().is_some() {
                self.resume_chart_after_audio(audio_id, true);
                return Ok(None);
            }
            let lookup = ChordAudioLookup {
                backend: self.clone(),
                audio_id: audio_id.to_owned(),
            };
            let id = id.to_owned();
            tokio::spawn(async move {
                lookup
                    .backend
                    .resolve_and_cache_audio(&id, &lookup.audio_id)
                    .await;
            });
            return Ok(None);
        };

        if !self.keep_chord_reservation(id, audio_id, false)? {
            return Ok(None);
        }
        self.set_chord_stage(
            &mut self.inner.chord_charts.lock(),
            id,
            ChordChartJobStage::StartingEngine,
            None,
            None,
        );
        let validate = || -> Result<(), String> {
            let current = self.inner.config.read();
            let latest = &current.sheetsage;
            if !latest.enabled || self.inner.sidecars_shutting_down.load(Ordering::Acquire) {
                return Err("SheetSage2 is disabled".into());
            }
            if latest.endpoint != config.endpoint
                || latest.threads != config.threads
                || (config.auto_start && !latest.auto_start)
                || self.inner.sheetsage.stop_epoch() != stop_epoch
            {
                return Err("SheetSage2 was stopped or reconfigured".into());
            }
            Ok(())
        };
        let status = self.inner.sheetsage.status(&config).await;
        if !status.running {
            validate()?;
            if !self.keep_chord_reservation(id, audio_id, false)? {
                return Ok(None);
            }
            if !config.auto_start {
                return Err("SheetSage2 is not running".into());
            }
            self.inner
                .sheetsage
                .start_at_epoch(&config, stop_epoch, validate)
                .await?;
        }
        validate()?;
        if !self.keep_chord_reservation(id, audio_id, false)? {
            return Ok(None);
        }
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|err| err.to_string())?;
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        (&mut file)
            .take(MAX_OFFLINE_CACHE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|err| err.to_string())?;
        if bytes.is_empty() || bytes.len() > MAX_OFFLINE_CACHE_BYTES {
            return Err("Audio exceeds the SheetSage2 transcription limit or is empty".into());
        }
        validate()?;
        if !self.keep_chord_reservation(id, audio_id, false)? {
            return Ok(None);
        }
        let Some(chart) = self
            .inner
            .sheetsage
            .transcribe_checked(&config, bytes, &mime, validate, || {
                self.keep_chord_reservation(id, audio_id, true)
            })
            .await?
        else {
            return Ok(None);
        };
        let json = serde_json::to_string(&chart).map_err(|err| err.to_string())?;
        self.inner
            .db
            .upsert_chord_chart(&Self::chord_cache_key(audio_id), CHORD_CHART_VERSION, &json)
            .map_err(|err| err.to_string())?;
        Ok(Some(chart))
    }

    async fn resolve_and_cache_audio(&self, id: &str, audio_id: &str) {
        if id.starts_with("local:")
            || self.inner.config.read().cache_max_mb == 0
            || self.inner.cache.read().get_cached_file(audio_id).is_some()
            || self.inner.in_flight_cache_ids.lock().contains(audio_id)
        {
            return;
        }
        if let Ok(stream) = self.ask_audio(audio_id).await {
            let duration_ms = if stream.is_hls {
                let player = self.inner.player.read();
                let snapshot = &player.snapshot;
                snapshot
                    .current_video
                    .as_ref()
                    .filter(|video| video.id == id)
                    .map(|video| video.duration_ms)
                    .or_else(|| {
                        snapshot
                            .current_track
                            .iter()
                            .chain(&snapshot.queue.items)
                            .find(|track| track.id == id)
                            .map(|track| track.duration_ms)
                    })
                    .unwrap_or_default()
            } else {
                0
            };
            self.spawn_offline_cache_population(audio_id.to_owned(), &stream, duration_ms);
        }
    }

    fn spawn_audio_cache_lookup(&self, id: String) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let bg = self.clone();
            rt.spawn(async move {
                bg.resolve_and_cache_audio(&id, &bg.audio_id(&id)).await;
            });
        }
    }

    pub(super) fn clear_next_track_prefetch_if(&self, track_id: &str) {
        let mut last = self.inner.last_prefetched_next_id.lock();
        if last.as_deref() == Some(track_id) {
            *last = None;
        }
    }

    pub(super) fn claim_next_track_prefetch(&self) -> Option<(String, String)> {
        if !self.should_use_native_audio() || self.inner.video_mode.read().is_some() {
            return None;
        }
        let (current_id, next) = {
            let player = self.inner.player.read();
            let snap = &player.snapshot;
            if !matches!(
                snap.status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            ) {
                return None;
            }
            let current_id = snap.current_track.as_ref()?.id.clone();
            (current_id, player.peek_next())
        };
        let Some(next) = next else {
            *self.inner.last_prefetched_next_id.lock() = None;
            return None;
        };
        if next.id.is_empty()
            || next.id == current_id
            || next.source == MediaSource::Local
            || next.id.starts_with("local:")
        {
            if next.id != current_id {
                *self.inner.last_prefetched_next_id.lock() = None;
            }
            return None;
        }
        let resolve_id = self.audio_id(&next.id);
        if next.is_cached
            || resolve_id.starts_with("local:")
            || self
                .inner
                .cache
                .read()
                .get_cached_file(&resolve_id)
                .is_some()
        {
            *self.inner.last_prefetched_next_id.lock() = None;
            return None;
        }
        let mut last = self.inner.last_prefetched_next_id.lock();
        if last.as_deref() == Some(next.id.as_str()) {
            return None;
        }
        *last = Some(next.id.clone());
        Some((next.id, resolve_id))
    }

    pub(super) fn maybe_prefetch_next_track_stream(&self) {
        #[cfg(test)]
        if self.inner.fake_youtube.lock().is_some() {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Some((track_id, resolve_id)) = self.claim_next_track_prefetch() else {
            return;
        };
        let bg = self.clone();
        rt.spawn(async move {
            let innertube = bg.innertube();
            if innertube.resolver.resolve_audio(&resolve_id).await.is_err() {
                bg.clear_next_track_prefetch_if(&track_id);
            }
        });
    }

    fn schedule_next_analysis(&self) {
        let generation = self
            .inner
            .next_analysis_generation
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // Lyrics and analysis would go out to real services for made-up songs.
        #[cfg(test)]
        if self.inner.fake_youtube.lock().is_some() {
            return;
        }
        let bg = self.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            if bg.inner.next_analysis_generation.load(Ordering::Acquire) != generation {
                return;
            }
            let next = bg.inner.player.read().peek_next();
            let Some(next) = next else { return };
            if Some(next.id.as_str()) == bg.current_chart_track().as_deref() {
                return;
            }
            bg.spawn_prefetch_waveform(&next.id, next.duration_ms);
            if next.source != MediaSource::Local {
                bg.spawn_audio_cache_lookup(next.id.clone());
            }
            let Ok(bundle) = bg
                .lyrics(
                    next.id.clone(),
                    Some(next.title),
                    Some(next.artist),
                    Some(next.duration_ms),
                )
                .await
            else {
                return;
            };
            let prefetch_chart = {
                let config = bg.inner.config.read();
                config.sheetsage.enabled
                    && config.sheetsage.prefetch_next
                    && (bundle.instrumental
                        || !bundle_has_lyrics(&bundle)
                        || config.stage.lyrics == LyricsDisplayMode::ChordChart
                        || config.stage.focus_lyrics == LyricsDisplayMode::ChordChart)
            };
            if prefetch_chart
                && bg
                    .inner
                    .player
                    .read()
                    .peek_next()
                    .is_some_and(|track| track.id == next.id)
            {
                bg.ensure_chord_chart(&next.id, ChordChartRequest::Prefetch, true);
            }
        });
    }

    fn spawn_prefetch_waveform(&self, id: &str, duration_ms: u64) {
        if self
            .inner
            .db
            .get_waveform(id)
            .ok()
            .flatten()
            .is_some_and(|row| row.version == WAVEFORM_VERSION)
        {
            return;
        }
        let Some(path) = self.resolve_local_audio_path_for_analysis(id) else {
            return;
        };
        if !self.inner.prefetch_waveforms.lock().insert(id.to_owned()) {
            return;
        }
        let bg = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                rytm_audio::waveform::analyze_file(&path, duration_ms, &AtomicBool::new(false))
            })
            .await;
            if let Ok(Ok(mut analysis)) = result {
                analysis.waveform.sanitize();
                if analysis.waveform.is_complete
                    && !analysis.waveform.peaks.is_empty()
                    && let Ok(json) = serde_json::to_string(&analysis.waveform)
                {
                    let vocal = encode_vocal_envelope(&analysis.vocal_envelope);
                    let _ =
                        bg.inner
                            .db
                            .upsert_waveform(&id, WAVEFORM_VERSION, &json, vocal.as_deref());
                }
            }
            bg.inner.prefetch_waveforms.lock().remove(&id);
        });
    }

    fn spawn_offline_cache_population(
        &self,
        track_id: String,
        stream: &ResolvedStream,
        duration_ms: u64,
    ) {
        if stream.is_hls && !(1..=1_200_000).contains(&duration_ms) {
            return;
        }
        if stream.url.trim().is_empty() || track_id.starts_with("local:") {
            return;
        }
        let cache_mb = self.inner.config.read().cache_max_mb;
        if cache_mb == 0 || self.inner.cache.read().get_cached_file(&track_id).is_some() {
            return;
        }
        let cache_budget = cache_mb.saturating_mul(1024 * 1024);
        let byte_limit = (cache_budget / 2)
            .clamp(64 * 1024 * 1024, MAX_OFFLINE_CACHE_BYTES as u64)
            .min(cache_budget) as usize;
        if !stream.is_hls
            && stream
                .content_length
                .is_some_and(|len| len == 0 || len > byte_limit as u64)
        {
            return;
        }
        {
            let mut in_flight = self.inner.in_flight_cache_ids.lock();
            if !in_flight.insert(track_id.clone()) {
                return;
            }
        }

        let bg = self.clone();
        let url = stream.url.clone();
        let user_agent = stream.user_agent.clone();
        let is_hls = stream.is_hls;
        let mime_type = if stream.mime_type.trim().is_empty() {
            "audio/mp4".to_string()
        } else {
            stream.mime_type.clone()
        };
        let expected_total_len = stream.content_length.filter(|&len| len > 0);
        tokio::spawn(async move {
            struct InFlightGuard {
                backend: LiveBackend,
                id: String,
            }
            impl Drop for InFlightGuard {
                fn drop(&mut self) {
                    self.backend
                        .inner
                        .in_flight_cache_ids
                        .lock()
                        .remove(&self.id);
                    let committed = self
                        .backend
                        .inner
                        .cache
                        .read()
                        .get_cached_file(&self.id)
                        .is_some();
                    self.backend.resume_chart_after_audio(&self.id, committed);
                }
            }
            let _guard = InFlightGuard {
                backend: bg.clone(),
                id: track_id.clone(),
            };
            if is_hls {
                if let Err(err) = bg
                    .cache_hls_audio(&track_id, &url, user_agent.as_deref(), byte_limit)
                    .await
                {
                    tracing::debug!(track_id = %track_id, error = %err, "HLS offline cache skipped");
                }
                return;
            }

            const CACHE_RANGE_CHUNK_BYTES: u64 = 1024 * 1024;
            let mut part = match bg
                .inner
                .cache
                .read()
                .begin_streaming_part(&track_id, &mime_type)
            {
                Ok(part) => part,
                Err(err) => {
                    tracing::debug!(track_id = %track_id, error = %err, "failed to open streaming cache part");
                    return;
                }
            };

            let mut total_written = 0usize;
            if let Some(expected_total) = expected_total_len {
                let mut offset = 0u64;
                while offset < expected_total {
                    let end = offset
                        .saturating_add(CACHE_RANGE_CHUNK_BYTES - 1)
                        .min(expected_total - 1);
                    let mut request = bg
                        .inner
                        .http
                        .get(&url)
                        .header(reqwest::header::ACCEPT_ENCODING, "identity")
                        .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
                        .timeout(Duration::from_secs(60));
                    if let Some(ref ua) = user_agent {
                        request = request.header(reqwest::header::USER_AGENT, ua);
                    }
                    let mut resp = match request.send().await {
                        Ok(r) if r.status().is_success() => r,
                        Ok(r) => {
                            tracing::debug!(track_id = %track_id, status = %r.status(), "offline cache range fetch non-success");
                            return;
                        }
                        Err(err) => {
                            tracing::debug!(track_id = %track_id, error = %err, "offline cache range fetch failed");
                            return;
                        }
                    };
                    let content_range = resp
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok());
                    let Some(expected_slice) = validate_ranged_cache_response(
                        resp.status(),
                        offset,
                        expected_total,
                        content_range,
                    ) else {
                        tracing::debug!(
                            track_id = %track_id,
                            status = %resp.status(),
                            offset,
                            expected_total,
                            ?content_range,
                            "offline cache aborting due to mismatched range response"
                        );
                        return;
                    };
                    let mut chunk_written = 0u64;
                    while let Some(bytes) = match resp.chunk().await {
                        Ok(chunk) => chunk,
                        Err(err) => {
                            tracing::debug!(track_id = %track_id, error = %err, "offline cache range body failed");
                            return;
                        }
                    } {
                        if total_written.saturating_add(bytes.len()) > byte_limit {
                            tracing::debug!(track_id = %track_id, "offline cache skipped: exceeds byte limit");
                            return;
                        }
                        if let Err(err) = part.write_chunk(&bytes) {
                            tracing::debug!(track_id = %track_id, error = %err, "offline cache part write failed");
                            return;
                        }
                        total_written += bytes.len();
                        chunk_written += bytes.len() as u64;
                    }
                    if let Some(expected_len) = expected_slice {
                        if chunk_written != expected_len || chunk_written == 0 {
                            tracing::debug!(
                                track_id = %track_id,
                                chunk_written,
                                expected_len,
                                "offline cache aborting truncated or empty 206 chunk"
                            );
                            return;
                        }
                        offset += chunk_written;
                    } else {
                        if chunk_written != expected_total {
                            tracing::debug!(
                                track_id = %track_id,
                                chunk_written,
                                expected_total,
                                "offline cache aborting incomplete full-body response"
                            );
                            return;
                        }
                        break;
                    }
                }
                if total_written as u64 != expected_total {
                    tracing::debug!(
                        track_id = %track_id,
                        total_written,
                        expected_total,
                        "offline cache aborting mismatched final byte count"
                    );
                    return;
                }
            } else {
                let mut request = bg
                    .inner
                    .http
                    .get(&url)
                    .header(reqwest::header::ACCEPT_ENCODING, "identity")
                    .timeout(Duration::from_secs(60));
                if let Some(ref ua) = user_agent {
                    request = request.header(reqwest::header::USER_AGENT, ua);
                }
                let mut resp = match request.send().await {
                    Ok(r) if r.status().is_success() => r,
                    Ok(r) => {
                        tracing::debug!(track_id = %track_id, status = %r.status(), "offline cache fetch non-success");
                        return;
                    }
                    Err(err) => {
                        tracing::debug!(track_id = %track_id, error = %err, "offline cache fetch failed");
                        return;
                    }
                };
                let content_range = resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok());
                let Some(expected_range_total) =
                    validate_unranged_cache_response(resp.status(), content_range)
                else {
                    tracing::debug!(
                        track_id = %track_id,
                        status = %resp.status(),
                        ?content_range,
                        "offline cache aborting unexpected unranged status or partial 206 slice"
                    );
                    return;
                };
                let expected_cl = resp.content_length();
                if let Some(total) = expected_range_total
                    && expected_cl.is_some_and(|cl| cl != total)
                {
                    tracing::debug!(
                        track_id = %track_id,
                        total,
                        expected_cl,
                        "offline cache aborting 206 total vs content-length mismatch"
                    );
                    return;
                }
                while let Some(bytes) = match resp.chunk().await {
                    Ok(chunk) => chunk,
                    Err(err) => {
                        tracing::debug!(track_id = %track_id, error = %err, "offline cache body read failed");
                        return;
                    }
                } {
                    if total_written.saturating_add(bytes.len()) > byte_limit {
                        tracing::debug!(track_id = %track_id, "offline cache skipped: exceeds byte limit");
                        return;
                    }
                    if let Err(err) = part.write_chunk(&bytes) {
                        tracing::debug!(track_id = %track_id, error = %err, "offline cache part write failed");
                        return;
                    }
                    total_written += bytes.len();
                }
                if expected_range_total.is_some_and(|total| total_written as u64 != total)
                    || expected_cl.is_some_and(|cl| total_written as u64 != cl)
                {
                    tracing::debug!(
                        track_id = %track_id,
                        total_written,
                        expected_cl,
                        expected_range_total,
                        "offline cache aborting content-length or total mismatch"
                    );
                    return;
                }
            }

            if total_written == 0 {
                return;
            }
            if let Err(err) = part.finish() {
                tracing::debug!(track_id = %track_id, error = %err, "failed to commit offline cache entry");
            } else {
                bg.on_audio_cache_committed(track_id.clone());
                bg.maybe_enrich_cached_lyrics_with_vocal_map(track_id.clone());
            }
        });
    }

    async fn cache_hls_audio(
        &self,
        id: &str,
        url: &str,
        user_agent: Option<&str>,
        byte_limit: usize,
    ) -> Result<(), String> {
        const MAX_HLS_DURATION_MS: u64 = 7_200_000;
        let duration_ms = {
            let player = self.inner.player.read();
            let snapshot = &player.snapshot;
            snapshot
                .current_track
                .iter()
                .chain(snapshot.queue.items.iter())
                .find(|track| track.id == id)
                .map(|track| track.duration_ms)
                .or_else(|| {
                    snapshot
                        .current_video
                        .as_ref()
                        .filter(|video| video.id == id)
                        .map(|video| video.duration_ms)
                })
                .unwrap_or_default()
        };
        if duration_ms > MAX_HLS_DURATION_MS {
            return Err("HLS audio exceeds the two-hour limit".into());
        }
        let url = reqwest::Url::parse(url).map_err(|err| err.to_string())?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("Invalid HLS audio URL".into());
        }
        let host = url
            .host_str()
            .ok_or("HLS audio URL has no host")?
            .trim_matches(['[', ']']);
        let port = url
            .port_or_known_default()
            .ok_or("HLS audio URL has no port")?;
        let addresses = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| err.to_string())?;
        let mut addresses = addresses.peekable();
        if addresses.peek().is_none()
            || !addresses.all(|address| rytm_core::is_global_public_ip(address.ip()))
        {
            return Err("HLS audio host must resolve to public IP addresses".into());
        }

        let ffmpeg = rytm_services::sheetsage::discover_ffmpeg().ok_or("ffmpeg is unavailable")?;
        struct TempAudio(PathBuf);
        impl Drop for TempAudio {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let output = TempAudio(
            self.inner
                .data_dir
                .join("cache")
                .join("audio")
                .join(format!("hls-{}.part", uuid::Uuid::new_v4())),
        );
        let mut cmd = tokio::process::Command::new(ffmpeg);
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "http,https,tcp,tls,crypto",
        ]);
        if let Some(user_agent) = user_agent {
            cmd.args(["-user_agent", user_agent]);
        }
        cmd.args([
            "-i",
            url.as_str(),
            "-vn",
            "-sn",
            "-dn",
            "-t",
            "7200",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
            "-fs",
            &byte_limit.to_string(),
        ])
        .arg(&output.0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("all_proxy")
        .env_remove("ALL_PROXY");
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|err| err.to_string())?;
        let status = match tokio::time::timeout(Duration::from_secs(180), child.wait()).await {
            Ok(status) => status.map_err(|err| err.to_string())?,
            Err(_) => {
                let _ = child.kill().await;
                return Err("HLS audio caching timed out".into());
            }
        };
        if !status.success() {
            return Err(format!("ffmpeg exited with {status}"));
        }
        let len = tokio::fs::metadata(&output.0)
            .await
            .map_err(|err| err.to_string())?
            .len();
        if len == 0 || len >= byte_limit.saturating_sub(65_536) as u64 {
            return Err("HLS audio output is empty or reached the cache limit".into());
        }
        use tokio::io::AsyncReadExt;
        let mut input = tokio::fs::File::open(&output.0)
            .await
            .map_err(|err| err.to_string())?;
        let mut part = self
            .inner
            .cache
            .read()
            .begin_streaming_part(id, "audio/mp4")
            .map_err(|err| err.to_string())?;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = input
                .read(&mut buffer)
                .await
                .map_err(|err| err.to_string())?;
            if read == 0 {
                break;
            }
            part.write_chunk(&buffer[..read])
                .map_err(|err| err.to_string())?;
        }
        part.finish().map_err(|err| err.to_string())?;
        self.on_audio_cache_committed(id.to_owned());
        self.maybe_enrich_cached_lyrics_with_vocal_map(id.to_owned());
        Ok(())
    }

    fn install_waveform_callback(&self) {
        let weak_inner = Arc::downgrade(&self.inner);
        self.inner
            .audio
            .set_waveform_callback(Some(Arc::new(move |snap| {
                if let Some(inner) = weak_inner.upgrade() {
                    Self::handle_live_waveform_snapshot(&inner, snap);
                }
            })));
    }

    fn handle_live_waveform_snapshot(inner: &LiveInner, mut snap: LiveWaveformSnapshot) {
        let update = {
            let mut wf = inner.waveform.lock();
            if snap.capture_epoch == 0 || snap.capture_epoch <= wf.stale_capture_epoch_max {
                return;
            }
            let Some(track_id) = wf.active_track_id.clone() else {
                return;
            };
            if let Some(ref snap_tid) = snap.track_id
                && snap_tid.as_str() != track_id.as_str()
            {
                return;
            }
            if !rytm_core::is_valid_waveform_track_id(&track_id) {
                return;
            }
            wf.last_capture_epoch = wf.last_capture_epoch.max(snap.capture_epoch);

            // Rule R6: once a complete map is installed for the active track, never overwrite it
            // with an incomplete live snapshot.
            if !snap.map.is_complete
                && (wf.complete_for_track.as_deref() == Some(track_id.as_str())
                    || wf
                        .latest
                        .as_ref()
                        .is_some_and(|u| u.track_id == track_id && u.map.is_complete))
            {
                return;
            }

            let rev = wf.advance_live_revision(snap.revision);
            snap.map.revision = rev;
            let mut update = WaveformUpdate {
                track_id,
                playback_epoch: wf.active_epoch.clone(),
                map: snap.map,
            };
            update.sanitize_for_wire();
            wf.latest = Some(update.clone());
            wf.lyric_hooks.apply(&mut update.map);
            update
        };

        if let Some(hub) = inner.ws_hub.get().and_then(Weak::upgrade) {
            hub.ws.send(WsEvent::WaveformUpdated(update));
        }
    }

    fn stop_waveform_pipeline(&self) {
        self.inner.audio.set_active_waveform_track_id(None);
        let mut wf = self.inner.waveform.lock();
        if let Some(cancel) = wf.active_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        wf.stale_capture_epoch_max = wf.stale_capture_epoch_max.max(wf.last_capture_epoch);
        wf.active_track_id = None;
        wf.active_epoch = None;
        wf.complete_for_track = None;
        wf.in_flight_track_id = None;
        wf.latest = None;
        wf.lyric_hooks = LyricHooks::default();
        wf.last_emitted_revision = 0;
    }

    fn try_serve_cached_waveform(&self, track_id: &str, playback_epoch: &str) -> bool {
        let Ok(Some(row)) = self.inner.db.get_waveform(track_id) else {
            return false;
        };
        if row.version != WAVEFORM_VERSION {
            return false;
        }
        let Ok(mut map) = serde_json::from_str::<TrackWaveformMap>(&row.map_json) else {
            return false;
        };
        map.sanitize();
        if !map.is_complete {
            return false;
        }

        let vocal_env = row.vocal_json.as_deref().and_then(decode_vocal_envelope);
        let applied_update = {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() == Some(track_id)
                && wf.active_epoch.as_deref() == Some(playback_epoch)
            {
                map.revision = wf.next_revision();
                let mut update = WaveformUpdate {
                    track_id: track_id.to_string(),
                    playback_epoch: Some(playback_epoch.to_string()),
                    map,
                };
                update.sanitize_for_wire();
                wf.latest = Some(update.clone());
                wf.lyric_hooks.apply(&mut update.map);
                wf.complete_for_track = Some(track_id.to_string());
                if let Some(ref env) = vocal_env {
                    wf.cached_vocal = Some((track_id.to_string(), env.clone()));
                }
                Some(update)
            } else {
                None
            }
        };
        let Some(update) = applied_update else {
            return false;
        };

        self.emit_ws(WsEvent::WaveformUpdated(update));
        if let Some(env) = vocal_env {
            self.enrich_cached_lyrics_with_envelope(track_id, &env);
        }
        true
    }

    fn commit_single_pass_analysis(
        &self,
        track_id: &str,
        playback_epoch: &str,
        cancel: &AtomicBool,
        mut analysis: rytm_audio::waveform::TrackAnalysis,
    ) {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        analysis.waveform.sanitize();
        if analysis.waveform.peaks.is_empty() {
            return;
        }
        let is_complete = analysis.waveform.is_complete;

        let committed_update = {
            let mut wf = self.inner.waveform.lock();
            if cancel.load(Ordering::Relaxed)
                || wf.active_track_id.as_deref() != Some(track_id)
                || wf.active_epoch.as_deref() != Some(playback_epoch)
            {
                None
            } else {
                analysis.waveform.revision = wf.next_revision();
                let mut update = WaveformUpdate {
                    track_id: track_id.to_string(),
                    playback_epoch: Some(playback_epoch.to_string()),
                    map: analysis.waveform,
                };
                update.sanitize_for_wire();
                wf.latest = Some(update.clone());
                if is_complete {
                    wf.complete_for_track = Some(track_id.to_string());
                }
                wf.cached_vocal = Some((track_id.to_string(), analysis.vocal_envelope.clone()));
                Some((update, wf.lyric_hooks.clone()))
            }
        };

        let Some((mut update, hooks)) = committed_update else {
            return;
        };

        if is_complete && let Ok(map_json) = serde_json::to_string(&update.map) {
            let vocal_json = encode_vocal_envelope(&analysis.vocal_envelope);
            if let Err(err) = self.inner.db.upsert_waveform(
                track_id,
                WAVEFORM_VERSION,
                &map_json,
                vocal_json.as_deref(),
            ) {
                tracing::debug!(track_id = %track_id, error = %err, "failed to persist waveform cache");
            }
        }

        hooks.apply(&mut update.map);
        self.emit_ws(WsEvent::WaveformUpdated(update));
        self.enrich_cached_lyrics_with_envelope(track_id, &analysis.vocal_envelope);
    }

    fn spawn_single_pass_analysis(
        &self,
        track_id: String,
        playback_epoch: String,
        duration_hint_ms: u64,
        path: PathBuf,
    ) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() != Some(track_id.as_str())
                || wf.active_epoch.as_deref() != Some(playback_epoch.as_str())
                || wf.complete_for_track.as_deref() == Some(track_id.as_str())
            {
                return;
            }
            if let Some(prev_cancel) = wf.active_cancel.take() {
                prev_cancel.store(true, Ordering::Relaxed);
            }
            wf.active_cancel = Some(Arc::clone(&cancel));
            wf.in_flight_track_id = Some(track_id.clone());
        }

        let bg = self.clone();
        rt.spawn(async move {
            struct AnalysisGuard {
                inner: Arc<LiveInner>,
                cancel: Arc<AtomicBool>,
            }
            impl Drop for AnalysisGuard {
                fn drop(&mut self) {
                    let mut wf = self.inner.waveform.lock();
                    if wf
                        .active_cancel
                        .as_ref()
                        .is_some_and(|c| Arc::ptr_eq(c, &self.cancel))
                    {
                        wf.active_cancel = None;
                        wf.in_flight_track_id = None;
                    }
                }
            }
            let _guard = AnalysisGuard {
                inner: Arc::clone(&bg.inner),
                cancel: Arc::clone(&cancel),
            };

            let cancel_worker = Arc::clone(&cancel);
            let res = tokio::task::spawn_blocking(move || {
                rytm_audio::waveform::analyze_file(&path, duration_hint_ms, &cancel_worker)
            })
            .await;

            if cancel.load(Ordering::Relaxed) {
                return;
            }

            let analysis = match res {
                Ok(Ok(analysis)) => analysis,
                Ok(Err(err)) => {
                    tracing::debug!(track_id = %track_id, error = %err, "single-pass waveform analysis skipped");
                    return;
                }
                Err(err) => {
                    tracing::debug!(track_id = %track_id, error = %err, "single-pass waveform analysis task panicked");
                    return;
                }
            };

            bg.commit_single_pass_analysis(&track_id, &playback_epoch, &cancel, analysis);
        });
    }

    fn start_waveform_pipeline(
        &self,
        track_id: &str,
        duration_hint_ms: u64,
        explicit_path: Option<PathBuf>,
        capture_mode: WaveformCaptureMode,
    ) {
        if !rytm_core::is_valid_waveform_track_id(track_id) {
            self.stop_waveform_pipeline();
            return;
        }

        self.inner
            .audio
            .set_active_waveform_track_id(Some(track_id.to_string()));
        let seq = self.inner.waveform_epoch_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let playback_epoch = format!("epoch-{seq}");
        {
            let mut wf = self.inner.waveform.lock();
            if let Some(cancel) = wf.active_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            match capture_mode {
                WaveformCaptureMode::Fresh => {
                    wf.stale_capture_epoch_max =
                        wf.stale_capture_epoch_max.max(wf.last_capture_epoch);
                }
                WaveformCaptureMode::Promoted(promoted_epoch) => {
                    if let Some(epoch) = promoted_epoch {
                        wf.stale_capture_epoch_max =
                            wf.stale_capture_epoch_max.max(epoch.saturating_sub(1));
                        wf.last_capture_epoch = wf.last_capture_epoch.max(epoch);
                    }
                }
                WaveformCaptureMode::Same => {}
            }
            if wf.active_track_id.as_deref() != Some(track_id) {
                wf.last_emitted_revision = 0;
            }
            wf.active_track_id = Some(track_id.to_string());
            wf.active_epoch = Some(playback_epoch.clone());
            wf.complete_for_track = None;
            wf.in_flight_track_id = None;
            wf.latest = None;
            wf.lyric_generation = wf.lyric_generation.wrapping_add(1);
            wf.lyric_hooks = LyricHooks::default();
            if wf
                .cached_vocal
                .as_ref()
                .is_some_and(|(id, _)| id != track_id)
            {
                wf.cached_vocal = None;
            }
        }

        self.refresh_lyric_hooks(track_id);
        if self.try_serve_cached_waveform(track_id, &playback_epoch) {
            return;
        }

        if matches!(capture_mode, WaveformCaptureMode::Promoted(_))
            && let Some(live_snap) = self.inner.audio.live_waveform_snapshot()
            && !live_snap.map.peaks.is_empty()
        {
            Self::handle_live_waveform_snapshot(&self.inner, live_snap);
        }

        let analysis_path = explicit_path
            .filter(|p| p.is_file())
            .or_else(|| self.resolve_local_audio_path_for_analysis(track_id));
        if let Some(path) = analysis_path {
            self.spawn_single_pass_analysis(
                track_id.to_string(),
                playback_epoch,
                duration_hint_ms,
                path,
            );
        }
    }

    fn on_audio_cache_committed(&self, track_id: String) {
        if !rytm_core::is_valid_waveform_track_id(&track_id) {
            return;
        }
        self.resume_chart_after_audio(&track_id, true);
        let next = self.inner.player.read().peek_next();
        if let Some(next) = next.filter(|next| next.id == track_id) {
            self.spawn_prefetch_waveform(&track_id, next.duration_ms);
        }
        let Some(path) = self.resolve_local_audio_path_for_analysis(&track_id) else {
            return;
        };
        let existing_epoch = {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() != Some(track_id.as_str())
                || wf.complete_for_track.as_deref() == Some(track_id.as_str())
                || wf.in_flight_track_id.as_deref() == Some(track_id.as_str())
            {
                return;
            }
            if wf.active_epoch.is_none() {
                let seq = self.inner.waveform_epoch_seq.fetch_add(1, Ordering::AcqRel) + 1;
                wf.active_epoch = Some(format!("epoch-{seq}"));
            }
            wf.active_epoch.clone()
        };
        let Some(playback_epoch) = existing_epoch else {
            return;
        };
        if self.try_serve_cached_waveform(&track_id, &playback_epoch) {
            return;
        }
        let duration_hint_ms = self
            .inner
            .player
            .read()
            .snapshot
            .current_track
            .as_ref()
            .filter(|t| t.id == track_id)
            .map_or(0, |t| t.duration_ms);
        self.spawn_single_pass_analysis(track_id, playback_epoch, duration_hint_ms, path);
    }

    fn lyric_hooks(&self, id: &str) -> LyricHooks {
        let Some(bundle) = self.cached_lyrics(id) else {
            return LyricHooks::default();
        };
        let offset = self
            .inner
            .db
            .get_lyrics_offset(id)
            .ok()
            .flatten()
            .unwrap_or_default();
        LyricHooks::from_lyrics(&bundle, offset)
    }

    fn refresh_lyric_hooks(&self, id: &str) {
        let generation = {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() != Some(id) {
                return;
            }
            wf.lyric_generation = wf.lyric_generation.wrapping_add(1);
            wf.lyric_generation
        };
        let hooks = self.lyric_hooks(id);
        let update = {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() != Some(id)
                || wf.lyric_generation != generation
                || wf.lyric_hooks == hooks
            {
                return;
            }
            let before = wf.presented();
            wf.lyric_hooks = hooks;
            let Some(mut next) = wf.presented() else {
                return;
            };
            if before.as_ref() == Some(&next) {
                return;
            }
            let revision = wf.next_revision();
            if let Some(raw) = &mut wf.latest {
                raw.map.revision = revision;
            }
            next.map.revision = revision;
            next
        };
        self.emit_ws(WsEvent::WaveformUpdated(update));
    }

    async fn fetch_and_cache_lyrics(
        &self,
        id: String,
        title: Option<String>,
        artist: Option<String>,
        duration_ms: Option<u64>,
        allow_instrumental: bool,
    ) -> LyricsBundle {
        let fallback = {
            let player = self.inner.player.read();
            let snapshot = &player.snapshot;
            snapshot
                .current_track
                .iter()
                .chain(&snapshot.queue.items)
                .find(|track| track.id == id)
                .cloned()
        };
        let video = self
            .inner
            .player
            .read()
            .snapshot
            .current_video
            .clone()
            .filter(|video| video.id == id);
        let (title, artist, duration_ms) = match video {
            Some(video) => (
                title.or(Some(video.title)),
                artist.or(Some(video.channel)),
                duration_ms.or(Some(video.duration_ms)),
            ),
            None => (title, artist, duration_ms),
        };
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

        let app_locale = self.resolved_locale().code();
        let innertube = self.innertube();
        let mut bundle = resolve_lyrics_cascade(
            &self.inner.lyrics,
            Some(innertube.as_ref()),
            &id,
            &title,
            &artist,
            duration_ms,
            app_locale,
            allow_instrumental,
        )
        .await;

        if bundle_is_cacheable(&bundle) {
            let _ = self.apply_cached_vocal_if_ready(&id, &mut bundle);
            let mut cached_bundle = bundle.clone();
            cached_bundle.track_id = lyrics_cache_key(&id);
            let _ = self.inner.db.put_cached_lyrics(&cached_bundle);
            self.spawn_vocal_lyric_map_if_ready(id.clone(), bundle.clone());
        }
        self.refresh_lyric_hooks(&id);
        bundle
    }

    fn lyrics_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.inner.lyrics_locks.lock();
        if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() != 0);
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(id.to_owned(), Arc::downgrade(&lock));
        lock
    }

    fn cached_lyrics(&self, track_id: &str) -> Option<LyricsBundle> {
        let db = &self.inner.db;
        let mut bundle = db
            .get_cached_lyrics(&lyrics_cache_key(track_id))
            .ok()?
            .or_else(|| {
                db.get_cached_lyrics(&format!("v5:{track_id}"))
                    .ok()?
                    .filter(|b| matches!(b.source.as_str(), "ytmusic:synced" | "user:instrumental"))
            })?;
        bundle.sanitize();
        bundle.track_id = track_id.to_owned();
        bundle_is_cacheable(&bundle).then_some(bundle)
    }

    fn enrich_cached_lyrics_with_envelope(&self, track_id: &str, envelope: &VocalEnvelope) {
        let Ok(_guard) = self.lyrics_lock(track_id).try_lock_owned() else {
            return;
        };
        let Some(mut bundle) = self.cached_lyrics(track_id) else {
            return;
        };
        if !bundle_needs_vocal_map(&bundle) {
            return;
        }
        if !rytm_audio::vocal_map::apply_vocal_map_to_lyrics(&mut bundle, envelope) {
            return;
        }
        bundle.sanitize();
        let mut cached_bundle = bundle.clone();
        cached_bundle.track_id = lyrics_cache_key(track_id);
        let _ = self.inner.db.put_cached_lyrics(&cached_bundle);
        self.emit_ws(WsEvent::LyricsUpdated(bundle));
    }

    fn apply_cached_vocal_if_ready(&self, track_id: &str, bundle: &mut LyricsBundle) -> bool {
        if !bundle_needs_vocal_map(bundle) {
            return false;
        }
        let in_mem = self
            .inner
            .waveform
            .lock()
            .cached_vocal
            .as_ref()
            .filter(|(id, _)| id == track_id)
            .map(|(_, env)| env.clone());
        let env = match in_mem {
            Some(env) => Some(env),
            None => self
                .inner
                .db
                .get_waveform(track_id)
                .ok()
                .flatten()
                .filter(|row| row.version == WAVEFORM_VERSION)
                .and_then(|row| row.vocal_json.as_deref().and_then(decode_vocal_envelope)),
        };
        let Some(env) = env else {
            return false;
        };
        {
            let mut wf = self.inner.waveform.lock();
            if wf.active_track_id.as_deref() == Some(track_id) && wf.cached_vocal.is_none() {
                wf.cached_vocal = Some((track_id.to_string(), env.clone()));
            }
        }
        if !rytm_audio::vocal_map::apply_vocal_map_to_lyrics(bundle, &env) {
            return false;
        }
        bundle.sanitize();
        true
    }

    fn resolve_local_audio_path_for_analysis(&self, track_id: &str) -> Option<PathBuf> {
        if let Some((path, _mime)) = self.inner.cache.read().get_cached_file(track_id) {
            return Some(path);
        }
        if track_id.starts_with("local:") {
            let player = self.inner.player.read();
            let candidate = player
                .snapshot
                .current_track
                .iter()
                .chain(player.snapshot.queue.items.iter())
                .find(|track| track.id == track_id)
                .and_then(|track| track.local_path.as_deref())
                .map(PathBuf::from);
            if let Some(path) = candidate
                && path.is_file()
            {
                return Some(path);
            }
        }
        None
    }

    fn spawn_vocal_lyric_map_if_ready(&self, track_id: String, mut bundle: LyricsBundle) {
        if !bundle_needs_vocal_map(&bundle) {
            return;
        }
        if self.apply_cached_vocal_if_ready(&track_id, &mut bundle) {
            bundle.track_id = track_id.clone();
            let mut cached_bundle = bundle.clone();
            cached_bundle.track_id = lyrics_cache_key(&track_id);
            let _ = self.inner.db.put_cached_lyrics(&cached_bundle);
            self.emit_ws(WsEvent::LyricsUpdated(bundle));
            return;
        }
        if self.inner.waveform.lock().in_flight_track_id.as_deref() == Some(track_id.as_str()) {
            return;
        }
        let Some(path) = self.resolve_local_audio_path_for_analysis(&track_id) else {
            return;
        };
        {
            let mut in_flight = self.inner.in_flight_vocal_map.lock();
            if !in_flight.insert(track_id.clone()) {
                return;
            }
        }

        let bg = self.clone();
        tokio::spawn(async move {
            struct VocalMapGuard {
                inner: Arc<LiveInner>,
                id: String,
            }
            impl Drop for VocalMapGuard {
                fn drop(&mut self) {
                    self.inner.in_flight_vocal_map.lock().remove(&self.id);
                }
            }
            let _guard = VocalMapGuard {
                inner: Arc::clone(&bg.inner),
                id: track_id.clone(),
            };

            bundle.track_id = track_id.clone();
            let original = bundle.clone();
            let res = tokio::task::spawn_blocking(move || {
                let applied = rytm_audio::vocal_map::analyze_file_and_apply(&path, &mut bundle)?;
                Ok::<_, rytm_audio::AudioError>((applied, bundle))
            })
            .await;

            match res {
                Ok(Ok((true, mut enriched))) => {
                    let _guard = bg.lyrics_lock(&track_id).lock_owned().await;
                    if bg.cached_lyrics(&track_id).as_ref() != Some(&original) {
                        return;
                    }
                    enriched.sanitize();
                    let mut cached_bundle = enriched.clone();
                    cached_bundle.track_id = lyrics_cache_key(&track_id);
                    let _ = bg.inner.db.put_cached_lyrics(&cached_bundle);
                    bg.emit_ws(WsEvent::LyricsUpdated(enriched));
                }
                Ok(Ok((false, _))) => {}
                Ok(Err(err)) => {
                    tracing::debug!(track_id = %track_id, error = %err, "vocal lyric analysis skipped");
                }
                Err(err) => {
                    tracing::debug!(track_id = %track_id, error = %err, "vocal lyric analysis task panicked");
                }
            }
        });
    }

    fn maybe_enrich_cached_lyrics_with_vocal_map(&self, track_id: String) {
        let Ok(_guard) = self.lyrics_lock(&track_id).try_lock_owned() else {
            return;
        };
        if let Some(cached) = self.cached_lyrics(&track_id) {
            self.spawn_vocal_lyric_map_if_ready(track_id, cached);
        }
    }

    async fn handoff_music_audio(&self, native: bool) {
        let play_gen = {
            let mut player = self.inner.player.write();
            if player.snapshot.axis != AppAxis::Music
                || self.should_use_native_audio() != native
                || player.snapshot.current_track.is_none()
            {
                return;
            }
            self.bump_sync_epoch();
            if !matches!(
                player.snapshot.status,
                PlaybackStatus::Loading | PlaybackStatus::Playing
            ) {
                return;
            }
            if !native {
                player.snapshot.codec_info = "Browser Stream".to_string();
                player.set_status(PlaybackStatus::Playing);
                return;
            }
            self.inner.play_generation.load(Ordering::Acquire)
        };
        self.reload_song(play_gen).await;
    }

    fn handoff_cinema_audio(&self) {
        let synced = self.should_use_synced_cinema_audio();
        let target = if synced {
            CinemaVideoMode::SyncedNative
        } else {
            CinemaVideoMode::MuxedBrowser
        };
        let (video, session) = {
            let player = self.inner.player.read();
            let snap = &player.snapshot;
            if snap.axis != AppAxis::YouTube {
                return;
            }
            let mut mode = self.inner.video_mode.write();
            if mode.is_none() || *mode == Some(target) {
                return;
            }
            let active = matches!(
                snap.status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            );
            let paused = snap.status == PlaybackStatus::Paused;
            if synced || (!active && !paused) || snap.current_video.is_none() {
                *mode = Some(target);
                if !active {
                    return;
                }
            }
            let Some(video) = snap.current_video.clone() else {
                return;
            };
            (video, self.inner.active_video_seq.load(Ordering::Acquire))
        };
        if synced {
            self.start_youtube_synced_audio(
                video,
                None,
                false,
                CinemaStart::Reopen {
                    session,
                    repeat: false,
                },
            );
        } else {
            self.fallback_cinema_to_muxed(&video.id, session);
        }
    }

    fn fallback_cinema_to_muxed(&self, video_id: &str, session: u64) {
        let native_only = self.inner.native_gpui_shell.load(Ordering::Acquire);
        let message = "Native Cinema audio stream could not start.";
        {
            let mut player = self.inner.player.write();
            if self.inner.active_video_seq.load(Ordering::Acquire) != session
                || player
                    .snapshot
                    .current_video
                    .as_ref()
                    .is_none_or(|v| v.id != video_id)
                || *self.inner.video_mode.read() != Some(CinemaVideoMode::SyncedNative)
            {
                return;
            }
            self.inner.audio.stop();
            *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            *self.inner.audio_media_id.write() = None;
            self.stop_waveform_pipeline();
            self.bump_sync_epoch();
            if native_only {
                player.set_status(PlaybackStatus::Error(message.to_owned()));
            } else {
                *self.inner.video_mode.write() = Some(CinemaVideoMode::MuxedBrowser);
                if player.snapshot.status != PlaybackStatus::Paused {
                    player.set_status(PlaybackStatus::Playing);
                }
                player.snapshot.codec_info = "Cinema Video".to_owned();
            }
        }
        let snap = self.current_snapshot();
        self.refresh_smtc_state(&snap);
        self.maybe_update_discord(&snap);
        if native_only {
            self.emit_ws(WsEvent::Toast {
                level: "error".to_string(),
                message: message.to_owned(),
            });
        }
        self.emit_ws(WsEvent::State(snap));
    }

    fn handoff_to_muxed_cinema(&self, video: VideoItem, position_ms: u64, was_playing: bool) {
        self.inner
            .consecutive_skip_failures
            .store(0, Ordering::Release);
        self.inner
            .pending_pause_while_loading
            .store(false, Ordering::Release);
        self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
        self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel);
        self.inner.audio.stop();
        *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
        self.invalidate_gapless_standby();
        *self.inner.audio_media_id.write() = None;
        *self.inner.video_mode.write() = Some(CinemaVideoMode::MuxedBrowser);
        self.stop_waveform_pipeline();
        self.bump_sync_epoch();

        let track = (
            video.id.clone(),
            video.title.clone(),
            video.channel.clone(),
            video.duration_ms,
        );
        let mut player = self.inner.player.write();
        play_cinema_handoff(&mut player, video, position_ms, true);
        player.set_status(if was_playing {
            PlaybackStatus::Playing
        } else {
            PlaybackStatus::Paused
        });
        player.snapshot.codec_info = "Cinema Video".to_string();
        drop(player);
        self.spawn_audio_cache_lookup(track.0.clone());
        self.check_current_chart(track.0, track.1, track.2, track.3);
    }

    fn start_youtube_synced_audio(
        &self,
        video: VideoItem,
        start_pos_ms: Option<u64>,
        start_paused: bool,
        start: CinemaStart,
    ) {
        let turn = self.give_player_to_video(
            &mut self.inner.player.write(),
            video,
            start_pos_ms,
            start_paused,
            start,
        );
        if let Some(turn) = turn {
            self.load_video(turn);
        }
    }

    /// Gives the player to `video` and stops what had it before, unless a `Reopen` comes too
    /// late. [`Self::load_video`] does the rest, once the player lock is free again.
    fn give_player_to_video(
        &self,
        player: &mut PlayerEngineState,
        video: VideoItem,
        start_pos_ms: Option<u64>,
        start_paused: bool,
        start: CinemaStart,
    ) -> Option<CinemaTurn> {
        let seq = match start {
            CinemaStart::Reopen { session, repeat } => {
                if player
                    .snapshot
                    .current_video
                    .as_ref()
                    .is_none_or(|v| v.id != video.id)
                    || *self.inner.video_mode.read() != Some(CinemaVideoMode::SyncedNative)
                    || (repeat
                        && (player.snapshot.ab_loop.is_none()
                            || player.snapshot.status != PlaybackStatus::Stopped))
                    || self
                        .inner
                        .active_video_seq
                        .compare_exchange(session, session + 1, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                {
                    return None;
                }
                if repeat
                    || (player.snapshot.status == PlaybackStatus::Stopped
                        && player.snapshot.duration_ms > 0
                        && player.snapshot.position_ms >= player.snapshot.duration_ms)
                {
                    let start_ms = player.snapshot.ab_loop.map_or(0, |(a, _)| a);
                    player.seek(start_ms);
                }
                session + 1
            }
            CinemaStart::Select | CinemaStart::Handoff => {
                play_cinema_handoff(
                    player,
                    video.clone(),
                    start_pos_ms.unwrap_or(0),
                    matches!(start, CinemaStart::Handoff),
                );
                // A pause that was waiting for the previous media to load is not for this
                // video. `start_paused` says how this one starts.
                self.inner
                    .pending_pause_while_loading
                    .store(false, Ordering::Release);
                self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel) + 1
            }
        };
        let generation = self.inner.play_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.inner.audio.set_sleep_fade_gain(1.0);
        self.inner.audio.stop();
        *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
        self.inner.audio.set_active_media_id(Some(video.id.clone()));
        *self.inner.audio_media_id.write() = Some(video.id.clone());
        *self.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
        self.bump_sync_epoch();
        player.snapshot.cache_hit = false;
        player.snapshot.codec_info = "Resolving Cinema Audio...".to_string();
        player.set_status(if start_paused {
            PlaybackStatus::Paused
        } else {
            PlaybackStatus::Loading
        });
        Some(CinemaTurn {
            video,
            seq,
            generation,
        })
    }

    /// Gets the audio of the video that has the player, and plays it.
    fn load_video(&self, turn: CinemaTurn) {
        let CinemaTurn {
            video,
            seq,
            generation,
        } = turn;
        let video_id = video.id;
        let duration_ms = video.duration_ms;
        self.invalidate_gapless_standby_if_play_gen(generation);
        self.announce(generation, || {
            self.start_waveform_pipeline(&video_id, duration_ms, None, WaveformCaptureMode::Fresh);
            self.check_current_chart(video_id.clone(), video.title, video.channel, duration_ms);
        });

        let bg = self.clone();
        let id = video_id.clone();
        let install = move |input, codec: String, loudness, cached| {
            let mut player = bg.inner.player.write();
            if bg.inner.active_video_seq.load(Ordering::Acquire) != seq
                || bg.inner.play_generation.load(Ordering::Acquire) != generation
                || bg.inner.audio_media_id.read().as_deref() != Some(id.as_str())
                || player
                    .snapshot
                    .current_video
                    .as_ref()
                    .is_none_or(|v| v.id != id)
                || *bg.inner.video_mode.read() != Some(CinemaVideoMode::SyncedNative)
            {
                return Ok(());
            }
            bg.inner.audio.set_track_loudness_lkfs(loudness);
            bg.inner
                .audio
                .play_source(input, duration_ms, codec.clone())?;
            if player.snapshot.position_ms > 0 {
                bg.inner.audio.seek_ms(player.snapshot.position_ms);
            }
            let pending_pause = bg
                .inner
                .pending_pause_while_loading
                .swap(false, Ordering::AcqRel);
            if player.snapshot.status == PlaybackStatus::Paused || pending_pause {
                bg.inner.audio.pause();
                player.set_status(PlaybackStatus::Paused);
            }
            player.snapshot.cache_hit = cached;
            player.snapshot.codec_info = codec;
            Ok::<(), rytm_audio::AudioError>(())
        };
        let cached = self.inner.cache.read().get_cached_file(&video_id);
        if let Some((path, mime)) = cached {
            if let Err(err) = install(
                AudioInput::File(path),
                format!("Cached · {mime}"),
                None,
                true,
            ) {
                tracing::warn!(%video_id, %err, "cached cinema audio failed");
                self.fallback_cinema_to_muxed(&video_id, seq);
            }
            return;
        }

        let bg = self.clone();
        tokio::spawn(async move {
            bg.innertube().forget_bot_check(SAME_CLICK);
            match bg.ask_audio(&video_id).await {
                Ok(stream) => {
                    if bg.inner.config.read().sheetsage.enabled {
                        bg.spawn_offline_cache_population(video_id.clone(), &stream, duration_ms);
                    }
                    let codec = format_codec_info(&stream);
                    let input = bg.url_input_with_refresh(&video_id, stream.url, stream.user_agent);
                    if let Err(err) = install(input, codec, stream.loudness_lkfs, false) {
                        tracing::warn!(%video_id, %err, "cinema native play_source failed");
                        bg.fallback_cinema_to_muxed(&video_id, seq);
                        return;
                    }
                    let snap = bg.current_snapshot();
                    bg.refresh_smtc_state(&snap);
                    bg.maybe_update_discord(&snap);
                    bg.emit_ws(WsEvent::State(snap));
                }
                Err(err) => {
                    tracing::warn!(%video_id, %err, "cinema audio resolution failed");
                    bg.fallback_cinema_to_muxed(&video_id, seq);
                }
            }
        });
    }

    async fn compute_palette(
        &self,
        id: &str,
        url: Option<String>,
    ) -> BackendResult<AdaptivePalette> {
        let Some(image_url) = palette_image_url(id, url.as_deref()) else {
            return Ok(AdaptivePalette::default());
        };
        if let Some(hit) = self.inner.palette_cache.read().get(id).cloned() {
            return Ok(hit);
        }

        let Some(response) = fetch_palette_image(&self.inner.palette_http, image_url).await else {
            return Ok(AdaptivePalette::default());
        };
        let Some(bytes) = read_palette_response(response).await else {
            return Ok(AdaptivePalette::default());
        };
        let Ok(palette) =
            tokio::task::spawn_blocking(move || extract_palette_from_bytes(&bytes)).await
        else {
            return Ok(AdaptivePalette::default());
        };

        insert_palette_cache(
            &mut self.inner.palette_cache.write(),
            id.to_string(),
            palette.clone(),
        );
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
            Ok(segs) => {
                let _ = self.inner.db.put_cached_sponsorblock(&cache_key, &segs);
                segs
            }
            Err(err) => {
                tracing::debug!(video_id = %id, error = %err, "sponsorblock lookup failed");
                Vec::new()
            }
        };

        Ok(segments)
    }

    async fn build_popular_mixes(
        &self,
        raw_mixes: Vec<MusicShelfPlaylist>,
        known: &KnownMusic,
        fallback_mood: &str,
    ) -> Vec<PopularMix> {
        let mut selected: Vec<MusicShelfPlaylist> = raw_mixes.into_iter().take(16).collect();
        let hydrate_count = selected.len().min(4);
        let it = self.innertube();

        let mut set = tokio::task::JoinSet::new();
        for (idx, mix) in selected.iter().take(hydrate_count).enumerate() {
            let client = it.clone();
            let id = mix.id.clone();
            set.spawn(async move {
                let res = client.music.playlist_first_page(&id).await.ok();
                (idx, res)
            });
        }

        let mut hydrated: HashMap<usize, Vec<Track>> = HashMap::new();
        while let Some(joined) = set.join_next().await {
            if let Ok((idx, Some(remote))) = joined {
                hydrated.insert(idx, remote.tracks);
            }
        }

        selected
            .drain(..)
            .enumerate()
            .map(|(idx, mix)| {
                let subtitle = mix.subtitle.clone().unwrap_or_default();
                let inferred_mood = if fallback_mood != "all" {
                    fallback_mood.to_string()
                } else {
                    infer_mix_mood(&mix.title, &subtitle)
                };
                if let Some(mut tracks) = hydrated.remove(&idx) {
                    self.hydrate_tracks(&mut tracks);
                    let total = tracks.len();
                    let unheard = tracks.iter().filter(|t| !known.contains(t)).count();
                    let unheard_ratio = (total > 0).then_some(unheard as f32 / total as f32);
                    let count_hint = u32::try_from(total).ok();
                    tracks.truncate(12);
                    PopularMix {
                        id: mix.id,
                        title: mix.title,
                        subtitle,
                        thumbnail_url: mix.thumbnail_url,
                        mood: inferred_mood,
                        track_count_hint: count_hint,
                        unheard_ratio,
                        tracks,
                    }
                } else {
                    PopularMix {
                        id: mix.id,
                        title: mix.title,
                        subtitle,
                        thumbnail_url: mix.thumbnail_url,
                        mood: inferred_mood,
                        track_count_hint: None,
                        unheard_ratio: None,
                        tracks: Vec::new(),
                    }
                }
            })
            .collect()
    }
}

fn normalize_discover_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "new_artists" | "new-artists" | "new_artists_only" => "new_artists",
        "taste_bridge" | "bridge" => "taste_bridge",
        _ => "unheard_radar",
    }
}

fn mood_search_queries(mood: Option<&str>) -> (&'static str, Vec<String>) {
    match mood
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("all") => (
            "all",
            vec![
                "indie electronic discovery".to_string(),
                "city pop late night".to_string(),
                "acoustic sessions live".to_string(),
            ],
        ),
        Some("night-drive") | Some("night_drive") => (
            "night-drive",
            vec![
                "night drive synthwave mix".to_string(),
                "midnight electronic chill".to_string(),
            ],
        ),
        Some("deep-focus") | Some("deep_focus") => (
            "deep-focus",
            vec![
                "deep focus ambient instrumental".to_string(),
                "study beats instrumental".to_string(),
            ],
        ),
        Some("city-pop") | Some("city_pop") => (
            "city-pop",
            vec![
                "japanese city pop".to_string(),
                "80s city pop groove".to_string(),
            ],
        ),
        Some("jazz") => (
            "jazz",
            vec![
                "late night jazz trio".to_string(),
                "nu jazz instrumental".to_string(),
            ],
        ),
        Some("acoustic") => (
            "acoustic",
            vec![
                "acoustic chill session".to_string(),
                "unplugged indie folk".to_string(),
            ],
        ),
        Some("indie") => (
            "indie",
            vec![
                "indie gems underground".to_string(),
                "dream pop indie".to_string(),
            ],
        ),
        Some("energy") => (
            "energy",
            vec![
                "high energy workout electronic".to_string(),
                "upbeat drum and bass".to_string(),
            ],
        ),
        Some(custom) => (
            "custom",
            vec![format!("{custom} discovery"), format!("{custom} mix")],
        ),
    }
}

fn infer_mix_mood(title: &str, subtitle: &str) -> String {
    let hay = format!("{} {}", title, subtitle).to_ascii_lowercase();
    if hay.contains("night") || hay.contains("drive") || hay.contains("midnight") {
        "night-drive".to_string()
    } else if hay.contains("focus") || hay.contains("ambient") || hay.contains("study") {
        "deep-focus".to_string()
    } else if hay.contains("city pop") || hay.contains("city-pop") {
        "city-pop".to_string()
    } else if hay.contains("jazz") {
        "jazz".to_string()
    } else if hay.contains("acoustic") || hay.contains("chill") {
        "acoustic".to_string()
    } else if hay.contains("indie") {
        "indie".to_string()
    } else if hay.contains("workout") || hay.contains("energy") {
        "energy".to_string()
    } else {
        "all".to_string()
    }
}

fn deterministic_shuffle<T>(items: &mut [T], seed: u64) {
    if items.len() <= 1 {
        return;
    }
    let mut state = seed ^ 0x9E37_79B9_7F4A_7C15_u64;
    if state == 0 {
        state = 0xD1B5_4A32_D192_ED03;
    }
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        items.swap(i, j);
    }
}

fn local_track_id(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("local:{hash:016x}")
}

/// Normalize the 4 legacy theme IDs to their canonical UltraFastYT names while
/// allowing custom theme strings (e.g. `"aurora-shard"`) to round-trip cleanly.
fn normalize_config_theme(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "studio-noir".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "obsidian-vinyl" => "studio-noir".to_string(),
        "kyoto-paper" => "kyoto-washi".to_string(),
        "oled-pure" => "oled-ink".to_string(),
        "phosphor-studio" => "amber-tape".to_string(),
        other if CANONICAL_THEMES.contains(&other) => other.to_string(),
        _ => trimmed.to_string(),
    }
}

fn sanitize_crossfade(secs: f32) -> f32 {
    if secs.is_finite() {
        secs.clamp(0.0, 12.0)
    } else {
        0.0
    }
}

fn stream_resolution_from_resolved(resolved: ResolvedStream) -> StreamResolution {
    StreamResolution {
        url: resolved.url,
        mime_type: resolved.mime_type,
        content_length: resolved.content_length,
        bitrate: resolved.bitrate,
        codec: resolved.codec,
        is_video: resolved.is_video,
        itag: resolved.itag,
        is_hls: resolved.is_hls,
        user_agent: resolved.user_agent,
    }
}

fn build_innertube(config: &AppConfig, data_dir: &Path) -> InnerTubeClient {
    let locale = match Locale::resolve(&config.locale) {
        Locale::Ja => "ja-JP",
        Locale::En => "en-US",
    };
    let export_dir = data_dir.join("auth_exports");
    let cookie_export_dir = match rytm_win::dpapi::ensure_private_dir(&export_dir) {
        Ok(()) => Some(export_dir),
        Err(err) => {
            tracing::warn!(error = %err, "disabling cookie export jar because auth_exports could not be hardened");
            None
        }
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
        cookie_export_dir,
        loopback_only: cfg!(test),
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

fn resolve_play_link(request: &mut PlayRequest) -> BackendResult<()> {
    let Some(raw) = request.video_id.as_deref() else {
        return Ok(());
    };
    if request.track.is_some() || request.video.is_some() || valid_video_id(raw) {
        return Ok(());
    }
    let parsed = rytm_innertube::parse_url(raw);
    let start = parsed.playback_start_ms();
    if let Some(id) = parsed.video_id {
        request.video_id = Some(id);
        request.position_ms = request.position_ms.or(start);
    } else if raw.contains("://") {
        return Err(BackendError::bad_request(
            "expected a YouTube track or video link",
        ));
    }
    Ok(())
}

fn fallback_track(id: &str) -> Track {
    Track {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "YouTube Music".to_string(),
        artist_id: None,
        artists: Vec::new(),
        album: None,
        album_id: None,
        duration_ms: 0,
        thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTubeMusic,
        local_path: None,
    }
}

fn track_from_video(video: &VideoItem) -> Track {
    Track {
        id: video.id.clone(),
        title: video.title.clone(),
        artist: video.channel.clone(),
        artist_id: video.channel_id.clone(),
        artists: Vec::new(),
        album: None,
        album_id: None,
        duration_ms: video.duration_ms,
        thumbnail_url: video.thumbnail_url.clone(),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTube,
        local_path: None,
    }
}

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

fn play_cinema_handoff(
    player: &mut PlayerEngineState,
    video: VideoItem,
    position_ms: u64,
    preserve_handoff_loop: bool,
) {
    let ab_loop = player
        .snapshot
        .current_track
        .as_ref()
        .filter(|track| {
            preserve_handoff_loop && player.snapshot.axis == AppAxis::Music && track.id == video.id
        })
        .and(player.snapshot.ab_loop);
    player.play_video(video);
    player.snapshot.ab_loop = ab_loop;
    player.seek(position_ms);
}

fn insert_palette_cache(
    cache: &mut HashMap<String, AdaptivePalette>,
    id: String,
    palette: AdaptivePalette,
) {
    if !cache.contains_key(&id) && cache.len() >= MAX_PALETTE_CACHE {
        if let Some(evict_key) = cache.keys().next().cloned() {
            cache.remove(&evict_key);
        }
    }
    cache.insert(id, palette);
}

fn palette_http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
}

fn is_global_public_ip(ip: std::net::IpAddr) -> bool {
    rytm_core::is_global_public_ip(ip)
}

fn filter_public_palette_addrs(
    addresses: Vec<std::net::SocketAddr>,
) -> Result<Vec<std::net::SocketAddr>, &'static str> {
    if addresses.is_empty() {
        return Err("palette host resolved to no addresses");
    }
    if addresses.iter().any(|addr| !is_global_public_ip(addr.ip())) {
        return Err("palette host resolved to non-public IP address");
    }
    Ok(addresses)
}

struct PublicPaletteResolver;

impl reqwest::dns::Resolve for PublicPaletteResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let resolved = tokio::time::timeout(
                Duration::from_secs(5),
                tokio::net::lookup_host((host.as_str(), 443)),
            )
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "palette DNS lookup timed out")
            })??;
            let validated = filter_public_palette_addrs(resolved.collect())
                .map_err(|msg| std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg))?;
            let addrs: reqwest::dns::Addrs = Box::new(validated.into_iter());
            Ok(addrs)
        })
    }
}

fn build_palette_http() -> Result<reqwest::Client, reqwest::Error> {
    palette_http_builder()
        .dns_resolver(Arc::new(PublicPaletteResolver))
        .build()
}

async fn fetch_palette_image(
    client: &reqwest::Client,
    url: reqwest::Url,
) -> Option<reqwest::Response> {
    // Tests stay on this PC.
    if cfg!(test) || !is_palette_image_url(&url) {
        return None;
    }
    client.get(url).send().await.ok()
}

fn is_palette_image_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.domain().is_some_and(|host| {
            host == "img.youtube.com"
                || host.ends_with(".ytimg.com")
                || host.ends_with(".ggpht.com")
                || host.ends_with(".googleusercontent.com")
        })
}

fn valid_video_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn palette_image_url(id: &str, url: Option<&str>) -> Option<reqwest::Url> {
    if !valid_video_id(id) {
        return None;
    }
    let url = match url {
        Some(raw) => reqwest::Url::parse(raw),
        None => reqwest::Url::parse(&format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
    }
    .ok()?;
    is_palette_image_url(&url).then_some(url)
}

async fn read_palette_response(mut response: reqwest::Response) -> Option<Vec<u8>> {
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len > MAX_PALETTE_IMAGE_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_PALETTE_IMAGE_BYTES - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

fn wallpaper_ext_and_mime_for_content_type(
    content_type: &str,
    bytes: &[u8],
) -> BackendResult<(&'static str, &'static str)> {
    let base = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let (ext, mime) = sniff_wallpaper_magic(bytes)
        .ok_or_else(|| BackendError::bad_request("unsupported wallpaper image bytes"))?;
    if base == "application/octet-stream"
        || base == mime
        || (base == "image/jpg" && mime == "image/jpeg")
    {
        Ok((ext, mime))
    } else {
        Err(BackendError::bad_request(
            "wallpaper bytes do not match Content-Type",
        ))
    }
}

fn sniff_wallpaper_magic(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        Some(("avif", "image/avif"))
    } else {
        None
    }
}

fn write_wallpaper_atomically(wallpapers_dir: &Path, ext: &str, bytes: &[u8]) -> BackendResult<()> {
    std::fs::create_dir_all(wallpapers_dir).map_err(|e| {
        BackendError::internal(format!(
            "failed to create wallpapers directory {}: {e}",
            wallpapers_dir.display()
        ))
    })?;
    let dest_path = wallpapers_dir.join(format!("custom.{ext}"));
    let part_path = wallpapers_dir.join(format!(
        "custom.{ext}.part.{}",
        uuid::Uuid::new_v4().simple()
    ));

    {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&part_path).map_err(|e| {
            BackendError::internal(format!("failed to create wallpaper part file: {e}"))
        })?;
        if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            drop(f);
            let _ = std::fs::remove_file(&part_path);
            return Err(BackendError::internal(format!(
                "failed to write wallpaper part file: {e}"
            )));
        }
    }

    if let Err(e) = std::fs::rename(&part_path, &dest_path) {
        let _ = std::fs::remove_file(&part_path);
        return Err(BackendError::internal(format!(
            "failed to commit wallpaper file: {e}"
        )));
    }

    if let Ok(entries) = std::fs::read_dir(wallpapers_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p == dest_path {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("custom.") {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }

    Ok(())
}

fn map_db_err(err: rytm_db::DbError) -> BackendError {
    match err {
        rytm_db::DbError::PlaylistNotFound(id) => BackendError::not_found(format!("playlist {id}")),
        rytm_db::DbError::PlaylistChanged(_) => BackendError::bad_request("playlist_changed"),
        other => BackendError::internal(other.to_string()),
    }
}

fn map_innertube_err(err: rytm_innertube::InnerTubeError) -> BackendError {
    match err {
        rytm_innertube::InnerTubeError::NotFound(what) => BackendError::not_found(what),
        other => BackendError::Upstream(other.to_string()),
    }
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

impl LiveBackend {
    fn emit_ai_step(&self, step: AiStepEvent) {
        if let Ok(value) = serde_json::to_value(step) {
            self.emit_ws(WsEvent::AiStep(value));
        }
    }

    async fn run_copilot(
        &self,
        settings: &AiProviderSettings,
        mut store: AiSecretStore,
        prompt: &str,
        on_step: impl FnMut(AiStepEvent) + Send,
    ) -> BackendResult<AiRunResult> {
        let (base_url, api_token) = self
            .inner
            .local_endpoint
            .read()
            .clone()
            .ok_or_else(|| BackendError::internal("local HTTP endpoint is not bound yet"))?;
        if settings.provider == AiProviderKind::CodexCli {
            return crate::ai_agent::run_codex_oss_turn(
                settings, &base_url, &api_token, prompt, on_step,
            )
            .await
            .map_err(BackendError::Upstream);
        }

        if let Some(token) = store.get_oauth_token(settings.provider).cloned()
            && token.is_expired(Utc::now().timestamp(), 60)
            && let Some(refresh_tok) = token.refresh_token.as_deref()
        {
            let refreshed = refresh_oauth_token(settings, refresh_tok)
                .await
                .map_err(|err| {
                    BackendError::Upstream(format!(
                        "failed to refresh OAuth token for '{}': {err}",
                        settings.provider.key()
                    ))
                })?;
            self.persist_refreshed_ai_token(settings.provider, &token, &refreshed)?;
            store.set_oauth_token(settings.provider, refreshed);
        }

        let auth_secret = store.resolve_secret(settings.provider).map(str::to_string);
        if auth_secret.is_none()
            && !matches!(
                settings.provider,
                AiProviderKind::Ollama | AiProviderKind::CustomOpenAiCompatible
            )
        {
            return Err(BackendError::bad_request(format!(
                "No credentials configured for AI provider '{}'. Save an API key or connect OAuth first.",
                settings.provider.key()
            )));
        }

        crate::ai_agent::run_agent_loop(
            &self.inner.ai_client,
            settings,
            auth_secret.as_deref(),
            &base_url,
            &api_token,
            prompt,
            on_step,
        )
        .await
        .map_err(BackendError::Upstream)
    }

    fn persist_refreshed_ai_token(
        &self,
        provider: AiProviderKind,
        original: &OAuthTokenSet,
        refreshed: &OAuthTokenSet,
    ) -> BackendResult<()> {
        let _guard = self.inner.ai_settings.write();
        let mut store = load_ai_secret_store(&self.inner.data_dir)?;
        if store.get_oauth_token(provider) == Some(original) {
            store.set_oauth_token(provider, refreshed.clone());
            save_ai_secret_store(&self.inner.data_dir, &store)?;
        }
        Ok(())
    }
}

fn ai_settings_for_run(
    settings: AiProviderSettings,
    provider: Option<&str>,
) -> BackendResult<AiProviderSettings> {
    let Some(provider) = provider else {
        return Ok(settings);
    };
    let provider = AiProviderKind::parse_loose(provider)
        .ok_or_else(|| BackendError::bad_request(format!("unknown AI provider: {provider}")))?;
    if provider == settings.provider {
        return Ok(settings);
    }
    Ok(AiProviderSettings {
        provider,
        model: provider.default_model().to_string(),
        max_steps: settings.max_steps,
        confirm_destructive: settings.confirm_destructive,
        ..AiProviderSettings::default()
    })
}

fn browser_signal_path(snap: &PlaybackSnapshot) -> SignalPath {
    let source = match snap.axis {
        AppAxis::Music => match &snap.current_track {
            Some(track) if track.source == MediaSource::Local => "Local Audio",
            Some(_) if snap.cache_hit => "Cached Audio Stream",
            Some(_) => "Audio Stream Proxy",
            None => "Idle",
        },
        AppAxis::YouTube if snap.current_video.is_some() => "Browser Video Stream",
        AppAxis::YouTube => "Idle",
    };
    let output = "Browser Audio Output";
    let stage = |name: &str, detail: &str| SignalStage {
        name: name.to_string(),
        detail: detail.to_string(),
        quality_tier: "source".to_string(),
    };
    let mut stages = vec![
        stage("Source", source),
        stage("Browser HTML5 Audio", "Browser media decoding"),
    ];
    if snap.playback_rate != 1.0 {
        stages.push(stage(
            "Pitch-Preserved Rate",
            &format!("{:.2}×", snap.playback_rate),
        ));
    }
    stages.push(stage(output, "System audio mixer"));
    SignalPath {
        overall_tier: "source".to_string(),
        source_summary: source.to_string(),
        output_summary: output.to_string(),
        output: None,
        stages,
    }
}

/// English and Japanese.
fn exclusive_audio_unavailable_message() -> (&'static str, &'static str) {
    #[cfg(windows)]
    {
        (
            "WASAPI Exclusive unavailable on this device; using Shared Mode.",
            "この機器では WASAPI の排他モードを使えないため、共有モードで再生します。",
        )
    }
    #[cfg(not(windows))]
    {
        (
            "Exclusive audio output is unavailable on this platform; using the system audio mixer.",
            "この環境では排他モードを使えないため、共有モードで再生します。",
        )
    }
}

impl LiveBackend {
    fn update_config_impl(
        &self,
        candidate: impl FnOnce(&AppConfig) -> BackendResult<(AppConfig, bool)> + Send + 'static,
    ) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async move {
            let (
                config,
                new_native,
                engine_changed,
                output_changed,
                sync_pref_changed,
                sheetsage_changed,
                idle_unload_changed,
            ) = {
                let mut studio = self.inner.eq_studio.lock();
                let output_change = self.inner.output_change.lock();
                let config_save = self.inner.config_save_lock.lock();
                let prev = self.inner.config.read().clone();
                let live_eq = self.inner.player.read().snapshot.eq.clone();
                let eq_was_set = self.inner.eq_from_set_eq.load(Ordering::Acquire);
                let (mut config, force_audio_profile) = candidate(&prev)?;
                #[cfg(not(feature = "rustyoutube"))]
                {
                    config.youtube_axis_enabled = false;
                }
                config.sheetsage.endpoint = rytm_services::sheetsage::validate_sheetsage_endpoint(
                    &config.sheetsage.endpoint,
                )
                .map_err(BackendError::bad_request)?;
                config.theme = normalize_config_theme(&config.theme);
                rytm_core::config::sanitize_config(&mut config);
                let is_stale_baseline = self.inner.stale_eq_baselines.lock().contains(&config.eq);

                if config.yt_dlp_path != prev.yt_dlp_path
                    || config.cookies_path != prev.cookies_path
                    || config.invidious_url != prev.invidious_url
                {
                    return Err(BackendError::bad_request(
                        "yt_dlp_path, cookies_path, and invidious_url can only be changed directly in config.toml",
                    ));
                }

                let other_settings_changed = prev.theme != config.theme
                    || prev.glass_mode != config.glass_mode
                    || prev.custom_theme != config.custom_theme
                    || prev.locale != config.locale
                    || prev.ui_density != config.ui_density
                    || prev.album_art_adaptive_tint != config.album_art_adaptive_tint
                    || prev.youtube_axis_enabled != config.youtube_axis_enabled
                    || prev.audio_engine != config.audio_engine
                    || prev.audio_quality != config.audio_quality
                    || prev.bluetooth_music_mode != config.bluetooth_music_mode
                    || prev.stage != config.stage
                    || prev.cinema != config.cinema
                    || prev.hide_shorts != config.hide_shorts
                    || prev.cache_max_mb != config.cache_max_mb
                    || prev.sponsorblock_music_skip != config.sponsorblock_music_skip
                    || prev.sponsorblock_video_categories != config.sponsorblock_video_categories
                    || prev.discord_rpc_enabled != config.discord_rpc_enabled
                    || prev.tray_hibernate_webview != config.tray_hibernate_webview
                    || prev.audio_output_device != config.audio_output_device
                    || prev.wasapi_exclusive != config.wasapi_exclusive
                    || prev.video_preferred_quality != config.video_preferred_quality
                    || prev.video_sync_native_audio != config.video_sync_native_audio
                    || prev.talk_translate != config.talk_translate
                    || prev.sheetsage != config.sheetsage
                    || prev.waveform_fx_mode != config.waveform_fx_mode;

                let preserve_live_eq = !force_audio_profile
                    && ((eq_was_set && (is_stale_baseline || config.eq == EqSettings::default()))
                        || (live_eq != EqSettings::default()
                            && config.eq == EqSettings::default()
                            && other_settings_changed));

                let apply_eq = !preserve_live_eq && config.eq != live_eq;
                if preserve_live_eq {
                    config.eq = live_eq;
                } else {
                    config.eq.crossfade_secs = sanitize_crossfade(config.eq.crossfade_secs);
                    self.inner.eq_from_set_eq.store(false, Ordering::Release);
                    self.inner.stale_eq_baselines.lock().clear();
                }
                if !force_audio_profile
                    && config.audio_profile == prev.audio_profile
                    && (config.wasapi_exclusive != prev.wasapi_exclusive
                        || config.eq.pure_direct != prev.eq.pure_direct)
                {
                    config.audio_profile = None;
                }
                rytm_core::config::sanitize_config_floats(&mut config);

                self.inner
                    .config_manager
                    .save(&config)
                    .map_err(|e| BackendError::internal(format!("failed to save config: {e}")))?;

                let rebuild_innertube = prev.locale != config.locale;
                let rebuild_cache = prev.cache_max_mb != config.cache_max_mb;
                let refresh_default = self
                    .inner
                    .audio
                    .set_bluetooth_music_mode(config.bluetooth_music_mode);
                let selected = prev.audio_output_device != config.audio_output_device;
                let output_changed = selected
                    || prev.wasapi_exclusive != config.wasapi_exclusive
                    || (refresh_default
                        && self.inner.audio.output_refresh(
                            config.audio_output_device.as_deref(),
                            false,
                            false,
                        ) != rytm_audio::engine::OutputRefresh::Keep);
                let new_native = self.inner.native_gpui_shell.load(Ordering::Acquire)
                    || (!self.inner.web_only && config.audio_engine.eq_ignore_ascii_case("native"));
                let engine_changed = self.should_use_native_audio() != new_native;
                let sync_pref_changed =
                    prev.video_sync_native_audio != config.video_sync_native_audio;

                if rebuild_innertube {
                    let new_it = Arc::new(build_innertube(&config, &self.inner.data_dir));
                    let mut it_guard = self.inner.innertube.write();
                    let active_session = self.inner.auth_session.read().clone();
                    new_it.set_auth(active_session);
                    new_it.set_premium(self.inner.account_status.read().is_premium);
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

                if engine_changed && !new_native {
                    self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
                    self.invalidate_gapless_standby();
                    self.inner.audio.stop();
                    self.inner.audio.release_output();
                    *self.inner.audio_media_id.write() = None;
                    self.stop_waveform_pipeline();
                } else if new_native
                    && (output_changed || (engine_changed && self.inner.audio.output_unavailable()))
                {
                    if let Err(err) = self.apply_audio_choice(
                        config.audio_output_device.clone(),
                        config.wasapi_exclusive,
                        selected,
                    ) {
                        tracing::warn!(error = %err, "failed to switch audio output device in update_config");
                    }
                }

                if apply_eq {
                    studio.reset(self);
                    self.inner.audio.set_eq(config.eq.clone());
                    self.inner.player.write().apply_eq(config.eq.clone());
                }
                *self.inner.config.write() = config.clone();
                let sheetsage_changed = prev.sheetsage.endpoint != config.sheetsage.endpoint
                    || prev.sheetsage.threads != config.sheetsage.threads
                    || !config.sheetsage.enabled;
                let idle_unload_changed =
                    prev.sheetsage.idle_unload_secs != config.sheetsage.idle_unload_secs;
                if output_changed || engine_changed {
                    self.inner.output_revision.fetch_add(1, Ordering::Release);
                }
                drop(config_save);
                drop(output_change);
                drop(studio);
                if prev.locale != config.locale {
                    self.invalidate_feed_caches();
                }
                (
                    config,
                    new_native,
                    engine_changed,
                    output_changed,
                    sync_pref_changed,
                    sheetsage_changed,
                    idle_unload_changed,
                )
            };

            if sheetsage_changed || idle_unload_changed {
                let backend = self.clone();
                let saved_sheetsage = config.sheetsage.clone();
                tokio::task::spawn_blocking(move || {
                    let latest = backend.inner.config.read().sheetsage.clone();
                    backend
                        .inner
                        .sheetsage
                        .set_idle_unload_secs(latest.idle_unload_secs);
                    if sheetsage_changed
                        && latest.endpoint == saved_sheetsage.endpoint
                        && latest.threads == saved_sheetsage.threads
                        && latest.enabled == saved_sheetsage.enabled
                    {
                        backend.inner.sheetsage.shutdown();
                    }
                })
                .await
                .map_err(|err| BackendError::internal(err.to_string()))?;
            }

            if engine_changed {
                self.handoff_music_audio(new_native).await;
            }

            if sync_pref_changed || engine_changed {
                self.handoff_cinema_audio();
            }
            if self.inner.player.read().snapshot.queue.autoplay_radio != config.autoplay_radio {
                self.apply_autoplay(config.autoplay_radio);
            }

            let snap = self.current_snapshot();
            if new_native {
                if (output_changed || engine_changed)
                    && config.wasapi_exclusive
                    && !snap.wasapi_exclusive_active
                {
                    let (en, ja) = exclusive_audio_unavailable_message();
                    self.tell("warn", en, ja);
                }
                self.emit_ws(WsEvent::SignalPath(self.inner.audio.signal_path()));
            }
            self.emit_ws(WsEvent::State(snap));
            Ok(config)
        })
    }
}

impl RytmBackend for LiveBackend {
    // ---------------------------------------------------------------- health & settings

    fn broadcasts_spectrum(&self) -> bool {
        true
    }

    fn app_version(&self) -> String {
        updater::current_version().into()
    }

    fn update_status(&self) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async { Ok(self.inner.update_state.read().clone()) })
    }

    fn update_check(
        &self,
        include_prereleases: Option<bool>,
    ) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async move {
            let _guard = self.inner.update_lock.lock().await;
            let _operation = UpdateOperation(&self.inner.update_state);
            if self.inner.update_state.read().state != "restarting" {
                self.check_update_locked(&InstallTarget::current(false), None, include_prereleases)
                    .await?;
            }
            self.update_status().await
        })
    }

    fn update_apply(
        &self,
        version: Option<String>,
        include_prereleases: Option<bool>,
    ) -> BoxedFut<'_, BackendResult<UpdateStatus>> {
        Box::pin(async move {
            let _guard = self.inner.update_lock.lock().await;
            let _operation = UpdateOperation(&self.inner.update_state);
            if self.inner.update_state.read().state == "restarting" {
                return self.update_status().await;
            }
            let target = InstallTarget::current(false);
            let install = target
                .as_ref()
                .map_err(|error| self.update_failure(BackendError::internal(error.clone())))?;
            install
                .ensure_allowed()
                .map_err(|error| self.update_failure(BackendError::bad_request(error)))?;
            let exit = self
                .inner
                .desktop_signal
                .read()
                .clone()
                .or_else(|| self.inner.web_shutdown.get().cloned())
                .ok_or_else(|| {
                    self.update_failure(BackendError::internal(
                        "Application shutdown is unavailable.",
                    ))
                })?;
            let Some(update) = self
                .check_update_locked(&target, version.as_deref(), include_prereleases)
                .await?
            else {
                return self.update_status().await;
            };
            let staged = updater::stage_and_verify_update(&update, |phase, message| {
                let mut status = self.inner.update_state.write();
                status.state = phase.into();
                status.message = Some(message.into());
            })
            .await
            .map_err(|error| self.update_failure(BackendError::Upstream(error)))?;

            updater::spawn_detached_updater(
                staged,
                install,
                &update,
                RelaunchOptions {
                    portable: self.inner.portable,
                    no_relaunch: false,
                    web: self.inner.web_only,
                },
            )
            .map_err(|error| self.update_failure(BackendError::internal(error)))?;
            {
                let mut status = self.inner.update_state.write();
                status.state = "restarting".into();
                status.message = Some("Verified the update. Restarting UltraFastYT.".into());
            }
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(350)).await;
                exit(DesktopSignal::Quit);
            });
            self.update_status().await
        })
    }

    fn ram_mb(&self) -> BoxedFut<'_, BackendResult<f32>> {
        Box::pin(async { Ok(rytm_win::memory::current_process_ram_mb()) })
    }

    fn can_switch_audio_engine(&self) -> bool {
        !self.inner.web_only && !self.inner.native_gpui_shell.load(Ordering::Acquire)
    }

    fn rustyoutube_compiled(&self) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async { Ok(cfg!(feature = "rustyoutube")) })
    }

    fn get_config(&self) -> BoxedFut<'_, BackendResult<AppConfig>> {
        Box::pin(async {
            let mut cfg = self.inner.config.read().clone();
            cfg.theme = normalize_config_theme(&cfg.theme);
            Ok(cfg)
        })
    }

    fn open_log_folder(&self) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let folder = self.inner.data_dir.join(crate::applog::LOG_DIR_NAME);
            std::fs::create_dir_all(&folder)
                .map_err(|error| BackendError::internal(format!("log folder: {error}")))?;
            open_with_system(&folder.to_string_lossy());
            Ok(())
        })
    }

    fn hardware_diagnosis(&self) -> BoxedFut<'_, BackendResult<HardwareDiagnosis>> {
        Box::pin(async move {
            let data_dir = self.inner.data_dir.clone();
            let host = tokio::task::spawn_blocking(move || {
                let target = rytm_services::sheetsage::default_sheetsage_install_dir();
                let mut host =
                    rytm_win::hardware::probe_host_hardware(target.as_deref().unwrap_or(&data_dir));
                if host.free_disk_mb.is_none() && target.is_some() {
                    host.free_disk_mb =
                        rytm_win::hardware::probe_host_hardware(&data_dir).free_disk_mb;
                }
                host
            })
            .await
            .map_err(|err| BackendError::internal(err.to_string()))?;
            let output = self.current_audio_output_state();
            let (pinned, sheetsage) = {
                let config = self.inner.config.read();
                (config.audio_output_device.clone(), config.sheetsage.clone())
            };
            let status = self.inner.sheetsage.status(&sheetsage).await;
            let mut diag = rytm_core::build_hardware_diagnosis(
                host.os,
                host.arch,
                host.cpu_brand,
                host.logical_cores,
                host.total_ram_mb,
                host.free_disk_mb,
                host.gpus,
                output.devices,
                pinned.as_deref(),
                status,
            );
            diag.sheetsage_status.install_hint = diag
                .sheetsage_install_commands
                .command_for(diag.recommended_sheetsage_tier)
                .to_owned();
            Ok(diag)
        })
    }

    fn apply_hardware_setup(
        &self,
        req: ApplyHardwareSetupRequest,
    ) -> BoxedFut<'_, BackendResult<AppConfig>> {
        let backend = self.clone();
        self.update_config_impl(move |prev| {
            if req.for_device.is_some() {
                let devices = backend.current_audio_output_state().devices;
                let pinned = prev.audio_output_device.as_deref();
                if !req.holds_for(rytm_core::hardware::active_audio_device(&devices, pinned)) {
                    return Err(BackendError::bad_request("output_changed"));
                }
            }
            let force_audio_profile = !req.dismiss_only
                && req.audio_profile.is_some()
                && (!prev.hardware_setup_completed || prev.audio_profile != req.audio_profile);
            let mut config = prev.clone();
            req.apply_to(&mut config);
            Ok((config, force_audio_profile))
        })
    }

    fn update_config(&self, config: AppConfig) -> BoxedFut<'_, BackendResult<AppConfig>> {
        self.update_config_impl(move |_| Ok((config, false)))
    }

    // ------------------------------------------------- theme / wallpaper & axis switching

    fn save_wallpaper_bytes(
        &self,
        bytes: Vec<u8>,
        content_type: String,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            if bytes.is_empty() {
                return Err(BackendError::bad_request("empty wallpaper"));
            }
            if bytes.len() > MAX_WALLPAPER_UPLOAD_BYTES {
                return Err(BackendError::bad_request(format!(
                    "wallpaper too large: {} bytes (max {MAX_WALLPAPER_UPLOAD_BYTES})",
                    bytes.len()
                )));
            }
            let (ext, _) = wallpaper_ext_and_mime_for_content_type(&content_type, &bytes)?;
            let _guard = self.inner.wallpaper_lock.lock();
            let dir = self.inner.data_dir.join("wallpapers");
            write_wallpaper_atomically(&dir, ext, &bytes)?;
            Ok("local".to_string())
        })
    }

    fn save_wallpaper_from_path(&self, _path: String) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(std::future::ready(Err(BackendError::bad_request(
            "local path wallpaper import is disabled",
        ))))
    }

    fn load_wallpaper(&self) -> BoxedFut<'_, BackendResult<(Vec<u8>, String)>> {
        Box::pin(async move {
            let _guard = self.inner.wallpaper_lock.lock();
            let dir = self.inner.data_dir.join("wallpapers");
            const CANDIDATES: [(&str, &str); 6] = [
                ("custom.png", "image/png"),
                ("custom.jpg", "image/jpeg"),
                ("custom.jpeg", "image/jpeg"),
                ("custom.webp", "image/webp"),
                ("custom.gif", "image/gif"),
                ("custom.avif", "image/avif"),
            ];
            for (name, mime) in CANDIDATES {
                let path = dir.join(name);
                if path.is_file() {
                    let bytes = std::fs::read(&path).map_err(|err| {
                        BackendError::internal(format!("failed to read wallpaper: {err}"))
                    })?;
                    return Ok((bytes, mime.to_string()));
                }
            }
            Err(BackendError::not_found("no wallpaper stored"))
        })
    }

    fn delete_wallpaper(&self) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let _guard = self.inner.wallpaper_lock.lock();
            let dir = self.inner.data_dir.join("wallpapers");
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        if name.starts_with("custom.") {
                            if let Err(err) = std::fs::remove_file(&path) {
                                if err.kind() != std::io::ErrorKind::NotFound {
                                    return Err(BackendError::internal(format!(
                                        "failed to delete wallpaper: {err}"
                                    )));
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })
    }

    fn switch_axis(&self, axis: AppAxis) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { self.switch_axis(axis).await })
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
            let _guard = self.inner.auth_op_lock.lock().await;
            self.inner.auth_epoch.fetch_add(1, Ordering::AcqRel);
            if let Err(err) = rytm_win::dpapi::delete_encrypted_session(&self.inner.data_dir) {
                tracing::warn!(error = %err, "failed to delete DPAPI session file during sign-out");
            }
            self.apply_auth_session(None);
            self.innertube().set_premium(false);
            let signed_out = AccountStatus::default();
            *self.inner.account_status.write() = signed_out.clone();
            if let Some(tx) = self.inner.desktop_signal.read().clone() {
                tx(DesktopSignal::ClearAuthWebView);
            }
            self.emit_ws(WsEvent::Auth(signed_out.clone()));
            self.tell(
                "info",
                "Signed out of YouTube Music.",
                "YouTube Music からログアウトしました。",
            );
            Ok(signed_out)
        })
    }

    fn music_cloud_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            let it = self.innertube();
            if !it.is_authenticated() {
                return Ok(Vec::new());
            }
            let mut tracks = it.music.library_liked().await.map_err(map_innertube_err)?;
            self.hydrate_tracks(&mut tracks);
            for track in &mut tracks {
                track.is_liked = true;
            }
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
        Box::pin(async move { self.fetch_music_home_cached().await })
    }

    fn music_home_personal(&self) -> BoxedFut<'_, BackendResult<Vec<rytm_core::MusicHomeSection>>> {
        Box::pin(self.personal_shelves())
    }

    fn hidden_recommendations(&self) -> BoxedFut<'_, BackendResult<Vec<HiddenRecommendation>>> {
        Box::pin(async move { self.inner.db.hidden_recommendations().map_err(map_db_err) })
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
            let _write = self.inner.recommendation_write.lock();
            if self
                .inner
                .db
                .set_recommendation_hidden(&track, hidden)
                .map_err(map_db_err)?
            {
                self.emit_ws(WsEvent::RecommendationChanged { track, hidden });
            }
            Ok(())
        })
    }

    fn music_charts(&self, country: String) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        Box::pin(async move { self.fetch_charts_cached(country, None, None).await })
    }

    fn music_genre_charts(
        &self,
        country: String,
        genre: String,
        genre_params: Option<String>,
    ) -> BoxedFut<'_, BackendResult<MusicChartsData>> {
        Box::pin(async move {
            self.fetch_charts_cached(country, Some(genre), genre_params)
                .await
        })
    }

    fn music_search(
        &self,
        query: String,
        filter: String,
    ) -> BoxedFut<'_, BackendResult<MusicSearchResults>> {
        Box::pin(async move { self.catalog_search(&query, &filter).await })
    }

    fn music_artist(
        &self,
        id: Option<String>,
        name: Option<String>,
    ) -> BoxedFut<'_, BackendResult<ArtistPage>> {
        Box::pin(async move { self.catalog_artist(id, name).await })
    }

    fn music_artist_releases(
        &self,
        more: CatalogMore,
    ) -> BoxedFut<'_, BackendResult<Vec<CatalogCard>>> {
        Box::pin(async move { self.catalog_releases(more).await })
    }

    fn music_album(&self, id: String) -> BoxedFut<'_, BackendResult<AlbumPage>> {
        Box::pin(async move { self.catalog_album(&id).await })
    }

    fn begin_pick(&self) -> u64 {
        self.inner.picks.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn start_radio(&self, track: Track) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(self.play_radio(track))
    }

    fn set_autoplay(&self, on: bool) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move { self.switch_autoplay(on) })
    }

    fn music_radio(&self, id: String) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move {
            let mut tracks = self
                .innertube()
                .music_radio(&id)
                .await
                .map_err(map_innertube_err)?;
            self.filter_unplayable_tracks(&mut tracks);
            self.hydrate_tracks(&mut tracks);
            Ok(tracks)
        })
    }

    fn music_playlist(&self, id: String) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            if let Ok(Some(local)) = self.inner.db.get_playlist(&id) {
                return Ok(local);
            }
            let bare = id.trim().strip_prefix("VL").unwrap_or(id.trim());
            if bare.starts_with("MPRE") {
                return self.catalog_album_playlist(bare).await;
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

    fn music_discover(
        &self,
        mode: String,
        mood: Option<String>,
        new_artists_only: bool,
        reroll: u64,
    ) -> BoxedFut<'_, BackendResult<DiscoveryFeed>> {
        Box::pin(async move {
            let norm_mode = normalize_discover_mode(&mode);
            let filter_new_artists = new_artists_only || norm_mode == "new_artists";

            let known = self.inner.db.known_music(500).unwrap_or_default();

            let mut seeds: Vec<Track> = Vec::new();
            let mut seen_seed_ids: HashSet<String> = HashSet::new();
            let plays = self.inner.db.recent_plays(24).unwrap_or_default();
            for t in plays
                .into_iter()
                .map(|play| play.track)
                .chain(self.inner.db.list_liked().unwrap_or_default())
            {
                if !t.id.starts_with("local:") && seen_seed_ids.insert(t.id.clone()) {
                    seeds.push(t);
                    if seeds.len() >= 12 {
                        break;
                    }
                }
            }
            if !seeds.is_empty() {
                let shift = (reroll as usize) % seeds.len();
                seeds.rotate_left(shift);
            }
            let top_artist = seeds
                .first()
                .map(|t| t.artist.trim().to_string())
                .filter(|s| !s.is_empty());
            seeds.truncate(3);

            let mood_clean = mood.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            let (canon_mood, mut queries) = mood_search_queries(mood_clean.as_deref());
            if norm_mode == "taste_bridge" {
                if let Some(artist) = top_artist {
                    let mood_kw = if canon_mood == "all" {
                        "similar artists"
                    } else {
                        canon_mood
                    };
                    queries.insert(0, format!("{artist} {mood_kw}"));
                }
            }

            let it = self.innertube();
            let mut radio_set = tokio::task::JoinSet::new();
            for seed in seeds {
                let client = it.clone();
                let seed_id = seed.id.clone();
                let seed_title = seed.title.clone();
                let seed_artist = seed.artist.clone();
                let reason = if norm_mode == "taste_bridge" {
                    format!("Taste Bridge from {seed_artist}")
                } else {
                    format!("Because you listened to {seed_title}")
                };
                radio_set.spawn(async move {
                    let tracks = client.music_radio(&seed_id).await.unwrap_or_default();
                    (tracks, reason, Some(seed_artist))
                });
            }

            let mut search_set = tokio::task::JoinSet::new();
            let mood_label = mood_clean.clone().unwrap_or_else(|| canon_mood.to_string());
            for q in queries.into_iter().take(3) {
                let client = it.clone();
                let reason = if canon_mood == "all" {
                    "Fresh discovery radar".to_string()
                } else {
                    format!("Fresh {mood_label} discovery")
                };
                let label = Some(mood_label.clone());
                search_set.spawn(async move {
                    let res = client.music_search(&q).await.unwrap_or_default();
                    (res.tracks, reason, label)
                });
            }

            let mixes_fut = it.music_explore_mixes(mood_clean.as_deref());

            let (raw_mixes_res, radio_batches, search_batches) = tokio::join!(
                mixes_fut,
                async {
                    let mut out = Vec::new();
                    while let Some(res) = radio_set.join_next().await {
                        if let Ok(batch) = res {
                            out.push(batch);
                        }
                    }
                    out
                },
                async {
                    let mut out = Vec::new();
                    while let Some(res) = search_set.join_next().await {
                        if let Ok(batch) = res {
                            out.push(batch);
                        }
                    }
                    out
                }
            );

            let raw_mixes = raw_mixes_res.unwrap_or_default();
            let mixes = self
                .build_popular_mixes(raw_mixes, &known, canon_mood)
                .await;

            let hidden = self
                .inner
                .db
                .hidden_recommendation_ids()
                .map_err(map_db_err)?;
            let mut seen_candidates: HashSet<RecordingKey> = HashSet::new();
            let mut excluded_known_count = 0usize;
            let mut discovered: Vec<DiscoveryTrack> = Vec::new();

            for (tracks, reason, seed_label) in
                radio_batches.into_iter().chain(search_batches.into_iter())
            {
                for mut track in tracks {
                    if track.id.trim().is_empty()
                        || hidden.contains(&track.id)
                        || !seen_candidates.insert(RecordingKey::of(&track))
                    {
                        continue;
                    }
                    if known.contains(&track) {
                        excluded_known_count += 1;
                        continue;
                    }
                    let is_new_artist = known.is_new_artist(&track);
                    if filter_new_artists && !is_new_artist {
                        continue;
                    }
                    self.hydrate_track(&mut track);
                    discovered.push(DiscoveryTrack {
                        track,
                        reason: reason.clone(),
                        is_new_artist,
                        seed_label: seed_label.clone(),
                    });
                }
            }

            let shuffle_seed = reroll
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add(discovered.len() as u64);
            deterministic_shuffle(&mut discovered, shuffle_seed);
            discovered.truncate(24);

            Ok(DiscoveryFeed {
                mode: norm_mode.to_string(),
                mood: mood_clean,
                excluded_known_count,
                tracks: discovered,
                mixes,
            })
        })
    }

    fn music_mixes(
        &self,
        mood: Option<String>,
        _country: String,
    ) -> BoxedFut<'_, BackendResult<Vec<PopularMix>>> {
        Box::pin(async move {
            let mood_clean = mood.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            let (canon_mood, _) = mood_search_queries(mood_clean.as_deref());
            let known = self.inner.db.known_music(500).unwrap_or_default();
            let raw_mixes = self
                .innertube()
                .music_explore_mixes(mood_clean.as_deref())
                .await
                .map_err(map_innertube_err)?;
            Ok(self
                .build_popular_mixes(raw_mixes, &known, canon_mood)
                .await)
        })
    }

    // ---------------------------------------------------------------- youtube axis

    fn youtube_home(&self, hide_shorts: bool) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            #[cfg(feature = "rustyoutube")]
            {
                let mut home = self
                    .innertube()
                    .youtube_home(hide_shorts)
                    .await
                    .map_err(map_innertube_err)?;
                if hide_shorts {
                    for section in &mut home.sections {
                        let items = std::mem::take(&mut section.items);
                        section.items = rytm_core::filter_shorts(items, true);
                    }
                    home.sections.retain(|s| !s.items.is_empty());
                }
                Ok(home)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = hide_shorts;
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

    fn youtube_home_continuation(
        &self,
        token: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<YouTubeHomeData>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            if token.trim().is_empty() {
                return Err(BackendError::bad_request("empty continuation token"));
            }
            #[cfg(feature = "rustyoutube")]
            {
                let mut home = self
                    .innertube()
                    .youtube_home_continuation(&token, hide_shorts)
                    .await
                    .map_err(map_innertube_err)?;
                if hide_shorts {
                    for section in &mut home.sections {
                        let items = std::mem::take(&mut section.items);
                        section.items = rytm_core::filter_shorts(items, true);
                    }
                    home.sections.retain(|s| !s.items.is_empty());
                }
                Ok(home)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = (token, hide_shorts);
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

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
                let mut details = self
                    .innertube()
                    .youtube_video_details(&id)
                    .await
                    .map_err(map_innertube_err)?;
                let hide_shorts = self.inner.config.read().hide_shorts;
                details.related = rytm_core::filter_shorts(details.related, hide_shorts);
                self.note_video_details(&details);
                Ok(details)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = id;
                Err(BackendError::YoutubeDisabled)
            }
        })
    }

    fn youtube_streams(&self, id: String) -> BoxedFut<'_, BackendResult<VideoStreamCatalog>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let innertube = self.innertube();
            innertube.forget_bot_check(SAME_CLICK);
            innertube
                .resolve_video_catalog(&id)
                .await
                .map_err(|error| self.stream_error(error))
        })
    }

    fn youtube_captions(
        &self,
        id: String,
        lang: Option<String>,
    ) -> BoxedFut<'_, BackendResult<String>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            self.innertube()
                .fetch_captions_vtt(&id, lang.as_deref())
                .await
                .map_err(map_innertube_err)
        })
    }

    fn youtube_talk_translate_status(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let endpoint = self.inner.config.read().talk_translate.endpoint.clone();
            Ok(self.inner.talk_translate.status(Some(&endpoint)).await)
        })
    }

    fn youtube_talk_translate_start(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let endpoint = self.inner.config.read().talk_translate.endpoint.clone();
            self.inner
                .talk_translate
                .start(Some(&endpoint))
                .await
                .map_err(BackendError::bad_request)
        })
    }

    fn youtube_talk_translate_stop(&self) -> BoxedFut<'_, BackendResult<TalkTranslateStatus>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let endpoint = self.inner.config.read().talk_translate.endpoint.clone();
            Ok(self.inner.talk_translate.stop(Some(&endpoint)).await)
        })
    }

    fn youtube_talk_translate(
        &self,
        req: TalkTranslateRequest,
    ) -> BoxedFut<'_, BackendResult<TalkTranslateResponse>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let endpoint = self.inner.config.read().talk_translate.endpoint.clone();
            self.inner
                .talk_translate
                .translate(Some(&endpoint), req)
                .await
                .map_err(BackendError::Upstream)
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
            self.inner
                .db
                .upsert_subscription(&sub)
                .map_err(map_db_err)?;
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
                let hide_shorts = self.inner.config.read().hide_shorts;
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
                        Ok(cloud) => {
                            return Ok(rytm_core::filter_shorts(
                                merge_videos_dedup(cloud, items),
                                hide_shorts,
                            ));
                        }
                        Err(err) => {
                            tracing::debug!(
                                error = %err,
                                "authenticated YouTube subscriptions feed failed; falling back to local RSS"
                            );
                        }
                    }
                }
                Ok(rytm_core::filter_shorts(items, hide_shorts))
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

    fn youtube_comments(
        &self,
        id: String,
        limit: usize,
    ) -> BoxedFut<'_, BackendResult<Vec<YouTubeComment>>> {
        Box::pin(async move {
            let trimmed = id.trim().to_string();
            if trimmed.is_empty() {
                return Err(BackendError::bad_request("video id must not be empty"));
            }
            #[cfg(feature = "rustyoutube")]
            {
                self.ensure_youtube_enabled()?;
                let clamped = limit.clamp(1, 100);
                self.innertube()
                    .youtube_video_comments(&trimmed, clamped)
                    .await
                    .map_err(map_innertube_err)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = limit;
                Ok(Vec::new())
            }
        })
    }

    fn youtube_channel_videos(
        &self,
        channel_id: String,
        hide_shorts: bool,
    ) -> BoxedFut<'_, BackendResult<ChannelVideosPage>> {
        Box::pin(async move {
            let trimmed = channel_id.trim().to_string();
            if trimmed.is_empty() {
                return Err(BackendError::bad_request("channel_id must not be empty"));
            }
            #[cfg(feature = "rustyoutube")]
            {
                self.ensure_youtube_enabled()?;
                self.innertube()
                    .youtube_channel_videos(&trimmed, hide_shorts)
                    .await
                    .map_err(map_innertube_err)
            }
            #[cfg(not(feature = "rustyoutube"))]
            {
                let _ = hide_shorts;
                Ok(ChannelVideosPage {
                    channel_id: trimmed,
                    ..Default::default()
                })
            }
        })
    }

    fn youtube_continue_watching(&self) -> BoxedFut<'_, BackendResult<Vec<(VideoItem, u64)>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            self.inner.db.continue_watching(200).map_err(map_db_err)
        })
    }

    fn youtube_list_progress(&self) -> BoxedFut<'_, BackendResult<Vec<VideoProgressItem>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let rows = self.inner.db.list_video_progress(200).map_err(map_db_err)?;
            Ok(rows
                .into_iter()
                .map(|row| VideoProgressItem {
                    video_id: row.video_id,
                    position_ms: row.position_ms,
                    duration_ms: row.duration_ms,
                    updated_at: row.updated_at,
                })
                .collect())
        })
    }

    fn youtube_save_progress(
        &self,
        video_id: String,
        position_ms: u64,
        duration_ms: u64,
    ) -> BoxedFut<'_, BackendResult<Option<VideoProgressItem>>> {
        Box::pin(async move {
            self.ensure_youtube_enabled()?;
            let mut state = self.inner.resume_persistence.lock();
            let id = video_id.trim();
            let session = self.inner.active_video_seq.load(Ordering::Acquire);
            if position_ms > 0 && state.ignore_video_progress(id, session) {
                return Ok(None);
            }
            let row = self
                .inner
                .db
                .upsert_video_progress(id, position_ms, duration_ms)
                .map_err(map_db_err)?;
            if position_ms == 0
                && self
                    .inner
                    .player
                    .read()
                    .snapshot
                    .current_video
                    .as_ref()
                    .is_some_and(|v| v.id == id)
            {
                state.dismissed_video_session = Some((id.to_owned(), session));
            }
            Ok(row.map(|r| VideoProgressItem {
                video_id: r.video_id,
                position_ms: r.position_ms,
                duration_ms: r.duration_ms,
                updated_at: r.updated_at,
            }))
        })
    }

    // ---------------------------------------------------------------- audio output devices

    fn audio_devices(&self) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        Box::pin(async { Ok(self.current_audio_output_state()) })
    }

    fn retry_audio_output(&self) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        let backend = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                backend.retry_current_output();
                backend.current_audio_output_state()
            })
            .await
            .map_err(|err| BackendError::internal(format!("retry audio output: {err}")))
        })
    }

    fn set_audio_output(
        &self,
        device_id: Option<String>,
        exclusive: bool,
    ) -> BoxedFut<'_, BackendResult<AudioOutputState>> {
        Box::pin(async move {
            let normalized_id =
                rytm_core::config::normalize_output_device(device_id.as_deref()).map(str::to_owned);
            let _change = self.inner.output_change.lock();
            let previous_pin = {
                let _save = self.inner.config_save_lock.lock();
                let mut next = self.inner.config.read().clone();
                next.audio_output_device.clone_from(&normalized_id);
                next.wasapi_exclusive = exclusive;
                self.inner.config_manager.save(&next).map_err(|e| {
                    BackendError::internal(format!("failed to save audio output: {e}"))
                })?;
                let mut cfg = self.inner.config.write();
                next.eq = cfg.eq.clone();
                std::mem::replace(&mut *cfg, next).audio_output_device
            };

            if self.should_use_native_audio() {
                let audio = &self.inner.audio;
                let (cur_id, _, cur_excl) = audio.active_output_info();
                let same_device = previous_pin == normalized_id
                    && normalized_id
                        .as_ref()
                        .is_none_or(|id| cur_id.as_ref() == Some(id));
                if !same_device || cur_excl != exclusive || audio.output_unavailable() {
                    self.apply_audio_choice(
                        normalized_id.clone(),
                        exclusive,
                        previous_pin != normalized_id,
                    )
                    .map_err(|e| {
                        BackendError::internal(format!("audio output switch failed: {e}"))
                    })?;
                }
            }

            self.inner.output_revision.fetch_add(1, Ordering::Release);
            let state = self.current_audio_output_state();
            if exclusive && !state.exclusive_active && self.should_use_native_audio() {
                let (en, ja) = exclusive_audio_unavailable_message();
                self.tell("warn", en, ja);
            }
            let snap = self.current_snapshot();
            if self.should_use_native_audio() {
                self.emit_ws(WsEvent::SignalPath(self.inner.audio.signal_path()));
            }
            self.emit_ws(WsEvent::State(snap));
            Ok(state)
        })
    }

    // ---------------------------------------------------------------- player / queue / handoff

    fn snapshot(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async { Ok(self.current_snapshot()) })
    }

    fn copilot_snapshot(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async { Ok(self.copilot_readings()) })
    }

    fn play(&self, request: PlayRequest) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let pick = (request.append_queue != Some(true)).then(|| self.begin_pick());
            let mut request = request;
            resolve_play_link(&mut request)?;
            let target_axis = request.axis.unwrap_or_else(|| {
                if request.video.is_some() {
                    AppAxis::YouTube
                } else {
                    AppAxis::Music
                }
            });

            if target_axis == AppAxis::YouTube {
                self.ensure_youtube_enabled()?;

                let video = if let Some(v) = request.video {
                    v
                } else if let Some(vid) = request.video_id {
                    #[cfg(feature = "rustyoutube")]
                    {
                        let current = self.begin_link_lookup();
                        let header = tokio::time::timeout(
                            Duration::from_millis(1500),
                            self.innertube().youtube.video_header(&vid),
                        )
                        .await;
                        if !current() {
                            return Ok(self.current_snapshot());
                        }
                        match header {
                            Ok(Ok(details))
                                if details.video.id == vid && !details.video.title.is_empty() =>
                            {
                                self.note_video_details(&details);
                                details.video
                            }
                            _ => fallback_video(&vid),
                        }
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
                self.checkpoint_playback(Checkpoint::Boundary);
                let thumb = (!video.thumbnail_url.is_empty()).then(|| video.thumbnail_url.clone());

                self.expect_sponsors_of(&video_id);
                self.innertube().forget_bot_check(Duration::ZERO);
                // The engine may have gone over to the next song by itself a moment ago, and then
                // it no longer has the sound of this one.
                self.invalidate_gapless_standby();
                self.handle_gapless_promotions();

                if self.should_use_synced_cinema_audio() {
                    let metrics = self.inner.audio.snapshot_metrics();
                    let already_carrying = self.inner.audio.is_carrying(&video_id)
                        && matches!(
                            metrics.status,
                            PlaybackStatus::Playing
                                | PlaybackStatus::Paused
                                | PlaybackStatus::Loading
                        );

                    if already_carrying {
                        self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel);
                        self.inner
                            .pending_pause_while_loading
                            .store(false, Ordering::Release);
                        if let Some(pos) = request.position_ms
                            && pos.abs_diff(metrics.position_ms) > 250
                        {
                            self.inner.audio.seek_ms(pos);
                        }
                        if metrics.status == PlaybackStatus::Paused {
                            self.inner.audio.set_sleep_fade_gain(1.0);
                            self.inner.audio.resume();
                        }
                        *self.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
                        *self.inner.audio_media_id.write() = Some(video_id.clone());
                        self.bump_sync_epoch();
                        {
                            let mut player = self.inner.player.write();
                            let keep_track = player
                                .snapshot
                                .current_track
                                .as_ref()
                                .is_some_and(|t| t.id == video_id);
                            player.switch_axis_preserve_session(
                                AppAxis::YouTube,
                                Some(video),
                                None,
                                keep_track,
                            );
                            if let Some(pos) = request.position_ms {
                                player.seek(pos);
                            } else {
                                player.snapshot.position_ms = metrics.position_ms;
                            }
                            player.set_status(PlaybackStatus::Playing);
                        }
                    } else {
                        self.start_youtube_synced_audio(
                            video,
                            request.position_ms,
                            false,
                            CinemaStart::Select,
                        );
                    }
                } else {
                    self.inner
                        .consecutive_skip_failures
                        .store(0, Ordering::Release);
                    self.inner
                        .pending_pause_while_loading
                        .store(false, Ordering::Release);
                    self.inner.play_generation.fetch_add(1, Ordering::AcqRel);
                    self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel);
                    self.inner.audio.stop();
                    *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
                    self.invalidate_gapless_standby();
                    *self.inner.audio_media_id.write() = None;
                    *self.inner.video_mode.write() = Some(CinemaVideoMode::MuxedBrowser);
                    self.bump_sync_epoch();

                    let chart_meta = (
                        video.title.clone(),
                        video.channel.clone(),
                        video.duration_ms,
                    );
                    {
                        let mut player = self.inner.player.write();
                        player.play_video(video);
                        if let Some(pos) = request.position_ms {
                            player.seek(pos);
                        }
                        player.set_status(PlaybackStatus::Playing);
                        player.snapshot.codec_info = "Cinema Video".to_string();
                    }
                    self.spawn_audio_cache_lookup(video_id.clone());
                    self.check_current_chart(
                        video_id.clone(),
                        chart_meta.0,
                        chart_meta.1,
                        chart_meta.2,
                    );
                }

                self.spawn_palette_update(video_id.clone(), thumb);
                self.spawn_sponsor_prefetch(video_id, AppAxis::YouTube);

                let snap = self.current_snapshot();
                self.refresh_smtc_state(&snap);
                self.maybe_update_discord(&snap);
                self.emit_ws(WsEvent::State(snap.clone()));
                if snap.video_mode == Some(CinemaVideoMode::SyncedNative) {
                    let mut frame = self.inner.audio.sync_clock();
                    frame.sync_epoch = snap.sync_epoch;
                    self.emit_ws(WsEvent::VideoSync(frame));
                }
                return Ok(snap);
            }

            // Music axis playback.
            let mut track = if let Some(track) = request.track {
                track
            } else if let Some(id) = request.video_id {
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
                if let Some(track) = existing {
                    track
                } else if rytm_innertube::url_parser::is_video_id(&id) {
                    let current = self.begin_link_lookup();
                    let metadata = tokio::time::timeout(
                        Duration::from_millis(1500),
                        self.innertube().music.track_details(&id),
                    )
                    .await;
                    if !current() {
                        return Ok(self.current_snapshot());
                    }
                    metadata
                        .ok()
                        .and_then(Result::ok)
                        .flatten()
                        .unwrap_or_else(|| fallback_track(&id))
                } else {
                    fallback_track(&id)
                }
            } else if let Some(current) = self.inner.player.read().snapshot.current_track.clone() {
                current
            } else {
                return Err(BackendError::bad_request(
                    "play requires `track`, `video`, or `video_id`",
                ));
            };

            self.hydrate_track(&mut track);
            if track.source == MediaSource::Local && track.local_path.is_none() {
                return Err(BackendError::bad_request(
                    "local track is missing its file path; re-like or re-add from disk",
                ));
            }
            let start_pos = request.position_ms;

            let has_current = self.inner.player.read().snapshot.current_track.is_some();
            if request.append_queue == Some(true) && has_current {
                self.edit_music_queue(|player| player.enqueue(track));
                self.persist_queue_best_effort();
                let snap = self.current_snapshot();
                self.emit_ws(WsEvent::State(snap.clone()));
                return Ok(snap);
            }

            self.checkpoint_playback(Checkpoint::Boundary);
            self.change_song(By::Listener, |player| {
                if pick.is_some_and(|pick| !self.is_latest_pick(pick)) {
                    return None;
                }
                player.play_track(track.clone());
                let position_ms = player.preview_seek_effective(start_pos.unwrap_or(0));
                Some(Turn::Start(track, position_ms))
            })
            .await;
            Ok(self.current_snapshot())
        })
    }

    fn pause(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { Ok(self.pause_playback(None)) })
    }

    fn pause_video(&self, video_id: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { Ok(self.pause_playback(Some(&video_id))) })
    }

    fn resume(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            self.inner
                .pending_pause_while_loading
                .store(false, Ordering::Release);
            self.inner
                .consecutive_skip_failures
                .store(0, Ordering::Release);

            let (axis, has_track, current_video, session, generation) = {
                let player = self.inner.player.read();
                (
                    player.snapshot.axis,
                    player.snapshot.current_track.is_some(),
                    player.snapshot.current_video.clone(),
                    self.inner.active_video_seq.load(Ordering::Acquire),
                    self.inner.play_generation.load(Ordering::Acquire),
                )
            };

            if self.is_native_playback_active(axis)
                || (axis == AppAxis::YouTube
                    && self.should_use_native_audio()
                    && self.inner.video_mode.read().is_none()
                    && has_track)
            {
                self.inner.audio.set_sleep_fade_gain(1.0);
                let metrics = self.inner.audio.snapshot_metrics();
                match metrics.status {
                    PlaybackStatus::Paused => {
                        let mut player = self.inner.player.write();
                        self.inner.audio.resume();
                        player.set_status(PlaybackStatus::Playing);
                    }
                    PlaybackStatus::Playing | PlaybackStatus::Loading => {
                        self.inner
                            .player
                            .write()
                            .set_status(PlaybackStatus::Playing);
                    }
                    PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
                        if let Some(confirmed) = metrics.seek_rollback_ms {
                            if !self.apply_seek_rollback(generation, confirmed) {
                                return Ok(self.current_snapshot());
                            }
                            self.checkpoint_playback(Checkpoint::Seek {
                                position_ms: confirmed,
                                generation,
                            });
                        }
                        let mode = *self.inner.video_mode.read();
                        if let Some(video) =
                            current_video.filter(|_| mode == Some(CinemaVideoMode::SyncedNative))
                        {
                            self.start_youtube_synced_audio(
                                video,
                                None,
                                false,
                                CinemaStart::Reopen {
                                    session,
                                    repeat: false,
                                },
                            );
                        } else if axis == AppAxis::Music || mode.is_none() {
                            let turn = self.take_turn(By::ListenerOn(generation), |player| {
                                let track = player.snapshot.current_track.clone()?;
                                Some(Turn::Start(track, player.snapshot.position_ms))
                            });
                            if let Some(turn) = turn {
                                self.follow(turn).await;
                            }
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
            if snap.axis == AppAxis::YouTube
                && snap.video_mode == Some(CinemaVideoMode::SyncedNative)
            {
                let mut frame = self.inner.audio.sync_clock();
                frame.sync_epoch = snap.sync_epoch;
                self.emit_ws(WsEvent::VideoSync(frame));
            }
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn next(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            if self.current_axis() == AppAxis::Music {
                self.next_song().await;
            }
            Ok(self.current_snapshot())
        })
    }

    fn prev(&self) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            if self.current_axis() == AppAxis::Music {
                self.previous_song().await;
            }
            Ok(self.current_snapshot())
        })
    }

    fn play_queue_index_at(
        &self,
        index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let len = {
                let player = self.inner.player.read();
                if revision.is_some_and(|r| r != player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                player.queue_len()
            };
            if index >= len {
                return Err(BackendError::bad_request(format!(
                    "queue index {index} out of bounds"
                )));
            }

            let pick = self.begin_pick();
            self.checkpoint_playback(Checkpoint::Boundary);
            let mut outdated = false;
            self.change_song(By::Listener, |player| {
                if !self.is_latest_pick(pick) {
                    return None;
                }
                outdated = index >= player.queue_len()
                    || revision.is_some_and(|r| r != player.snapshot.queue.revision);
                if outdated {
                    return None;
                }
                let track = player.jump_to_index(index)?;
                Some(Turn::Start(track, 0))
            })
            .await;
            if outdated {
                return Err(BackendError::bad_request("queue_changed"));
            }
            Ok(self.current_snapshot())
        })
    }

    fn seek(&self, position_ms: u64) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            let native = self.should_use_native_audio();
            let song = || {
                let player = self.inner.player.read();
                player
                    .snapshot
                    .current_track
                    .as_ref()
                    .map(|track| track.id.clone())
            };
            let (effective_ms, generation, again) = {
                let mut gapless = self.inner.gapless_state.lock();
                self.inner.audio.cancel_next();
                let shown = song();
                if self.apply_gapless_promotions(&mut gapless) && song() != shown {
                    // The song that was on screen is over, and the next one plays from its start.
                    drop(gapless);
                    return Ok(self.publish_state());
                }
                // One step under the player lock: another song could have the engine right after.
                let mut player = self.inner.player.write();
                let effective_ms = player.seek_effective(position_ms);
                let axis = player.snapshot.axis;
                let mut again = None;
                if native && self.native_audio_carries(axis) {
                    self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
                    gapless.reset();
                    if self.inner.audio.seek_ms(effective_ms) == MediaSeekResult::Stopped {
                        again = self.give_player_again(&mut player);
                    }
                } else if axis == AppAxis::Music {
                    self.bump_sync_epoch();
                }
                (
                    effective_ms,
                    self.inner.play_generation.load(Ordering::Acquire),
                    again,
                )
            };
            self.on_music_seek(effective_ms);
            if let Some(again) = again {
                match again {
                    Again::Song(turn) => self.go_on(turn).await,
                    Again::Video(turn) => self.load_video(turn),
                }
                return Ok(self.publish_state());
            }
            self.checkpoint_playback(Checkpoint::Seek {
                position_ms: effective_ms,
                generation,
            });
            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            *self.inner.last_discord.lock() = DiscordSyncKey::default();
            self.maybe_update_discord(&snap);
            if snap.axis == AppAxis::YouTube
                && snap.video_mode == Some(CinemaVideoMode::SyncedNative)
            {
                let mut frame = self.inner.audio.sync_clock();
                frame.sync_epoch = snap.sync_epoch;
                frame.media_pts_ms = snap.position_ms;
                self.emit_ws(WsEvent::VideoSync(frame));
            }
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn sync_position(&self, request: SyncPositionRequest) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            if self.should_use_browser_audio()
                && self.inner.player.write().snapshot.sync_browser_position(
                    request.position_ms,
                    request.duration_ms,
                    request.buffered_ms,
                    request.is_playing,
                )
            {
                let snap = self.current_snapshot();
                self.refresh_smtc_state(&snap);
                self.maybe_update_discord(&snap);
                self.emit_ws(WsEvent::State(snap));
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
            {
                let mut player = self.inner.player.write();
                if let Some(v) = volume {
                    if !v.is_finite() {
                        return Err(BackendError::bad_request("volume must be finite"));
                    }
                    player.set_volume(v);
                    self.inner.audio.set_volume(v);
                }
                if let Some(m) = muted {
                    player.set_muted(m);
                    self.inner.audio.set_muted(m);
                }
                if let Some(rate) = playback_rate {
                    let clamped = rytm_core::state::clamp_playback_rate(rate);
                    player.snapshot.playback_rate = clamped;
                    self.inner.audio.set_playback_rate(clamped);
                }
            }
            let snap = self.current_snapshot();
            if playback_rate.is_some()
                && snap.axis == AppAxis::YouTube
                && snap.video_mode == Some(CinemaVideoMode::SyncedNative)
            {
                let mut frame = self.inner.audio.sync_clock();
                frame.sync_epoch = snap.sync_epoch;
                self.emit_ws(WsEvent::VideoSync(frame));
            }
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    fn set_eq(&self, eq: EqSettings) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move { self.manual_eq(eq) })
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
                            let a = player.snapshot.ab_loop.map(|(old_a, _)| old_a).unwrap_or(0);
                            player.set_ab_loop(Some((a, b)));
                        }
                        (None, None) => {}
                    }
                }
            }
            self.invalidate_gapless_standby();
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
            let picked = request.play_now == Some(true) && !request.tracks.is_empty();
            let pick = request
                .pick
                .or_else(|| picked.then(|| self.begin_pick()))
                .filter(|_| picked);
            let superseded = || pick.is_some_and(|pick| !self.is_latest_pick(pick));
            if superseded() {
                return self.get_queue().await;
            }
            if picked {
                self.checkpoint_playback(Checkpoint::Boundary);
            }
            self.hydrate_tracks(&mut request.tracks);
            if let Some(on) = request.autoplay_radio {
                self.switch_autoplay(on)?;
            }
            let set_order = |player: &mut PlayerEngineState| {
                if let Some(shuffle) = request.shuffle {
                    player.set_shuffle(shuffle);
                }
                if let Some(repeat) = request.repeat {
                    player.set_repeat(repeat);
                }
            };
            if picked {
                self.change_song(By::Listener, |player| {
                    if superseded() {
                        return None;
                    }
                    set_order(player);
                    let start = request
                        .start_index
                        .unwrap_or_else(|| player.opening_index(request.tracks.len()));
                    let track = player.replace_queue(request.tracks, start)?;
                    Some(Turn::Start(track, 0))
                })
                .await;
                return self.get_queue().await;
            }
            self.edit_music_queue(|player| {
                set_order(player);
                for track in request.tracks {
                    player.enqueue(track);
                }
            });

            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn play_next(&self, mut track: Track) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            self.hydrate_tracks(std::slice::from_mut(&mut track));
            self.edit_music_queue(|player| player.enqueue_next(track));
            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn reorder_queue_at(
        &self,
        from_index: usize,
        to_index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            if revision.is_some_and(|r| r != self.inner.player.read().snapshot.queue.revision) {
                return Err(BackendError::bad_request("queue_changed"));
            }
            let (ok, len) = self.edit_music_queue(|player| {
                if revision.is_some_and(|r| r != player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                let ok = player.reorder_queue(from_index, to_index);
                Ok((ok, player.queue_len()))
            })?;
            if !ok && (from_index >= len || to_index >= len) {
                return Err(BackendError::bad_request(format!(
                    "queue reorder out of range: {from_index} -> {to_index} (len {len})"
                )));
            }
            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn remove_queue_item_at(
        &self,
        index: usize,
        revision: Option<u64>,
    ) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            if revision.is_some_and(|r| r != self.inner.player.read().snapshot.queue.revision) {
                return Err(BackendError::bad_request("queue_changed"));
            }
            let native = self.should_use_native_audio();
            let (removed, was_current, turn) = self.edit_music_queue(|player| {
                if revision.is_some_and(|r| r != player.snapshot.queue.revision) {
                    return Err(BackendError::bad_request("queue_changed"));
                }
                let music_selected = player.snapshot.current_video.is_none()
                    || self.inner.video_mode.read().is_none();
                let prev_status = player.snapshot.status.clone();
                let prev_pos = player.snapshot.position_ms;
                let prev_dur = player.snapshot.duration_ms;
                let prev_ab = player.snapshot.ab_loop;
                let was_cur = player.current_index() == Some(index);
                let ok = player.remove_queue_item(index);
                if ok && !music_selected {
                    player.snapshot.status = prev_status;
                    player.snapshot.position_ms = prev_pos;
                    player.snapshot.duration_ms = prev_dur;
                    player.snapshot.ab_loop = prev_ab;
                    return Ok((ok, was_cur, None));
                }
                if !ok || !was_cur {
                    return Ok((ok, was_cur, None));
                }
                let next_track = player.snapshot.current_track.clone();
                if matches!(
                    prev_status,
                    PlaybackStatus::Playing | PlaybackStatus::Loading
                ) {
                    let turn = next_track.map_or(Turn::End, |track| Turn::Start(track, 0));
                    let turn = self.give_player(player, turn, native, false);
                    return Ok((ok, was_cur, Some(turn)));
                }
                // Nothing sounded. The next song moves up and waits for Play.
                let paused = next_track.is_some() && prev_status == PlaybackStatus::Paused;
                let turn = self.give_player(player, Turn::End, native, paused);
                Ok((ok, was_cur, Some(turn)))
            })?;
            if !removed {
                return Err(BackendError::bad_request(format!(
                    "queue index {index} out of range"
                )));
            }
            match turn {
                Some(turn @ (Turn::Start(..), _)) => self.follow(turn).await,
                Some((_, play_gen)) => {
                    self.announce(play_gen, || self.stop_waveform_pipeline());
                }
                None => {}
            }
            self.persist_edited_queue(was_current);
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn undo_queue_removal(&self, revision: u64) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            if !self.inner.player.read().can_undo_removal(revision)
                || !self.edit_music_queue(|player| player.undo_queue_removal(revision))
            {
                return Err(BackendError::bad_request("queue_changed"));
            }
            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.refresh_smtc_state(&snap);
            self.emit_ws(WsEvent::State(snap));
            Ok(queue)
        })
    }

    fn clear_queue(&self) -> BoxedFut<'_, BackendResult<QueueState>> {
        Box::pin(async move {
            let native = self.should_use_native_audio();
            let ended = self.edit_music_queue(|player| {
                let music_selected = player.snapshot.current_video.is_none()
                    || self.inner.video_mode.read().is_none();
                let prev_status = player.snapshot.status.clone();
                let prev_pos = player.snapshot.position_ms;
                let prev_dur = player.snapshot.duration_ms;
                let prev_ab = player.snapshot.ab_loop;
                player.clear_queue();
                if music_selected {
                    return Some(self.give_player(player, Turn::End, native, false));
                }
                player.snapshot.status = prev_status;
                player.snapshot.position_ms = prev_pos;
                player.snapshot.duration_ms = prev_dur;
                player.snapshot.ab_loop = prev_ab;
                None
            });
            if let Some(ended) = ended {
                self.follow(ended).await;
            }

            self.persist_queue_best_effort();
            let snap = self.current_snapshot();
            let queue = snap.queue.clone();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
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

            self.innertube().forget_bot_check(Duration::ZERO);
            // As in `play`: first the change that the engine made by itself.
            self.invalidate_gapless_standby();
            self.handle_gapless_promotions();
            let (from_axis, status, current_pos, cur_track, cur_video) = {
                let player = self.inner.player.read();
                (
                    player.snapshot.axis,
                    player.snapshot.status.clone(),
                    player.snapshot.position_ms,
                    player.snapshot.current_track.clone(),
                    player.snapshot.current_video.clone(),
                )
            };

            let was_playing = status == PlaybackStatus::Playing;
            let target_id = media_id
                .filter(|s| !s.trim().is_empty())
                .or_else(|| cur_track.as_ref().map(|t| t.id.clone()))
                .or_else(|| cur_video.as_ref().map(|v| v.id.clone()))
                .ok_or_else(|| {
                    BackendError::bad_request("handoff requires an active track/video or media_id")
                })?;
            let pick = self.begin_pick();

            let audio_metrics = self.inner.audio.snapshot_metrics();
            let native_axis_ok = self.should_use_native_audio()
                && (to_axis == AppAxis::Music
                    || (to_axis == AppAxis::YouTube && self.should_use_synced_cinema_audio()));
            let can_preserve_native = native_axis_ok
                && self.inner.audio.is_carrying(&target_id)
                && matches!(
                    audio_metrics.status,
                    PlaybackStatus::Playing | PlaybackStatus::Paused | PlaybackStatus::Loading
                );

            self.checkpoint_playback(Checkpoint::Boundary);
            if !self.is_latest_pick(pick) {
                return Ok(self.current_snapshot());
            }

            if can_preserve_native
                && self.should_use_native_audio()
                && (to_axis == AppAxis::Music
                    || (to_axis == AppAxis::YouTube && self.should_use_synced_cinema_audio()))
            {
                let prepared_video = (to_axis == AppAxis::YouTube).then(|| {
                    let immediate_video = cur_video
                        .clone()
                        .filter(|v| v.id == target_id)
                        .or_else(|| {
                            cur_track
                                .as_ref()
                                .filter(|t| t.id == target_id)
                                .map(video_from_track)
                        })
                        .unwrap_or_else(|| fallback_video(&target_id));
                    let thumb = (!immediate_video.thumbnail_url.is_empty())
                        .then(|| immediate_video.thumbnail_url.clone());
                    (immediate_video, thumb)
                });
                let prepared_track = (to_axis == AppAxis::Music).then(|| {
                    let mut immediate_track = cur_track
                        .clone()
                        .filter(|t| t.id == target_id)
                        .or_else(|| {
                            cur_video
                                .as_ref()
                                .filter(|v| v.id == target_id)
                                .map(track_from_video)
                        })
                        .unwrap_or_else(|| fallback_track(&target_id));
                    self.hydrate_track(&mut immediate_track);
                    immediate_track
                });

                enum PreservedCommit {
                    Superseded,
                    EngineNotCarrying,
                    Committed {
                        seq: u64,
                        payload: HandoffPayload,
                        thumb: Option<String>,
                    },
                }

                let outcome = {
                    let mut gapless = self.inner.gapless_state.lock();
                    let mut player = self.inner.player.write();
                    if !self.is_latest_pick(pick) {
                        PreservedCommit::Superseded
                    } else {
                        let mut live_metrics = self.inner.audio.snapshot_metrics();
                        let mut still_carrying = self.inner.audio.is_carrying(&target_id)
                            && matches!(
                                live_metrics.status,
                                PlaybackStatus::Playing
                                    | PlaybackStatus::Paused
                                    | PlaybackStatus::Loading
                            );
                        if still_carrying
                            && let Some(explicit_pos) = position_ms
                            && explicit_pos.abs_diff(live_metrics.position_ms) > 350
                        {
                            if self.inner.audio.seek_ms_for_media(&target_id, explicit_pos)
                                != MediaSeekResult::Applied
                            {
                                still_carrying = false;
                            } else {
                                live_metrics = self.inner.audio.snapshot_metrics();
                                still_carrying = self.inner.audio.is_carrying(&target_id)
                                    && matches!(
                                        live_metrics.status,
                                        PlaybackStatus::Playing
                                            | PlaybackStatus::Paused
                                            | PlaybackStatus::Loading
                                    );
                            }
                        }

                        if !still_carrying {
                            PreservedCommit::EngineNotCarrying
                        } else {
                            let seq =
                                self.inner.active_video_seq.fetch_add(1, Ordering::AcqRel) + 1;
                            let preserved_pos = position_ms.unwrap_or(live_metrics.position_ms);
                            let preserved_was_playing =
                                live_metrics.status == PlaybackStatus::Playing;
                            let mut thumb = None;
                            match to_axis {
                                AppAxis::YouTube => {
                                    self.inner.gapless_generation.fetch_add(1, Ordering::AcqRel);
                                    self.inner.audio.cancel_next();
                                    gapless.reset();
                                    let (immediate_video, video_thumb) =
                                        prepared_video.expect("prepared video");
                                    thumb = video_thumb;
                                    *self.inner.video_mode.write() =
                                        Some(CinemaVideoMode::SyncedNative);
                                    *self.inner.audio_media_id.write() = Some(target_id.clone());
                                    player.switch_axis_preserve_session(
                                        AppAxis::YouTube,
                                        Some(immediate_video),
                                        None,
                                        true,
                                    );
                                    player.snapshot.status = live_metrics.status;
                                    player.snapshot.position_ms = preserved_pos;
                                }
                                AppAxis::Music => {
                                    let immediate_track = prepared_track.expect("prepared track");
                                    *self.inner.video_mode.write() = None;
                                    *self.inner.audio_media_id.write() = Some(target_id.clone());
                                    player.focus_picked(immediate_track.clone());
                                    player.switch_axis_preserve_session(
                                        AppAxis::Music,
                                        None,
                                        Some(immediate_track),
                                        true,
                                    );
                                    player.snapshot.status = live_metrics.status;
                                    player.snapshot.position_ms = preserved_pos;
                                }
                            }
                            PreservedCommit::Committed {
                                seq,
                                payload: HandoffPayload {
                                    from_axis,
                                    to_axis,
                                    media_id: target_id.clone(),
                                    position_ms: preserved_pos,
                                    was_playing: preserved_was_playing,
                                },
                                thumb,
                            }
                        }
                    }
                };

                match outcome {
                    PreservedCommit::Superseded => return Ok(self.current_snapshot()),
                    PreservedCommit::EngineNotCarrying => {}
                    PreservedCommit::Committed {
                        seq,
                        payload,
                        thumb,
                    } => {
                        match to_axis {
                            AppAxis::YouTube => {
                                self.spawn_palette_update(target_id.clone(), thumb);
                                self.spawn_sponsor_prefetch(target_id.clone(), AppAxis::YouTube);

                                #[cfg(feature = "rustyoutube")]
                                {
                                    let bg = self.clone();
                                    let vid = target_id.clone();
                                    tokio::spawn(async move {
                                        if let Ok(details) =
                                            bg.innertube().youtube_video_details(&vid).await
                                        {
                                            if bg.inner.active_video_seq.load(Ordering::Acquire)
                                                != seq
                                            {
                                                return;
                                            }
                                            bg.note_video_details(&details);
                                            let updated = {
                                                let mut player = bg.inner.player.write();
                                                if player.snapshot.axis == AppAxis::YouTube
                                                    && player
                                                        .snapshot
                                                        .current_video
                                                        .as_ref()
                                                        .is_some_and(|v| v.id == vid)
                                                {
                                                    player.snapshot.current_video =
                                                        Some(details.video);
                                                    true
                                                } else {
                                                    false
                                                }
                                            };
                                            if updated {
                                                let snap = bg.current_snapshot();
                                                bg.refresh_smtc_state(&snap);
                                                bg.emit_ws(WsEvent::State(snap));
                                            }
                                        }
                                    });
                                }
                                #[cfg(not(feature = "rustyoutube"))]
                                let _ = seq;
                            }
                            AppAxis::Music => {
                                let _ = seq;
                                self.persist_queue_best_effort();
                                if self.inner.config.read().sponsorblock_music_skip {
                                    self.spawn_sponsor_prefetch(target_id, AppAxis::Music);
                                }
                            }
                        }

                        let snap = self.current_snapshot();
                        self.refresh_smtc_state(&snap);
                        self.maybe_update_discord(&snap);
                        self.emit_ws(WsEvent::Handoff(payload));
                        if snap.axis == AppAxis::YouTube
                            && snap.video_mode == Some(CinemaVideoMode::SyncedNative)
                        {
                            let mut frame = self.inner.audio.sync_clock();
                            frame.sync_epoch = snap.sync_epoch;
                            self.emit_ws(WsEvent::VideoSync(frame));
                        }
                        self.emit_ws(WsEvent::State(snap.clone()));
                        return Ok(snap);
                    }
                }
            }

            let target_pos = position_ms.unwrap_or(current_pos);
            let payload = HandoffPayload {
                from_axis,
                to_axis,
                media_id: target_id.clone(),
                position_ms: target_pos,
                was_playing,
            };

            // Standard handoff when audio is not already carrying target_id or browser/muxed applies.
            match to_axis {
                AppAxis::YouTube => {
                    self.invalidate_gapless_standby();
                    let video = {
                        #[cfg(feature = "rustyoutube")]
                        {
                            self.innertube()
                                .youtube_video_details(&target_id)
                                .await
                                .inspect(|details| self.note_video_details(details))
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
                            cur_track
                                .as_ref()
                                .filter(|t| t.id == target_id)
                                .map(video_from_track)
                                .unwrap_or_else(|| fallback_video(&target_id))
                        }
                    };

                    if !self.is_latest_pick(pick) {
                        return Ok(self.current_snapshot());
                    }
                    let thumb =
                        (!video.thumbnail_url.is_empty()).then(|| video.thumbnail_url.clone());

                    let start_paused = (from_axis == AppAxis::YouTube
                        || cur_track.as_ref().is_some_and(|t| t.id == target_id))
                        && !was_playing;

                    if self.should_use_synced_cinema_audio() {
                        self.start_youtube_synced_audio(
                            video,
                            Some(target_pos),
                            start_paused,
                            CinemaStart::Handoff,
                        );
                    } else {
                        self.handoff_to_muxed_cinema(video, target_pos, was_playing);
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

                    let is_current = cur_video.is_some_and(|video| video.id == track.id);
                    let waits = is_current && status == PlaybackStatus::Paused;
                    let changed = self
                        .change_song(By::Listener, |player| {
                            if !self.is_latest_pick(pick) {
                                return None;
                            }
                            let ab_loop = player
                                .snapshot
                                .current_video
                                .as_ref()
                                .filter(|video| {
                                    video.id == track.id && player.snapshot.axis == AppAxis::YouTube
                                })
                                .and(player.snapshot.ab_loop);
                            player.play_track(track.clone());
                            player.snapshot.ab_loop = ab_loop;
                            let position_ms = player.preview_seek_effective(target_pos);
                            Some(if waits {
                                Turn::Cue(track, position_ms)
                            } else {
                                Turn::Start(track, position_ms)
                            })
                        })
                        .await;
                    if !changed {
                        return Ok(self.current_snapshot());
                    }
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

    fn prefetch_media(&self, id: String, is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let trimmed = id.trim().to_string();
            if trimmed.is_empty() {
                return Ok(());
            }
            if is_video {
                self.ensure_youtube_enabled()?;
                let it = self.innertube();
                if self.should_use_synced_cinema_audio() {
                    let _ =
                        tokio::join!(it.resolve_video_catalog(&trimmed), self.ask_audio(&trimmed),);
                } else {
                    let _ = it.resolve_video_catalog(&trimmed).await;
                }
            } else {
                let _ = self.ask_audio(&trimmed).await;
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
            let session = self.inner.active_video_seq.load(Ordering::Acquire);
            let cur_epoch = self.current_sync_epoch();
            if sync_epoch != 0 && sync_epoch < cur_epoch {
                return Ok(self.current_snapshot());
            }

            let matches_video = {
                let player = self.inner.player.read();
                player.snapshot.axis == AppAxis::YouTube
                    && player
                        .snapshot
                        .current_video
                        .as_ref()
                        .is_some_and(|v| v.id == media_id)
            };
            if !matches_video {
                return Ok(self.current_snapshot());
            }

            if *self.inner.video_mode.read() == Some(CinemaVideoMode::SyncedNative) {
                let confirmed = if sync_epoch == 0 {
                    let metrics = self.inner.audio.snapshot_metrics();
                    metrics.status == PlaybackStatus::Stopped && metrics.raw_position_ms > 0
                } else {
                    sync_epoch == cur_epoch
                };
                if confirmed && self.finish_native_video(&media_id, session, cur_epoch) {
                    let snap = self.current_snapshot();
                    self.refresh_smtc_state(&snap);
                    self.maybe_update_discord(&snap);
                    self.emit_ws(WsEvent::State(snap.clone()));
                    return Ok(snap);
                }
                return Ok(self.current_snapshot());
            }

            {
                let mut last = self.inner.last_video_ended.lock();
                if last.as_ref() == Some(&(media_id.clone(), sync_epoch)) {
                    return Ok(self.current_snapshot());
                }
                *last = Some((media_id.clone(), sync_epoch));
            }

            let ab_start = {
                let player = self.inner.player.read();
                player
                    .snapshot
                    .ab_loop
                    .and_then(|(a, b)| (b > a).then_some(a))
            };

            let sleep = self.disarm_end_of_track_sleep_timer();
            if let Some(a_ms) = ab_start.filter(|_| !sleep) {
                return self.seek(a_ms).await;
            }
            self.finish_video_progress(&media_id);

            if sleep {
                self.inner.audio.set_sleep_fade_gain(1.0);
                self.emit_ws(WsEvent::Toast {
                    level: "info".to_string(),
                    message: match self.resolved_locale() {
                        Locale::Ja => "動画が終わったので、スリープタイマーで一時停止しました。",
                        Locale::En => "Sleep timer paused playback at end of video.",
                    }
                    .to_owned(),
                });
            }

            if self.should_use_native_audio() {
                self.inner.audio.stop();
                *self.inner.last_audio_status.lock() = PlaybackStatus::Stopped;
            }
            *self.inner.audio_media_id.write() = None;
            self.stop_waveform_pipeline();
            {
                let mut player = self.inner.player.write();
                player.set_status(PlaybackStatus::Stopped);
                if player.snapshot.duration_ms > 0 {
                    player.snapshot.position_ms = player.snapshot.duration_ms;
                }
            }

            let snap = self.current_snapshot();
            self.refresh_smtc_state(&snap);
            self.maybe_update_discord(&snap);
            self.emit_ws(WsEvent::State(snap.clone()));
            Ok(snap)
        })
    }

    // ---------------------------------------------------------------- library / services / cache

    fn list_liked(&self) -> BoxedFut<'_, BackendResult<Vec<Track>>> {
        Box::pin(async move { self.inner.db.list_liked().map_err(map_db_err) })
    }

    fn toggle_like(&self, track: Track) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async move {
            let liked = self.inner.db.toggle_like(&track).map_err(map_db_err)?;
            self.like_changed(&track.id, liked);
            Ok(liked)
        })
    }

    fn set_liked(&self, track: Track, liked: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.inner.db.set_liked(&track, liked).map_err(map_db_err)?;
            self.like_changed(&track.id, liked);
            Ok(())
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

    fn remove_playlist_track(
        &self,
        playlist_id: String,
        track_id: String,
        place: Option<PlaylistPlace>,
    ) -> BoxedFut<'_, BackendResult<Playlist>> {
        Box::pin(async move {
            self.inner
                .db
                .remove_playlist_track(&playlist_id, &track_id, place.as_ref())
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
        // Some weeks of music. The page draws only the rows on screen.
        Box::pin(async move {
            self.flush_listens().await;
            self.inner.db.list_history(500).map_err(map_db_err)
        })
    }

    fn stats(&self) -> BoxedFut<'_, BackendResult<ListeningStats>> {
        Box::pin(async move {
            self.flush_listens().await;
            self.inner.db.listening_stats().map_err(map_db_err)
        })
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
            let _guard = self.lyrics_lock(&id).lock_owned().await;
            if let Some(mut cached) = self.cached_lyrics(&id) {
                if self.apply_cached_vocal_if_ready(&id, &mut cached) {
                    let mut updated_cache = cached.clone();
                    updated_cache.track_id = lyrics_cache_key(&id);
                    let _ = self.inner.db.put_cached_lyrics(&updated_cache);
                } else {
                    self.spawn_vocal_lyric_map_if_ready(id.clone(), cached.clone());
                }
                self.refresh_lyric_hooks(&cached.track_id);
                self.maybe_enqueue_current_chart(&cached);
                return Ok(cached);
            }

            let bundle = self
                .fetch_and_cache_lyrics(id, title, artist, duration_ms, true)
                .await;
            self.maybe_enqueue_current_chart(&bundle);
            Ok(bundle)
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
            if !rytm_core::is_valid_waveform_track_id(&id) {
                return Err(BackendError::bad_request("invalid track id"));
            }
            let _guard = self.lyrics_lock(&id).lock_owned().await;
            self.inner
                .db
                .delete_cached_lyrics_variants(&id)
                .map_err(map_db_err)?;
            let bundle = self
                .fetch_and_cache_lyrics(id, title, artist, duration_ms, true)
                .await;
            self.emit_ws(WsEvent::LyricsUpdated(bundle.clone()));
            self.maybe_enqueue_current_chart(&bundle);
            Ok(bundle)
        })
    }

    fn set_lyrics_instrumental(
        &self,
        id: String,
        instrumental: bool,
    ) -> BoxedFut<'_, BackendResult<LyricsBundle>> {
        Box::pin(async move {
            if !rytm_core::is_valid_waveform_track_id(&id) {
                return Err(BackendError::bad_request("invalid track id"));
            }
            let _guard = self.lyrics_lock(&id).lock_owned().await;
            if !instrumental {
                self.inner
                    .db
                    .delete_cached_lyrics_variants(&id)
                    .map_err(map_db_err)?;
                let bundle = self
                    .fetch_and_cache_lyrics(id, None, None, None, false)
                    .await;
                self.emit_ws(WsEvent::LyricsUpdated(bundle.clone()));
                self.maybe_enqueue_current_chart(&bundle);
                return Ok(bundle);
            }
            let mut bundle = LyricsBundle::instrumental(lyrics_cache_key(&id), "user:instrumental");
            self.inner
                .db
                .put_cached_lyrics(&bundle)
                .map_err(map_db_err)?;
            bundle.track_id = id;
            self.refresh_lyric_hooks(&bundle.track_id);
            self.emit_ws(WsEvent::LyricsUpdated(bundle.clone()));
            self.ensure_chord_chart(&bundle.track_id, ChordChartRequest::Explicit, true);
            Ok(bundle)
        })
    }

    fn track_chord_chart(
        &self,
        track_id: String,
        transcribe: bool,
    ) -> BoxedFut<'_, BackendResult<Option<ChordChartUpdate>>> {
        Box::pin(async move {
            if !rytm_core::is_valid_waveform_track_id(&track_id) {
                return Err(BackendError::bad_request("invalid track id"));
            }
            let request = if self.current_chart_track().as_deref() == Some(track_id.as_str()) {
                ChordChartRequest::Active
            } else {
                ChordChartRequest::Explicit
            };
            Ok(self.ensure_chord_chart(&track_id, request, transcribe))
        })
    }

    fn sheetsage_status(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async {
            let config = self.inner.config.read().sheetsage.clone();
            Ok(self.inner.sheetsage.status(&config).await)
        })
    }

    fn sheetsage_start(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async {
            if self.inner.sidecars_shutting_down.load(Ordering::Acquire) {
                return Err(BackendError::internal("SheetSage2 is shutting down"));
            }
            let config = self.inner.config.read().sheetsage.clone();
            let result = self.inner.sheetsage.start(&config).await;
            if self.inner.sidecars_shutting_down.load(Ordering::Acquire) {
                self.inner.sheetsage.shutdown();
                return Err(BackendError::internal("SheetSage2 is shutting down"));
            }
            result.map_err(BackendError::internal)
        })
    }

    fn sheetsage_stop(&self) -> BoxedFut<'_, BackendResult<SheetSageStatus>> {
        Box::pin(async {
            let config = self.inner.config.read().sheetsage.clone();
            Ok(self.inner.sheetsage.stop(&config).await)
        })
    }

    fn get_lyrics_offset(&self, track_id: String) -> BoxedFut<'_, BackendResult<i64>> {
        Box::pin(async move {
            if track_id.trim().is_empty() {
                return Err(BackendError::bad_request("empty track id"));
            }
            let offset = self
                .inner
                .db
                .get_lyrics_offset(&track_id)
                .map_err(map_db_err)?
                .unwrap_or(0)
                .clamp(-30_000, 30_000);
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
            self.inner
                .db
                .set_lyrics_offset(&track_id, clamped)
                .map_err(map_db_err)?;
            self.refresh_lyric_hooks(&track_id);
            Ok(())
        })
    }

    fn track_waveform(
        &self,
        track_id: String,
    ) -> BoxedFut<'_, BackendResult<Option<WaveformUpdate>>> {
        Box::pin(async move {
            if !rytm_core::is_valid_waveform_track_id(&track_id) {
                return Err(BackendError::bad_request("invalid track id"));
            }
            if let Some(mut latest) = self
                .inner
                .waveform
                .lock()
                .presented()
                .filter(|u| u.track_id == track_id)
            {
                latest.sanitize_for_wire();
                return Ok(Some(latest));
            }
            if let Some(row) = self.inner.db.get_waveform(&track_id).map_err(map_db_err)?
                && row.version == WAVEFORM_VERSION
                && let Ok(map) = serde_json::from_str::<TrackWaveformMap>(&row.map_json)
            {
                let mut update = WaveformUpdate {
                    track_id,
                    playback_epoch: None,
                    map,
                };
                update.sanitize_for_wire();
                self.lyric_hooks(&update.track_id).apply(&mut update.map);
                return Ok(Some(update));
            }
            Ok(None)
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
            if is_video {
                self.ensure_youtube_enabled()?;
                self.innertube().forget_bot_check(SAME_CLICK);
            }
            let resolved = if is_video {
                self.innertube()
                    .resolve_video_by_itag(&id, itag, max_height)
                    .await
            } else {
                self.ask_audio(&id).await
            }
            .map_err(|error| self.stream_error(error))?;

            Ok(stream_resolution_from_resolved(resolved))
        })
    }

    fn invalidate_stream(&self, id: String, _is_video: bool) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.innertube().invalidate_stream(&id);
            Ok(())
        })
    }

    fn sleep_timer_status(&self) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        Box::pin(async { Ok(self.compute_sleep_status()) })
    }

    fn set_sleep_timer(
        &self,
        mode: String,
        minutes: Option<u32>,
    ) -> BoxedFut<'_, BackendResult<SleepTimerStatus>> {
        Box::pin(async move {
            let norm = mode.trim().to_ascii_lowercase();
            let new_mode = match norm.as_str() {
                "off" => SleepTimerMode::Off,
                "minutes" | "duration" | "countdown" => {
                    let mins = minutes.unwrap_or(30);
                    if mins == 0 {
                        SleepTimerMode::Off
                    } else {
                        let clamped = mins.clamp(1, 480);
                        SleepTimerMode::Minutes {
                            deadline: Instant::now() + Duration::from_secs(u64::from(clamped) * 60),
                            minutes: clamped,
                            mode_label: norm,
                        }
                    }
                }
                "end_of_track" => SleepTimerMode::EndOfTrack,
                _ => {
                    return Err(BackendError::bad_request(format!(
                        "invalid sleep timer mode: {mode}"
                    )));
                }
            };

            {
                let mut timer = self.inner.sleep_timer.lock();
                timer.mode = new_mode;
            }
            *self.inner.last_sleep_emit.lock() = None;
            self.inner.audio.set_sleep_fade_gain(1.0);
            let status = self.compute_sleep_status();
            self.emit_ws(WsEvent::SleepTimer(status.clone()));
            Ok(status)
        })
    }

    fn play_local_file(&self, path: String) -> BoxedFut<'_, BackendResult<PlaybackSnapshot>> {
        Box::pin(async move {
            const ALLOWED_EXTS: &[&str] = &[
                "flac", "wav", "mp3", "opus", "m4a", "ogg", "aac", "aiff", "webm",
            ];
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return Err(BackendError::bad_request(
                    "local audio path must not be empty",
                ));
            }
            let raw_path = PathBuf::from(trimmed);
            let meta = std::fs::metadata(&raw_path).map_err(|err| {
                BackendError::bad_request(format!("local file unavailable: {err}"))
            })?;
            if !meta.is_file() {
                return Err(BackendError::bad_request(
                    "local audio path is not a regular file",
                ));
            }
            let ext = raw_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !ALLOWED_EXTS.contains(&ext.as_str()) {
                return Err(BackendError::bad_request(format!(
                    "unsupported local audio extension: {ext}"
                )));
            }
            let canonical = std::fs::canonicalize(&raw_path).map_err(|err| {
                BackendError::bad_request(format!("failed to resolve local audio path: {err}"))
            })?;

            if !canonical
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    ALLOWED_EXTS
                        .iter()
                        .any(|allowed| s.eq_ignore_ascii_case(allowed))
                })
            {
                return Err(BackendError::bad_request("unsupported local audio target"));
            }

            let title = canonical
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Local Audio")
                .to_string();
            let album = canonical
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(|s| s.to_string());
            let track_id = local_track_id(&canonical);
            self.inner
                .browser_files
                .write()
                .insert(track_id.clone(), canonical.clone());
            let codec_label = format!("Local · {}", ext.to_ascii_uppercase());
            self.checkpoint_playback(Checkpoint::Boundary);

            let track = Track {
                id: track_id.clone(),
                title,
                artist: "Local File".to_string(),
                artist_id: None,
                artists: Vec::new(),
                album,
                album_id: None,
                duration_ms: 0,
                thumbnail_url: String::new(),
                is_explicit: false,
                is_liked: self.inner.db.is_liked(&track_id).unwrap_or(false),
                is_cached: false,
                source: MediaSource::Local,
                local_path: Some(canonical.to_string_lossy().into_owned()),
            };

            let pick = self.begin_pick();
            let turn = self.take_turn(By::Listener, |player| {
                if !self.is_latest_pick(pick) {
                    return None;
                }
                player.play_track(track.clone());
                player.snapshot.cache_hit = false;
                player.snapshot.codec_info = codec_label.clone();
                Some(Turn::Start(track.clone(), 0))
            });
            let Some((_, play_gen)) = turn else {
                return Ok(self.current_snapshot());
            };
            self.reset_music_recovery();
            self.announce(play_gen, || {
                self.song_is_on(&track, 0, WaveformCaptureMode::Fresh);
            });
            self.persist_queue_best_effort();

            if self.should_use_native_audio() {
                let song = LoadedSong {
                    input: AudioInput::File(canonical),
                    codec: codec_label,
                    loudness: None,
                    cached: false,
                };
                self.install_song(play_gen, song, 0).map_err(|err| {
                    let msg = format!("local audio playback failed: {err}");
                    self.announce(play_gen, || {
                        self.stop_waveform_pipeline();
                        self.inner
                            .player
                            .write()
                            .set_status(PlaybackStatus::Error(msg.clone()));
                    });
                    BackendError::bad_request(msg)
                })?;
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

    fn get_cached_audio_path(&self, id: String) -> BoxedFut<'_, Option<PathBuf>> {
        Box::pin(async move {
            if id.starts_with("local:") {
                if !self.should_use_browser_audio() {
                    return None;
                }
                // Queue metadata alone never grants permission to serve a file.
                let selected = self.inner.browser_files.read().get(&id)?.clone();
                let canonical = tokio::fs::canonicalize(&selected).await.ok()?;
                if canonical != selected {
                    return None;
                }
                let player = self.inner.player.read();
                let track = player.snapshot.current_track.as_ref()?;
                return (player.snapshot.axis == AppAxis::Music
                    && track.source == MediaSource::Local
                    && track.id == id
                    && Path::new(track.local_path.as_deref()?) == selected)
                    .then_some(selected);
            }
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
            self.on_audio_cache_committed(id.clone());
            self.maybe_enrich_cached_lyrics_with_vocal_map(id);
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
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            self.require_cloud_auth()?;
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err(BackendError::bad_request("title must not be empty"));
            }
            let id = self
                .innertube()
                .music_create_cloud_playlist(&title, &description, &privacy, &video_ids)
                .await
                .map_err(map_innertube_err)?;
            Ok(serde_json::json!({
                "ok": true,
                "id": id,
                "playlist_id": id,
                "title": title,
                "privacy": privacy,
                "video_ids": video_ids,
                "url": format!("https://music.youtube.com/playlist?list={id}"),
            }))
        })
    }

    fn add_cloud_playlist_tracks(
        &self,
        playlist_id: String,
        video_ids: Vec<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            self.require_cloud_auth()?;
            let added = self
                .innertube()
                .music_add_to_cloud_playlist(&playlist_id, &video_ids)
                .await
                .map_err(map_innertube_err)?;
            Ok(serde_json::json!({
                "ok": true,
                "playlist_id": playlist_id,
                "added": added,
            }))
        })
    }

    fn remove_cloud_playlist_track(
        &self,
        playlist_id: String,
        video_id: String,
        set_video_id: Option<String>,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            self.require_cloud_auth()?;
            self.innertube()
                .music_remove_from_cloud_playlist(&playlist_id, &video_id, set_video_id.as_deref())
                .await
                .map_err(map_innertube_err)?;
            Ok(())
        })
    }

    // ---------------------------------------------------------------- AI assistant & credentials

    fn ai_action(
        &self,
        request: rytm_core::copilot::ActionRequest,
    ) -> BoxedFut<'_, BackendResult<rytm_core::copilot::ActionReply>> {
        Box::pin(self.run_local_action(request))
    }

    fn ai_eq(
        &self,
        request: rytm_core::copilot::EqRequest,
    ) -> BoxedFut<'_, BackendResult<rytm_core::copilot::EqReceipt>> {
        Box::pin(async move { self.operate_eq(request) })
    }

    fn ai_get_config(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let settings = self.inner.ai_settings.read().clone();
            let store = match load_ai_secret_store(&self.inner.data_dir) {
                Ok(store) => store,
                Err(err) => {
                    tracing::warn!(error = %err, "failed to load AI secret store for config inspection");
                    AiSecretStore::default()
                }
            };
            let codex_status = if settings.provider == AiProviderKind::CodexCli {
                Some(crate::ai_agent::probe_codex_status().await)
            } else {
                None
            };
            Ok(sanitized_ai_config_json(
                &settings,
                &store,
                codex_status.as_ref(),
            ))
        })
    }

    fn ai_update_config(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let updated = {
                let mut guard = self.inner.ai_settings.write();
                let mut candidate = guard.clone();
                apply_ai_settings_patch(&mut candidate, &body)?;
                persist_ai_settings_change(&self.inner.data_dir, &mut guard, &candidate)?;
                candidate
            };
            let store = match load_ai_secret_store(&self.inner.data_dir) {
                Ok(store) => store,
                Err(err) => {
                    tracing::warn!(error = %err, "failed to load AI secret store after config update");
                    AiSecretStore::default()
                }
            };
            let codex_status = if updated.provider == AiProviderKind::CodexCli {
                Some(crate::ai_agent::probe_codex_status().await)
            } else {
                None
            };
            Ok(sanitized_ai_config_json(
                &updated,
                &store,
                codex_status.as_ref(),
            ))
        })
    }

    fn ai_save_credentials(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let (updated, store) = {
                let mut guard = self.inner.ai_settings.write();
                let mut candidate = guard.clone();
                apply_ai_settings_patch(&mut candidate, &body)?;
                persist_ai_settings_change(&self.inner.data_dir, &mut guard, &candidate)?;
                let mut store = load_ai_secret_store(&self.inner.data_dir)?;
                if let Some(api_key) = body
                    .get("api_key")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    store.set_api_key(candidate.provider, api_key.to_string());
                    save_ai_secret_store(&self.inner.data_dir, &store)?;
                }
                (candidate, store)
            };

            let codex_status = if updated.provider == AiProviderKind::CodexCli {
                Some(crate::ai_agent::probe_codex_status().await)
            } else {
                None
            };
            let mut payload = sanitized_ai_config_json(&updated, &store, codex_status.as_ref());
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("ok".to_string(), serde_json::json!(true));
            }
            Ok(payload)
        })
    }

    fn ai_clear_credentials(
        &self,
        provider: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let target = match provider.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(AiProviderKind::parse_loose(raw).ok_or_else(|| {
                    BackendError::bad_request(format!("unknown AI provider: {raw}"))
                })?),
                None => None,
            };

            let (settings, store) = {
                let guard = self.inner.ai_settings.write();
                let store = match target {
                    Some(kind) => {
                        let mut store = load_ai_secret_store(&self.inner.data_dir)?;
                        store.remove_api_key(kind);
                        store.remove_oauth_token(kind);
                        save_ai_secret_store(&self.inner.data_dir, &store)?;
                        store
                    }
                    None => {
                        delete_encrypted_blob(&self.inner.data_dir, AI_SECRETS_FILE).map_err(
                            |e| {
                                BackendError::internal(format!(
                                    "failed to delete AI secrets blob: {e}"
                                ))
                            },
                        )?;
                        AiSecretStore::default()
                    }
                };
                (guard.clone(), store)
            };

            let codex_status = if settings.provider == AiProviderKind::CodexCli {
                Some(crate::ai_agent::probe_codex_status().await)
            } else {
                None
            };
            let mut payload = sanitized_ai_config_json(&settings, &store, codex_status.as_ref());
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("ok".to_string(), serde_json::json!(true));
            }
            Ok(payload)
        })
    }

    fn ai_start_oauth(
        &self,
        body: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let explicit_provider = body
                .get("provider")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some();

            let updated = {
                let mut guard = self.inner.ai_settings.write();
                let mut candidate = guard.clone();
                apply_ai_settings_patch(&mut candidate, &body)?;
                if !explicit_provider && !candidate.provider.supports_oauth() {
                    candidate.provider = AiProviderKind::CodexCli;
                    candidate.base_url = None;
                }
                persist_ai_settings_change(&self.inner.data_dir, &mut guard, &candidate)?;
                candidate
            };

            if updated.provider == AiProviderKind::CodexCli {
                let status = crate::ai_agent::probe_codex_status().await;
                if status.logged_in {
                    self.emit_ws(WsEvent::AiStep(serde_json::json!({
                        "kind": "oauth_connected",
                        "provider": "codex_cli",
                        "account_label": status.account_label,
                    })));
                    return Ok(serde_json::json!({
                        "ok": true,
                        "provider": "codex_cli",
                        "already_logged_in": true,
                        "connected": true,
                        "account_label": status.account_label,
                        "message": status.status_text,
                    }));
                }

                let Some(bin_path) = status.binary_path.as_deref() else {
                    return Err(BackendError::bad_request(
                        "Codex CLI (@openai/codex) was not found. Install it (`npm install -g @openai/codex`) and retry.",
                    ));
                };

                let child = crate::ai_agent::spawn_codex_login_process(Path::new(bin_path))
                    .map_err(BackendError::internal)?;

                if let Some(prev) = self.inner.oauth_in_flight.lock().take() {
                    prev.abort();
                }

                let bg = self.clone();
                let handle = tokio::spawn(async move {
                    let wait_res =
                        tokio::time::timeout(OAUTH_FLOW_TIMEOUT, child.wait_with_output()).await;
                    match wait_res {
                        Ok(Ok(out)) if out.status.success() => {
                            let fresh = crate::ai_agent::probe_codex_status().await;
                            if fresh.logged_in {
                                bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                                    "kind": "oauth_connected",
                                    "provider": "codex_cli",
                                    "account_label": fresh.account_label,
                                })));
                                bg.emit_ws(WsEvent::Toast {
                                    level: "info".to_string(),
                                    message: "Connected OpenAI Codex CLI.".to_string(),
                                });
                            } else {
                                bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                                    "kind": "oauth_error",
                                    "provider": "codex_cli",
                                    "error": fresh.status_text,
                                })));
                            }
                        }
                        Ok(Ok(out)) => {
                            let stderr = String::from_utf8_lossy(&out.stderr);
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            let detail = stderr
                                .lines()
                                .chain(stdout.lines())
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .last()
                                .unwrap_or("Codex browser sign-in did not complete.")
                                .to_string();
                            bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                                "kind": "oauth_error",
                                "provider": "codex_cli",
                                "error": detail.clone(),
                            })));
                            bg.emit_ws(WsEvent::Toast {
                                level: "error".to_string(),
                                message: format!("Codex sign-in failed: {detail}"),
                            });
                        }
                        Ok(Err(err)) => {
                            bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                                "kind": "oauth_error",
                                "provider": "codex_cli",
                                "error": err.to_string(),
                            })));
                        }
                        Err(_) => {
                            bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                                "kind": "oauth_error",
                                "provider": "codex_cli",
                                "error": "Codex login timed out.",
                            })));
                        }
                    }
                });
                *self.inner.oauth_in_flight.lock() = Some(handle);

                return Ok(serde_json::json!({
                    "ok": true,
                    "provider": "codex_cli",
                    "already_logged_in": false,
                    "status": "pending",
                    "message": "Codex browser sign-in started.",
                }));
            }

            let session = OAuthPkceSession::start(&updated)
                .await
                .map_err(map_service_err)?;
            let auth_url = session.authorize_url.clone();
            let redirect_uri = session.redirect_uri.clone();
            let provider = session.provider;

            open_oauth_browser(&auth_url)?;

            if let Some(prev) = self.inner.oauth_in_flight.lock().take() {
                prev.abort();
            }

            let bg = self.clone();
            let data_dir = self.inner.data_dir.clone();
            let handle = tokio::spawn(async move {
                match session.finish(OAUTH_FLOW_TIMEOUT).await {
                    Ok(token) => {
                        let account_label = token.account_label.clone();
                        let settings = bg.inner.ai_settings.write();
                        if settings.provider != provider
                            || settings.base_url != updated.base_url
                            || settings.oauth_authorize_url != updated.oauth_authorize_url
                            || settings.oauth_token_url != updated.oauth_token_url
                            || settings.oauth_client_id != updated.oauth_client_id
                        {
                            return;
                        }
                        match load_ai_secret_store(&data_dir) {
                            Ok(mut store) => {
                                store.set_oauth_token(provider, token);
                                if let Err(err) = save_ai_secret_store(&data_dir, &store) {
                                    tracing::warn!(
                                        error = %err,
                                        provider = provider.key(),
                                        "failed to persist OAuth token in DPAPI"
                                    );
                                    bg.emit_ws(WsEvent::Toast {
                                        level: "error".to_string(),
                                        message: format!("Failed to save OAuth credentials: {err}"),
                                    });
                                    return;
                                }
                            }
                            Err(err) => {
                                tracing::warn!(
                                    error = %err,
                                    provider = provider.key(),
                                    "failed to load AI secret store for OAuth save"
                                );
                                bg.emit_ws(WsEvent::Toast {
                                    level: "error".to_string(),
                                    message: format!("Failed to save OAuth credentials: {err}"),
                                });
                                return;
                            }
                        }
                        drop(settings);

                        bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                            "kind": "oauth_connected",
                            "provider": provider.key(),
                            "account_label": account_label,
                        })));
                        bg.emit_ws(WsEvent::Toast {
                            level: "info".to_string(),
                            message: format!("Connected {} via OAuth.", provider.key()),
                        });
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            provider = provider.key(),
                            "OAuth PKCE sign-in did not complete"
                        );
                        bg.emit_ws(WsEvent::AiStep(serde_json::json!({
                            "kind": "oauth_error",
                            "provider": provider.key(),
                            "error": err.to_string(),
                        })));
                        bg.emit_ws(WsEvent::Toast {
                            level: "error".to_string(),
                            message: format!("OAuth sign-in failed: {err}"),
                        });
                    }
                }
            });
            *self.inner.oauth_in_flight.lock() = Some(handle);

            Ok(serde_json::json!({
                "ok": true,
                "provider": provider.key(),
                "auth_url": auth_url,
                "redirect_uri": redirect_uri,
                "message": "OAuth browser sign-in started.",
            }))
        })
    }

    fn ai_run(
        &self,
        prompt: String,
        run_id: Option<String>,
        provider: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            if prompt.trim().is_empty() {
                return Err(BackendError::bad_request("prompt must not be empty"));
            }

            let (settings, store) = {
                let guard = self.inner.ai_settings.read();
                let settings = ai_settings_for_run(guard.clone(), provider.as_deref())?;
                let store = if settings.provider == AiProviderKind::CodexCli {
                    AiSecretStore::default()
                } else {
                    load_ai_secret_store(&self.inner.data_dir)?
                };
                (settings, store)
            };
            let id = run_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let (sender, mut cancel) = oneshot::channel();
            {
                let mut runs = self.inner.ai_runs.lock();
                if runs.iter().any(|run| run.id == id) {
                    return Err(BackendError::bad_request("AI run ID is already active"));
                }
                runs.push(ActiveAiRun {
                    id: id.clone(),
                    cancel: Some(sender),
                });
            }
            let registration = AiRunRegistration {
                backend: self.clone(),
                id,
            };

            // A client can disconnect before its cancel request reaches the server.
            tokio::spawn(async move {
                let backend = &registration.backend;
                let id = &registration.id;
                let mut last_step = 0;
                let on_step = |mut step: AiStepEvent| {
                    last_step = last_step.max(step.step);
                    step.run_id = Some(id.clone());
                    if step.kind != "final" {
                        backend.emit_ai_step(step);
                    }
                };
                let result = tokio::select! {
                    biased;
                    _ = &mut cancel => None,
                    outcome = crate::mcp::COPILOT_RUN.scope(
                        id.clone(),
                        backend.run_copilot(&settings, store, &prompt, on_step),
                    ) => Some(outcome),
                };
                cancel.close();
                let result = if cancel.try_recv().is_ok() {
                    None
                } else {
                    result
                };
                match result {
                    Some(Ok(mut result)) => {
                        for step in &mut result.steps {
                            step.run_id = Some(id.clone());
                            if step.kind == "final" {
                                let mut event = step.clone();
                                event.summary =
                                    crate::ai_agent::truncate_tool_output(&result.reply, 32 * 1024);
                                backend.emit_ai_step(event);
                            }
                        }
                        serde_json::to_value(result)
                            .map_err(|err| BackendError::internal(err.to_string()))
                    }
                    Some(Err(err)) => {
                        backend.emit_ai_step(AiStepEvent {
                            run_id: Some(id.clone()),
                            step: last_step + 1,
                            call_id: None,
                            kind: "final".to_string(),
                            tool_name: None,
                            summary: err.to_string(),
                            detail: Some(serde_json::json!({ "ok": false })),
                            proposal: None,
                        });
                        Err(err)
                    }
                    None => {
                        backend.emit_ai_step(AiStepEvent {
                            run_id: Some(id.clone()),
                            step: last_step + 1,
                            call_id: None,
                            kind: "final".to_string(),
                            tool_name: None,
                            summary: "AI run cancelled".to_string(),
                            detail: Some(serde_json::json!({ "cancelled": true })),
                            proposal: None,
                        });
                        Ok(serde_json::json!({ "ok": false, "cancelled": true, "run_id": id }))
                    }
                }
            })
            .await
            .map_err(|err| BackendError::internal(format!("AI task failed: {err}")))?
        })
    }

    fn ai_cancel(&self, run_id: Option<String>) -> BoxedFut<'_, BackendResult<bool>> {
        Box::pin(async move {
            let mut runs = self.inner.ai_runs.lock();
            let run = match run_id {
                Some(id) => runs.iter_mut().find(|run| run.id == id),
                None => runs.iter_mut().rev().find(|run| run.cancel.is_some()),
            };
            Ok(run
                .and_then(|run| run.cancel.take())
                .is_some_and(|cancel| cancel.send(()).is_ok()))
        })
    }

    fn ai_test_connection(&self) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let (settings, mut store) = {
                let guard = self.inner.ai_settings.read();
                let store = if guard.provider == AiProviderKind::CodexCli {
                    AiSecretStore::default()
                } else {
                    load_ai_secret_store(&self.inner.data_dir)?
                };
                (guard.clone(), store)
            };
            validate_ai_base_url(&settings)?;
            validate_ai_oauth_urls(&settings)?;
            let started = Instant::now();

            if settings.provider == AiProviderKind::CodexCli {
                let status = crate::ai_agent::probe_codex_status().await;
                let models = vec![
                    "auto".to_string(),
                    "gpt-6.3-astra".to_string(),
                    "gpt-6.2-sol".to_string(),
                    "gpt-5.4".to_string(),
                    "gpt-5.3-codex".to_string(),
                    "gpt-oss:20b".to_string(),
                ];
                let message = if !status.installed {
                    "Codex CLI (@openai/codex) not found. Install with: npm install -g @openai/codex"
                        .to_string()
                } else if !status.logged_in {
                    format!(
                        "Codex CLI installed, but not logged in ({}). Click Login with ChatGPT or run `codex login`.",
                        status.status_text
                    )
                } else {
                    "Codex CLI is signed in. Model access is checked on the first request."
                        .to_string()
                };
                let mut response = build_ai_test_response(
                    &settings,
                    started,
                    status.installed && status.logged_in,
                    None,
                    models,
                    &message,
                    &[],
                );
                response["model_verified"] = false.into();
                response["models_source"] = "suggestions".into();
                return Ok(response);
            }

            let mut extra_refresh_secret: Option<String> = None;
            if let Some(token) = store.get_oauth_token(settings.provider).cloned()
                && token.is_expired(Utc::now().timestamp(), 60)
                && let Some(refresh_tok) = token.refresh_token.as_deref()
            {
                extra_refresh_secret = Some(refresh_tok.to_string());
                match refresh_oauth_token(&settings, refresh_tok).await {
                    Ok(refreshed) => {
                        self.persist_refreshed_ai_token(settings.provider, &token, &refreshed)?;
                        store.set_oauth_token(settings.provider, refreshed);
                    }
                    Err(err) => {
                        let raw_msg = format!("OAuth token refresh failed: {err}");
                        let secrets = [Some(refresh_tok), Some(token.access_token.as_str())];
                        return Ok(build_ai_test_response(
                            &settings,
                            started,
                            false,
                            None,
                            Vec::new(),
                            &raw_msg,
                            &secrets,
                        ));
                    }
                }
            }

            let auth_secret = store.resolve_secret(settings.provider).map(str::to_string);
            let secrets = [auth_secret.as_deref(), extra_refresh_secret.as_deref()];
            let custom_base = settings
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match settings.provider {
                AiProviderKind::CodexCli => unreachable!("handled above"),
                AiProviderKind::Ollama => {
                    let raw_url = custom_base.unwrap_or(rytm_services::ai::OLLAMA_DEFAULT_BASE_URL);
                    let origin = match parse_loopback_ollama_origin(raw_url) {
                        Ok(origin) => origin,
                        Err(err) => {
                            return Ok(build_ai_test_response(
                                &settings,
                                started,
                                false,
                                None,
                                Vec::new(),
                                &err.to_string(),
                                &secrets,
                            ));
                        }
                    };
                    let tags_url = format!("{origin}/api/tags");
                    let client = build_probe_http_client(&tags_url, Duration::from_secs(5))?;
                    match client.get(&tags_url).send().await {
                        Ok(resp) => {
                            let status = resp.status().as_u16();
                            let body = resp.text().await.unwrap_or_default();
                            if !(200..300).contains(&status) {
                                let msg = extract_upstream_error_detail(status, &body);
                                return Ok(build_ai_test_response(
                                    &settings,
                                    started,
                                    false,
                                    Some(status),
                                    Vec::new(),
                                    &msg,
                                    &secrets,
                                ));
                            }
                            let Ok(payload) = serde_json::from_str::<serde_json::Value>(&body)
                            else {
                                return Ok(build_ai_test_response(
                                    &settings,
                                    started,
                                    false,
                                    Some(status),
                                    Vec::new(),
                                    "Ollama endpoint did not return valid JSON metadata.",
                                    &secrets,
                                ));
                            };
                            let models = extract_ollama_tag_names(&payload);
                            let configured = settings.model.trim();
                            let has_model = !configured.is_empty()
                                && models.iter().any(|m| {
                                    m == configured
                                        || (!configured.contains(':')
                                            && m.starts_with(&format!("{configured}:")))
                                });
                            let message = if models.is_empty() {
                                "Connected to Ollama, but no models are installed yet. Pull a model first.".to_string()
                            } else if has_model {
                                format!(
                                    "Connected to Ollama ({} model(s) installed; '{}' is ready).",
                                    models.len(),
                                    configured
                                )
                            } else {
                                format!(
                                    "Connected to Ollama ({} model(s) installed), but configured model '{}' is not pulled yet.",
                                    models.len(),
                                    configured
                                )
                            };
                            Ok(build_ai_test_response(
                                &settings,
                                started,
                                true,
                                Some(status),
                                models,
                                &message,
                                &secrets,
                            ))
                        }
                        Err(_) => Ok(build_ai_test_response(
                            &settings,
                            started,
                            false,
                            None,
                            Vec::new(),
                            "Ollama is not reachable on this local address.",
                            &secrets,
                        )),
                    }
                }
                AiProviderKind::OpenAiApi
                | AiProviderKind::OpenAiOAuth
                | AiProviderKind::OpenRouter
                | AiProviderKind::CustomOpenAiCompatible => {
                    let base_url = match (settings.provider, custom_base) {
                        (_, Some(url)) => url,
                        (AiProviderKind::OpenAiApi | AiProviderKind::OpenAiOAuth, None) => {
                            rytm_services::ai::OPENAI_API_BASE_URL
                        }
                        (AiProviderKind::OpenRouter, None) => {
                            rytm_services::ai::OPENROUTER_API_BASE_URL
                        }
                        (AiProviderKind::CustomOpenAiCompatible, None) => {
                            return Ok(build_ai_test_response(
                                &settings,
                                started,
                                false,
                                None,
                                Vec::new(),
                                "Base URL is required for custom OpenAI-compatible providers.",
                                &secrets,
                            ));
                        }
                        _ => unreachable!(),
                    };

                    if settings.provider != AiProviderKind::CustomOpenAiCompatible
                        && auth_secret.is_none()
                    {
                        return Ok(build_ai_test_response(
                            &settings,
                            started,
                            false,
                            None,
                            Vec::new(),
                            &format!(
                                "No credentials configured for '{}'. Save an API key or connect OAuth first.",
                                settings.provider.key()
                            ),
                            &secrets,
                        ));
                    }

                    let trimmed = base_url.trim_end_matches('/');
                    let root = trimmed.strip_suffix("/chat/completions").unwrap_or(trimmed);
                    let probe_url = format!("{root}/models");
                    let client = build_probe_http_client(&probe_url, Duration::from_secs(8))?;
                    let mut req = client.get(&probe_url);
                    if let Some(secret) = auth_secret.as_deref() {
                        req = req.bearer_auth(secret);
                    }
                    probe_models_request(
                        req,
                        &settings,
                        started,
                        &secrets,
                        extract_openai_model_ids,
                    )
                    .await
                }
                AiProviderKind::GeminiApi => {
                    let Some(api_key) = auth_secret.as_deref() else {
                        return Ok(build_ai_test_response(
                            &settings,
                            started,
                            false,
                            None,
                            Vec::new(),
                            "No API key configured for 'gemini_api'. Save an API key first.",
                            &secrets,
                        ));
                    };
                    let base = custom_base
                        .unwrap_or(rytm_services::ai::GEMINI_API_BASE_URL)
                        .trim_end_matches('/');
                    let root = base.strip_suffix("/v1beta").unwrap_or(base);
                    let probe_url = format!("{root}/v1beta/models");
                    let client = build_probe_http_client(&probe_url, Duration::from_secs(8))?;
                    let req = client.get(&probe_url).header("x-goog-api-key", api_key);
                    probe_models_request(
                        req,
                        &settings,
                        started,
                        &secrets,
                        extract_gemini_model_ids,
                    )
                    .await
                }
                AiProviderKind::AnthropicApi => {
                    let Some(api_key) = auth_secret.as_deref() else {
                        return Ok(build_ai_test_response(
                            &settings,
                            started,
                            false,
                            None,
                            Vec::new(),
                            "No API key configured for 'anthropic_api'. Save an API key first.",
                            &secrets,
                        ));
                    };
                    let base = custom_base
                        .unwrap_or(rytm_services::ai::ANTHROPIC_API_BASE_URL)
                        .trim_end_matches('/');
                    let root = base
                        .strip_suffix("/v1/messages")
                        .or_else(|| base.strip_suffix("/v1"))
                        .unwrap_or(base);
                    let probe_url = format!("{root}/v1/models");
                    let client = build_probe_http_client(&probe_url, Duration::from_secs(8))?;
                    let req = client.get(&probe_url).header("x-api-key", api_key).header(
                        "anthropic-version",
                        rytm_services::ai::ANTHROPIC_API_VERSION,
                    );
                    probe_models_request(
                        req,
                        &settings,
                        started,
                        &secrets,
                        extract_openai_model_ids,
                    )
                    .await
                }
            }
        })
    }

    fn ai_list_ollama_models(
        &self,
        base_url: Option<String>,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            let requested = base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let raw_url = match requested {
                Some(url) => url,
                None => {
                    let settings = self.inner.ai_settings.read().clone();
                    if settings.provider == AiProviderKind::Ollama {
                        settings
                            .base_url
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(rytm_services::ai::OLLAMA_DEFAULT_BASE_URL)
                            .to_string()
                    } else {
                        rytm_services::ai::OLLAMA_DEFAULT_BASE_URL.to_string()
                    }
                }
            };

            let origin = parse_loopback_ollama_origin(&raw_url)?;
            let normalized_base_url = format!("{origin}/v1");
            let tags_url = format!("{origin}/api/tags");

            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_millis(2500))
                .build()
                .map_err(|e| {
                    BackendError::internal(format!("failed to build Ollama HTTP client: {e}"))
                })?;

            let response = match client.get(&tags_url).send().await {
                Ok(resp) => resp,
                Err(_) => {
                    return Ok(serde_json::json!({
                        "ok": true,
                        "reachable": false,
                        "base_url": normalized_base_url,
                        "models": [],
                        "message": "Ollama is not running on this address.",
                    }));
                }
            };

            if !response.status().is_success() {
                let status = response.status().as_u16();
                return Ok(serde_json::json!({
                    "ok": true,
                    "reachable": false,
                    "base_url": normalized_base_url,
                    "models": [],
                    "message": format!("Ollama returned HTTP {status}."),
                }));
            }

            let Ok(payload) = response.json::<serde_json::Value>().await else {
                return Ok(serde_json::json!({
                    "ok": true,
                    "reachable": false,
                    "base_url": normalized_base_url,
                    "models": [],
                    "message": "Endpoint did not return valid Ollama model metadata.",
                }));
            };

            let models = extract_ollama_tag_names(&payload);
            let message = format!("Found {} model(s).", models.len());
            Ok(serde_json::json!({
                "ok": true,
                "reachable": true,
                "base_url": normalized_base_url,
                "models": models,
                "message": message,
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

            let mut local_index: HashMap<String, Track> = HashMap::new();
            for t in &self.inner.player.read().snapshot.queue.items {
                local_index.entry(t.id.clone()).or_insert_with(|| t.clone());
            }
            if let Ok(liked) = self.inner.db.list_liked() {
                for t in liked {
                    local_index.entry(t.id.clone()).or_insert(t);
                }
            }
            if let Ok(history) = self.inner.db.list_history(200) {
                for t in history {
                    local_index.entry(t.id.clone()).or_insert(t);
                }
            }
            if let Ok(playlists) = self.inner.db.list_playlists() {
                for pl in playlists {
                    for t in pl.tracks {
                        local_index.entry(t.id.clone()).or_insert(t);
                    }
                }
            }

            let mut seen_ids = HashSet::new();
            let mut tracks = Vec::new();
            let mut unresolved_queries = Vec::new();

            for raw_id in req.video_ids {
                if tracks.len() >= 50 {
                    break;
                }
                let clean = raw_id.trim();
                if clean.is_empty() {
                    continue;
                }
                let id = self
                    .innertube()
                    .parse_url(clean)
                    .video_id
                    .unwrap_or_else(|| clean.to_string());
                if id.is_empty() || !seen_ids.insert(id.clone()) {
                    continue;
                }
                let mut found = local_index.get(&id).cloned();
                if found.is_none()
                    && let Ok(mut search) = self.innertube().music_search(&id).await
                {
                    self.filter_unplayable_tracks(&mut search.tracks);
                    found = search.tracks.into_iter().find(|t| t.id == id);
                }
                #[cfg(feature = "rustyoutube")]
                if found.is_none()
                    && let Ok(details) = self.innertube().youtube_video_details(&id).await
                {
                    found = Some(track_from_video(&details.video));
                }
                tracks.push(found.unwrap_or_else(|| fallback_track(&id)));
            }

            for raw_query in req.queries {
                if tracks.len() >= 50 {
                    break;
                }
                let query = raw_query.trim().to_string();
                if query.is_empty() {
                    continue;
                }
                match self.music_search(query.clone(), "songs".to_string()).await {
                    Ok(results) => {
                        if let Some(track) = results
                            .tracks
                            .into_iter()
                            .find(|t| seen_ids.insert(t.id.clone()))
                        {
                            tracks.push(track);
                        } else {
                            unresolved_queries.push(query);
                        }
                    }
                    Err(_) => unresolved_queries.push(query),
                }
            }

            if tracks.is_empty() {
                return Err(BackendError::bad_request(
                    "no tracks could be resolved for playlist proposal",
                ));
            }

            self.hydrate_tracks(&mut tracks);
            let privacy = match req
                .privacy
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("public") => "public",
                Some("unlisted") => "unlisted",
                _ => "private",
            }
            .to_string();
            let proposal = PlaylistProposal {
                queue_copy: None,
                proposal_id: format!("prop-{}", uuid::Uuid::new_v4()),
                name,
                description: req
                    .description
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                target: req.target,
                privacy,
                tracks,
                unresolved_queries,
                rationale: req
                    .rationale
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                created_at_ms: Utc::now().timestamp_millis().max(0) as u64,
            };

            let run_id = req
                .run_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            self.emit_ws(WsEvent::AiStep(serde_json::json!({
                "run_id": run_id,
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
        mut req: ApprovePlaylistProposalRequest,
    ) -> BoxedFut<'_, BackendResult<ApprovePlaylistProposalResponse>> {
        Box::pin(async move {
            let name = req.name.trim().to_string();
            if name.is_empty() {
                return Err(BackendError::bad_request("name must not be empty"));
            }
            if req.tracks.is_empty() {
                return Err(BackendError::bad_request("tracks must not be empty"));
            }
            self.expand_queue_copy(&mut req)?;
            self.hydrate_tracks(&mut req.tracks);
            let description = req
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let privacy = match req
                .privacy
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("public") => "public",
                Some("unlisted") => "unlisted",
                _ => "private",
            }
            .to_string();

            let (playlist_id, playlist_name, track_count) = match req.target {
                PlaylistProposalTarget::Local => {
                    let pl = self
                        .create_playlist(name, description, req.tracks.clone())
                        .await?;
                    let count = pl.tracks.len();
                    (pl.id, pl.name, count)
                }
                PlaylistProposalTarget::YoutubeCloud => {
                    let video_ids: Vec<String> = req.tracks.iter().map(|t| t.id.clone()).collect();
                    let created = self
                        .create_cloud_playlist(
                            name.clone(),
                            description.unwrap_or_default(),
                            privacy,
                            video_ids.clone(),
                        )
                        .await?;
                    let id = created
                        .get("id")
                        .or_else(|| created.get("playlist_id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    (id, name, video_ids.len())
                }
            };

            let snapshot = if req.start_playback {
                if self.current_axis() != AppAxis::Music {
                    let _ = self.switch_axis(AppAxis::Music).await?;
                }
                self.enqueue(EnqueueRequest {
                    tracks: req.tracks,
                    play_now: Some(true),
                    shuffle: Some(false),
                    ..Default::default()
                })
                .await?;
                Some(self.current_snapshot())
            } else {
                None
            };

            Ok(ApprovePlaylistProposalResponse {
                ok: true,
                target: req.target,
                playlist_id,
                playlist_name,
                track_count,
                started_playback: req.start_playback,
                snapshot,
            })
        })
    }

    // ---------------------------------------------------------------- UI command bridge & MCP

    fn ui_execute_command(
        &self,
        action: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<serde_json::Value>> {
        Box::pin(async move {
            self.ui_execute_command_with_timeout(action, UI_COMMAND_TIMEOUT)
                .await
        })
    }

    fn ui_submit_command_result(
        &self,
        result: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<()>> {
        Box::pin(async move {
            let request_id = result
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    BackendError::bad_request("missing request_id in UI command result")
                })?;

            if let Some(tx) = self.inner.pending_ui_commands.lock().remove(request_id) {
                let _ = tx.send(result);
            }
            Ok(())
        })
    }

    fn mcp_handle_rpc(
        &self,
        req: serde_json::Value,
    ) -> BoxedFut<'_, BackendResult<Option<serde_json::Value>>> {
        Box::pin(async move {
            let client = match self.inner.local_endpoint.read().clone() {
                Some((base_url, api_token)) => {
                    crate::mcp::McpBridgeClient::new(base_url, api_token)
                }
                None => crate::mcp::McpBridgeClient::discover_or_lazy(
                    Some(&self.inner.data_dir),
                    None,
                    None,
                ),
            };
            Ok(crate::mcp::handle_jsonrpc_request(req, &client).await)
        })
    }
}

impl LiveBackend {
    fn require_cloud_auth(&self) -> BackendResult<()> {
        if !self.inner.account_status.read().signed_in || !self.innertube().is_authenticated() {
            return Err(BackendError::bad_request(
                "YouTube Music account sign-in is required for cloud playlists",
            ));
        }
        Ok(())
    }

    async fn ui_execute_command_with_timeout(
        &self,
        action: serde_json::Value,
        timeout: Duration,
    ) -> BackendResult<serde_json::Value> {
        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel::<serde_json::Value>();
        self.inner
            .pending_ui_commands
            .lock()
            .insert(request_id.clone(), tx);

        self.emit_ws(WsEvent::UiCommand {
            request_id: request_id.clone(),
            action,
        });

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => {
                self.inner.pending_ui_commands.lock().remove(&request_id);
                Err(BackendError::internal(
                    "UI command bridge channel closed before receiving renderer result",
                ))
            }
            Err(_) => {
                self.inner.pending_ui_commands.lock().remove(&request_id);
                Err(BackendError::internal(format!(
                    "timed out waiting for UI command result (request_id={request_id})"
                )))
            }
        }
    }
}

fn load_ai_settings(data_dir: &Path) -> AiProviderSettings {
    let path = data_dir.join(AI_CONFIG_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return AiProviderSettings::default(),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "failed to read ai-config.json; using defaults");
            return AiProviderSettings::default();
        }
    };
    match serde_json::from_slice::<AiProviderSettings>(&bytes) {
        Ok(mut settings) => {
            settings.max_steps = settings.max_steps.clamp(1, 16);
            if validate_ai_base_url(&settings).is_err() {
                tracing::warn!(
                    provider = settings.provider.key(),
                    "ignoring an untrusted AI base URL in ai-config.json"
                );
                settings.base_url = None;
            }
            if validate_ai_oauth_urls(&settings).is_err() {
                tracing::warn!(
                    provider = settings.provider.key(),
                    "ignoring untrusted OAuth endpoints in ai-config.json"
                );
                settings.oauth_authorize_url = None;
                settings.oauth_token_url = None;
            }
            settings
        }
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "corrupt ai-config.json; using defaults");
            AiProviderSettings::default()
        }
    }
}

fn save_ai_settings(data_dir: &Path, settings: &AiProviderSettings) -> BackendResult<()> {
    use std::io::Write as _;

    std::fs::create_dir_all(data_dir).map_err(|e| {
        BackendError::internal(format!(
            "failed to create data dir {}: {e}",
            data_dir.display()
        ))
    })?;
    let path = data_dir.join(AI_CONFIG_FILE);
    let part = data_dir.join(format!("{AI_CONFIG_FILE}.part"));
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|e| BackendError::internal(format!("failed to serialize ai-config.json: {e}")))?;

    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&part)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&part);
        return Err(BackendError::internal(format!(
            "failed to write {}: {e}",
            part.display()
        )));
    }
    if let Err(e) = std::fs::rename(&part, &path) {
        let _ = std::fs::remove_file(&part);
        return Err(BackendError::internal(format!(
            "failed to rename {} to {}: {e}",
            part.display(),
            path.display()
        )));
    }
    Ok(())
}

fn load_ai_secret_store(data_dir: &Path) -> BackendResult<AiSecretStore> {
    match load_encrypted_blob(data_dir, AI_SECRETS_FILE, AI_SECRETS_ENTROPY) {
        Ok(None) => Ok(AiSecretStore::default()),
        Ok(Some(bytes)) => serde_json::from_slice::<AiSecretStore>(&bytes)
            .map_err(|e| BackendError::internal(format!("failed to parse AI secret store: {e}"))),
        Err(e) => Err(BackendError::internal(format!(
            "failed to decrypt AI secret store: {e}"
        ))),
    }
}

fn save_ai_secret_store(data_dir: &Path, store: &AiSecretStore) -> BackendResult<()> {
    if store.api_keys.is_empty() && store.oauth_tokens.is_empty() {
        return delete_encrypted_blob(data_dir, AI_SECRETS_FILE)
            .map_err(|e| BackendError::internal(format!("failed to delete AI secret store: {e}")));
    }
    let bytes = serde_json::to_vec(store)
        .map_err(|e| BackendError::internal(format!("failed to serialize AI secret store: {e}")))?;
    save_encrypted_blob(data_dir, AI_SECRETS_FILE, AI_SECRETS_ENTROPY, &bytes)
        .map_err(|e| BackendError::internal(format!("failed to encrypt AI secret store: {e}")))
}

fn ai_provider_allows_custom_base_url(provider: AiProviderKind) -> bool {
    !matches!(
        provider,
        AiProviderKind::OpenAiApi
            | AiProviderKind::OpenAiOAuth
            | AiProviderKind::OpenRouter
            | AiProviderKind::CodexCli
            | AiProviderKind::GeminiApi
            | AiProviderKind::AnthropicApi
    )
}

fn validate_ai_base_url(settings: &AiProviderSettings) -> BackendResult<()> {
    rytm_services::ai::validate_ai_base_url(settings)
        .map_err(|err| BackendError::bad_request(err.to_string()))
}

fn validate_ai_oauth_urls(settings: &AiProviderSettings) -> BackendResult<()> {
    rytm_services::ai::validate_ai_oauth_urls(settings)
        .map_err(|err| BackendError::bad_request(err.to_string()))
}

fn persist_ai_settings_change(
    data_dir: &Path,
    previous: &mut AiProviderSettings,
    candidate: &AiProviderSettings,
) -> BackendResult<()> {
    validate_ai_base_url(candidate)?;
    validate_ai_oauth_urls(candidate)?;
    let provider_changed = previous.provider != candidate.provider;
    let clear_previous = provider_changed
        && previous.base_url.is_some()
        && ai_provider_allows_custom_base_url(previous.provider);
    let prior_base_url = if provider_changed {
        None
    } else {
        previous.base_url.as_ref()
    };
    let clear_candidate = ai_provider_allows_custom_base_url(candidate.provider)
        && candidate.base_url.as_ref() != prior_base_url;
    if clear_previous || clear_candidate {
        let mut store = load_ai_secret_store(data_dir)?;
        for provider in [
            clear_previous.then_some(previous.provider),
            clear_candidate.then_some(candidate.provider),
        ]
        .into_iter()
        .flatten()
        {
            store.remove_api_key(provider);
            store.remove_oauth_token(provider);
        }
        save_ai_secret_store(data_dir, &store)?;
    }
    save_ai_settings(data_dir, candidate)?;
    *previous = candidate.clone();
    Ok(())
}

fn apply_optional_string(body: &serde_json::Value, key: &str, target: &mut Option<String>) {
    if let Some(val) = body.get(key) {
        *target = val
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
}

fn apply_ai_settings_patch(
    settings: &mut AiProviderSettings,
    body: &serde_json::Value,
) -> BackendResult<()> {
    let prev_provider = settings.provider;
    if let Some(raw_provider) = body.get("provider").and_then(serde_json::Value::as_str) {
        let trimmed = raw_provider.trim();
        if !trimmed.is_empty() {
            settings.provider = AiProviderKind::parse_loose(trimmed).ok_or_else(|| {
                BackendError::bad_request(format!("unknown AI provider: {trimmed}"))
            })?;
        }
    }
    let explicit_model = body
        .get("model")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(model) = explicit_model {
        settings.model = model.to_string();
    } else if settings.provider != prev_provider
        && (settings.model.trim().is_empty() || settings.model == prev_provider.default_model())
    {
        settings.model = settings.provider.default_model().to_string();
    }
    if settings.provider != prev_provider {
        settings.base_url = None;
        settings.oauth_authorize_url = None;
        settings.oauth_token_url = None;
    }
    apply_optional_string(body, "base_url", &mut settings.base_url);
    validate_ai_base_url(settings)?;
    apply_optional_string(body, "oauth_client_id", &mut settings.oauth_client_id);
    apply_optional_string(
        body,
        "oauth_authorize_url",
        &mut settings.oauth_authorize_url,
    );
    apply_optional_string(body, "oauth_token_url", &mut settings.oauth_token_url);
    validate_ai_oauth_urls(settings)?;
    apply_optional_string(body, "oauth_scopes", &mut settings.oauth_scopes);

    if let Some(steps) = body.get("max_steps").and_then(serde_json::Value::as_u64) {
        settings.max_steps = (steps as usize).clamp(1, 16);
    }
    if let Some(confirm) = body
        .get("confirm_destructive")
        .and_then(serde_json::Value::as_bool)
    {
        settings.confirm_destructive = confirm;
    }
    Ok(())
}

fn sanitized_ai_config_json(
    settings: &AiProviderSettings,
    store: &AiSecretStore,
    codex_status: Option<&crate::ai_agent::CodexCliStatus>,
) -> serde_json::Value {
    const ALL_PROVIDERS: [AiProviderKind; 8] = [
        AiProviderKind::CodexCli,
        AiProviderKind::OpenAiOAuth,
        AiProviderKind::OpenAiApi,
        AiProviderKind::OpenRouter,
        AiProviderKind::GeminiApi,
        AiProviderKind::AnthropicApi,
        AiProviderKind::Ollama,
        AiProviderKind::CustomOpenAiCompatible,
    ];

    let has_api_key = store.get_api_key(settings.provider).is_some();
    let oauth_token = store.get_oauth_token(settings.provider);
    let (oauth_connected, has_credentials, connected, account_label) =
        if settings.provider == AiProviderKind::CodexCli {
            let logged_in = codex_status.is_some_and(|s| s.logged_in);
            let label = codex_status.and_then(|s| s.account_label.clone());
            (logged_in, logged_in, logged_in, label)
        } else {
            let oa_ok = oauth_token.is_some_and(|t| !t.access_token.trim().is_empty());
            let has_creds = store.resolve_secret(settings.provider).is_some();
            let local_server = settings.provider == AiProviderKind::CustomOpenAiCompatible
                && settings
                    .base_url
                    .as_deref()
                    .and_then(|raw| reqwest::Url::parse(raw.trim()).ok())
                    .is_some_and(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.host_str().is_some_and(is_loopback_host)
                    });
            let conn = has_creds || settings.provider == AiProviderKind::Ollama || local_server;
            let label = oauth_token.and_then(|t| t.account_label.clone());
            (oa_ok, has_creds, conn, label)
        };
    let providers_configured: Vec<&'static str> = ALL_PROVIDERS
        .into_iter()
        .filter(|kind| {
            store.get_api_key(*kind).is_some()
                || store
                    .get_oauth_token(*kind)
                    .is_some_and(|t| !t.access_token.trim().is_empty())
        })
        .map(AiProviderKind::key)
        .collect();
    let defaults = ALL_PROVIDERS
        .into_iter()
        .map(|provider| (provider.key(), provider.default_model()))
        .collect::<std::collections::BTreeMap<_, _>>();

    serde_json::json!({
        "provider": settings.provider.key(),
        "provider_default_models": defaults,
        "model": settings.model,
        "base_url": settings.base_url,
        "oauth_client_id": settings.oauth_client_id,
        "oauth_authorize_url": settings.oauth_authorize_url,
        "oauth_token_url": settings.oauth_token_url,
        "oauth_scopes": settings.oauth_scopes,
        "max_steps": settings.max_steps,
        "confirm_destructive": settings.confirm_destructive,
        "has_credentials": has_credentials,
        "has_api_key": has_api_key,
        "oauth_connected": oauth_connected,
        "connected": connected,
        "account_label": account_label,
        "codex_installed": codex_status.map(|s| s.installed),
        "codex_status": codex_status.map(|s| s.status_text.clone()),
        "providers_configured": providers_configured,
    })
}

fn bundle_has_lyrics(bundle: &LyricsBundle) -> bool {
    bundle.synced
        || !bundle.lines.is_empty()
        || bundle
            .plain
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
}

/// Every source answered and none has lyrics for this song. Kept for a few days, so a song
/// without lyrics is not searched for again at each play.
const NO_LYRICS_FOUND: &str = "none";

fn bundle_is_cacheable(bundle: &LyricsBundle) -> bool {
    bundle.instrumental || bundle_has_lyrics(bundle) || bundle.source == NO_LYRICS_FOUND
}

fn lyrics_cache_key(track_id: &str) -> String {
    format!("v6:{track_id}")
}

fn preferred_lyrics_caption_langs(title: &str, artist: &str, app_locale: &str) -> Vec<String> {
    let mut has_kana = false;
    let mut has_hangul = false;
    let mut has_thai = false;
    let mut has_cyrillic = false;
    let mut has_arabic = false;
    let mut has_cjk = false;

    for ch in title.chars().chain(artist.chars()) {
        match ch {
            '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}' | '\u{FF66}'..='\u{FF9F}' => {
                has_kana = true;
            }
            '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' => {
                has_hangul = true;
            }
            '\u{0E00}'..='\u{0E7F}' => has_thai = true,
            '\u{0400}'..='\u{04FF}' => has_cyrillic = true,
            '\u{0600}'..='\u{06FF}' => has_arabic = true,
            '\u{4E00}'..='\u{9FFF}' => has_cjk = true,
            _ => {}
        }
    }

    let locale_base = app_locale
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    if has_kana {
        vec!["ja".to_string()]
    } else if has_hangul {
        vec!["ko".to_string()]
    } else if has_thai {
        vec!["th".to_string()]
    } else if has_cyrillic {
        vec!["ru".to_string()]
    } else if has_arabic {
        vec!["ar".to_string()]
    } else if has_cjk {
        if locale_base.starts_with("ja") {
            vec!["ja".to_string(), "zh".to_string()]
        } else {
            vec!["zh".to_string(), "ja".to_string()]
        }
    } else {
        let mut langs = vec!["en".to_string()];
        if !locale_base.is_empty() && locale_base != "auto" && locale_base != "en" {
            langs.push(locale_base);
        }
        langs
    }
}

async fn resolve_lyrics_cascade(
    lyrics_client: &LyricsClient,
    innertube: Option<&InnerTubeClient>,
    id: &str,
    title: &str,
    artist: &str,
    duration_ms: u64,
    app_locale: &str,
    allow_instrumental: bool,
) -> LyricsBundle {
    let preferred_langs = preferred_lyrics_caption_langs(title, artist, app_locale);
    resolve_lyrics_cascade_with(
        lyrics_client,
        innertube.is_some(),
        || async move {
            let Some(it) = innertube else {
                return Ok(None);
            };
            it.music_lyrics(id).await.map_err(|e| e.to_string())
        },
        || async move {
            let Some(it) = innertube else {
                return Err("innertube unavailable".to_string());
            };
            let lang_refs: Vec<&str> = preferred_langs.iter().map(String::as_str).collect();
            it.fetch_captions_vtt_preferred(id, &lang_refs, false)
                .await
                .map_err(|e| e.to_string())
        },
        id,
        title,
        artist,
        duration_ms,
        allow_instrumental,
    )
    .await
}

async fn resolve_lyrics_cascade_with<M, MFut, C, CFut>(
    lyrics_client: &LyricsClient,
    has_yt_source: bool,
    fetch_music_lyrics: M,
    fetch_captions_vtt: C,
    id: &str,
    title: &str,
    artist: &str,
    duration_ms: u64,
    allow_instrumental: bool,
) -> LyricsBundle
where
    M: FnOnce() -> MFut,
    MFut: std::future::Future<Output = Result<Option<LyricsBundle>, String>>,
    C: FnOnce() -> CFut,
    CFut: std::future::Future<Output = Result<String, String>>,
{
    let has_meta = !(title.trim().is_empty() && artist.trim().is_empty());
    let has_yt_id = !id.trim().is_empty() && !id.starts_with("local:");

    // False once a source could not be asked: "nothing found" may then only mean "offline".
    let mut everyone_answered = true;

    // Stage 1: YouTube Music native timed/plain lyrics (exact video_id cues).
    let mut yt_plain_fallback: Option<LyricsBundle> = None;
    if has_yt_id && has_yt_source {
        match fetch_music_lyrics().await {
            Ok(Some(yt_bundle)) if yt_bundle.synced && !yt_bundle.lines.is_empty() => {
                return yt_bundle;
            }
            Ok(Some(yt_bundle)) if bundle_has_lyrics(&yt_bundle) => {
                yt_plain_fallback = Some(yt_bundle);
            }
            Ok(_) => {}
            Err(err) => {
                everyone_answered = false;
                tracing::debug!(track_id = %id, error = %err, "ytmusic lyrics fetch failed");
            }
        }
    }

    // Stage 2: LRCLIB (with duration-proximity scoring).
    let mut bundle = if !has_meta {
        LyricsBundle::empty(id, "lrclib")
    } else {
        match lyrics_client
            .fetch_lyrics_opts(id, title, artist, duration_ms, allow_instrumental)
            .await
        {
            Ok(b) => b,
            Err(err) => {
                everyone_answered = false;
                tracing::debug!(track_id = %id, error = %err, "lrclib lyrics fetch failed");
                LyricsBundle::empty(id, "lrclib")
            }
        }
    };

    if bundle.instrumental {
        return yt_plain_fallback.unwrap_or(bundle);
    }

    // Stage 3: Plain YouTube Music lyrics fallback.
    if !bundle_has_lyrics(&bundle)
        && let Some(yt_plain) = yt_plain_fallback
    {
        bundle = yt_plain;
    }

    // Stage 4: Lyrics.ovh, or else YouTube captions (WEBVTT). Both are slow to say no, so they
    // are asked together.
    if !bundle_has_lyrics(&bundle) {
        let (ovh, captions) = tokio::join!(
            async {
                match has_meta {
                    true => lyrics_client.fetch_lyrics_ovh(id, title, artist).await,
                    false => Ok(None),
                }
            },
            async {
                match has_yt_id && has_yt_source {
                    true => Some(fetch_captions_vtt().await),
                    false => None,
                }
            },
        );
        match ovh {
            Ok(Some(ovh_bundle)) if bundle_has_lyrics(&ovh_bundle) => {
                bundle = ovh_bundle;
            }
            Ok(_) => {}
            Err(err) => {
                everyone_answered = false;
                tracing::debug!(track_id = %id, error = %err, "lyrics.ovh fallback failed");
            }
        }
        match captions.filter(|_| !bundle_has_lyrics(&bundle)) {
            None => {}
            Some(Ok(vtt)) => {
                let lines = rytm_services::lyrics::parse_vtt(&vtt);
                if !lines.is_empty() {
                    let plain = lines
                        .iter()
                        .map(|line| line.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    bundle = LyricsBundle {
                        track_id: id.to_string(),
                        synced: true,
                        instrumental: false,
                        source: "youtube:captions".to_string(),
                        lines,
                        plain: (!plain.is_empty()).then_some(plain),
                    };
                }
            }
            Some(Err(err)) => {
                tracing::debug!(track_id = %id, error = %err, "youtube captions lyrics fallback failed");
            }
        }
    }

    if has_meta && everyone_answered && !bundle.instrumental && !bundle_has_lyrics(&bundle) {
        bundle = LyricsBundle::empty(id, NO_LYRICS_FOUND);
    }
    bundle.sanitize();
    bundle
}

const OLLAMA_LOOPBACK_ERROR: &str =
    "Ollama base_url must point to localhost (127.0.0.1 / localhost / ::1)";

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "[::1]" | "::1"
    )
}

fn parse_loopback_ollama_origin(raw_url: &str) -> BackendResult<String> {
    let parsed = reqwest::Url::parse(raw_url.trim())
        .map_err(|_| BackendError::bad_request(OLLAMA_LOOPBACK_ERROR))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(BackendError::bad_request(OLLAMA_LOOPBACK_ERROR));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| BackendError::bad_request(OLLAMA_LOOPBACK_ERROR))?;
    if !is_loopback_host(host) {
        return Err(BackendError::bad_request(OLLAMA_LOOPBACK_ERROR));
    }
    Ok(match parsed.port() {
        Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
        None => format!("{}://{}", parsed.scheme(), host),
    })
}

fn build_probe_http_client(url: &str, timeout: Duration) -> BackendResult<reqwest::Client> {
    let is_loopback = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false);
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if is_loopback {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| BackendError::internal(format!("failed to build probe HTTP client: {e}")))
}

fn redact_secrets(text: &str, secrets: &[Option<&str>]) -> String {
    let mut out = text.to_string();
    for secret in secrets.iter().flatten() {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            out = out.replace(trimmed, "[REDACTED]");
        }
        if !secret.is_empty() && *secret != trimmed {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    const MAX_MESSAGE_CHARS: usize = 320;
    if out.chars().count() > MAX_MESSAGE_CHARS {
        let truncated: String = out.chars().take(MAX_MESSAGE_CHARS).collect();
        format!("{truncated}...")
    } else {
        out
    }
}

fn extract_upstream_error_detail(status: u16, body: &str) -> String {
    let parsed_msg = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| e.as_str())
                })
                .or_else(|| v.get("message").and_then(|m| m.as_str()))
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty());

    let detail = parsed_msg.unwrap_or_else(|| body.trim().to_string());
    if detail.is_empty() {
        format!("Provider returned HTTP {status}.")
    } else {
        format!("HTTP {status}: {detail}")
    }
}

fn extract_ollama_tag_names(payload: &serde_json::Value) -> Vec<String> {
    payload
        .get("models")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(serde_json::Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_openai_model_ids(payload: &serde_json::Value) -> Vec<String> {
    payload
        .get("data")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(30)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_gemini_model_ids(payload: &serde_json::Value) -> Vec<String> {
    payload
        .get("models")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(serde_json::Value::as_str))
                .map(str::trim)
                .map(|s| s.strip_prefix("models/").unwrap_or(s))
                .filter(|s| !s.is_empty())
                .take(30)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn build_ai_test_response(
    settings: &AiProviderSettings,
    started: Instant,
    ok: bool,
    status_code: Option<u16>,
    models: Vec<String>,
    message: &str,
    secrets: &[Option<&str>],
) -> serde_json::Value {
    serde_json::json!({
        "ok": ok,
        "provider": settings.provider.key(),
        "model": settings.model,
        "latency_ms": started.elapsed().as_millis() as u64,
        "status_code": status_code,
        "models": models,
        "message": redact_secrets(message, secrets),
    })
}

async fn probe_models_request(
    req: reqwest::RequestBuilder,
    settings: &AiProviderSettings,
    started: Instant,
    secrets: &[Option<&str>],
    parse_models: fn(&serde_json::Value) -> Vec<String>,
) -> BackendResult<serde_json::Value> {
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let msg = extract_upstream_error_detail(status, &body);
                return Ok(build_ai_test_response(
                    settings,
                    started,
                    false,
                    Some(status),
                    Vec::new(),
                    &msg,
                    secrets,
                ));
            }
            let models = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .map(|payload| parse_models(&payload))
                .unwrap_or_default();
            let msg = if models.is_empty() {
                format!("Connected to {}.", settings.provider.key())
            } else {
                format!(
                    "Connected to {} ({} model(s) available).",
                    settings.provider.key(),
                    models.len()
                )
            };
            Ok(build_ai_test_response(
                settings,
                started,
                true,
                Some(status),
                models,
                &msg,
                secrets,
            ))
        }
        Err(err) => Ok(build_ai_test_response(
            settings,
            started,
            false,
            None,
            Vec::new(),
            &format!("Connection failed: {err}"),
            secrets,
        )),
    }
}

fn map_service_err(err: ServiceError) -> BackendError {
    match err {
        ServiceError::Io(io_err) if io_err.kind() == std::io::ErrorKind::InvalidInput => {
            BackendError::bad_request(io_err.to_string())
        }
        ServiceError::Status { .. } | ServiceError::Http(_) => {
            BackendError::Upstream(err.to_string())
        }
        other => BackendError::internal(other.to_string()),
    }
}

fn open_oauth_browser(raw: &str) -> BackendResult<()> {
    let url = parse_oauth_browser_url(raw)?;
    open_with_system(url.as_str());
    Ok(())
}

fn parse_oauth_browser_url(raw: &str) -> BackendResult<reqwest::Url> {
    let invalid = || BackendError::bad_request("OAuth browser URL must be a valid HTTPS URL");
    if !raw
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        || raw[8..].starts_with('/')
        || raw
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

/// Opens a web address in the browser, or a folder in the file manager.
#[cfg(all(windows, not(test)))]
fn open_with_system(target: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt as _;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = OsStr::new(target).encode_wide().chain(Some(0)).collect();
    // SAFETY: `op` and `file` are valid null-terminated UTF-16 strings that outlive the call.
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if rc <= 32 {
        tracing::warn!(rc, "ShellExecuteW could not open the target");
    }
}

#[cfg(all(not(windows), not(test)))]
fn open_with_system(target: &str) {
    #[cfg(target_os = "macos")]
    let cmd_name = "open";
    #[cfg(not(target_os = "macos"))]
    let cmd_name = "xdg-open";

    let res = std::process::Command::new(cmd_name)
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(err) = res {
        tracing::warn!(error = %err, cmd = cmd_name, "could not open the target");
    }
}

#[cfg(test)]
fn open_with_system(_target: &str) {}

/// Resolve the application's data directory (`rytm-portable` next to the binary
/// in portable mode, or `rytm_win::ipc::default_data_dir()` otherwise).
pub fn resolve_data_dir(portable: bool) -> PathBuf {
    if portable {
        rytm_core::config::resolve_config_dir(true)
            .unwrap_or_else(|_| PathBuf::from("rytm-portable"))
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

    #[test]
    fn chord_reservation_waits_for_current_stand_in_and_resumes_logical_ids_once() {
        use ChordChartRequest::*;
        let mut queue = ChordChartCoordinator::default();
        queue.pending.push_back(("next".into(), Prefetch));
        queue
            .waiting_for_audio
            .insert("current".into(), ("blob".into(), Active));
        queue
            .waiting_for_audio
            .insert("other".into(), ("blob".into(), Explicit));
        assert!(queue.reserve_next(Some("current")).is_none());
        assert!(queue.take_audio_waiters("current").is_empty());
        let resumed = queue.take_audio_waiters("blob");
        assert_eq!(resumed.len(), 2);
        assert!(queue.take_audio_waiters("blob").is_empty());
        queue.pending.extend(resumed);
        let (id, priority) = queue.reserve_next(Some("current")).unwrap();
        assert_eq!(id, "current");
        assert!(priority == Active);
        assert!(queue.reserve_next(Some("current")).is_none());
        queue.reserved.take();
        assert_eq!(queue.reserve_next(None).unwrap().0, "other");
    }

    #[test]
    fn chord_reservation_yields_until_submission_and_recovers_on_cancel() {
        use ChordChartJobStage::*;
        use ChordChartRequest::*;
        for stage in [Queued, StartingEngine, Transcribing] {
            let mut queue = ChordChartCoordinator {
                worker_running: true,
                ..Default::default()
            };
            queue.pending.push_back(("next".into(), Prefetch));
            queue.reserve_next(None).unwrap();
            queue.jobs.insert(
                "next".into(),
                ChordChartUpdate {
                    track_id: "next".into(),
                    stage,
                    message: None,
                    chart: None,
                },
            );
            queue.pending.push_back(("current".into(), Active));
            let deferred = queue.yield_to_current(Some("current"));
            if stage == Transcribing {
                assert!(deferred.is_none());
                assert!(queue.reserve_next(Some("current")).is_none());
            } else {
                queue.pending.push_back(deferred.unwrap());
                assert_eq!(queue.reserve_next(Some("current")).unwrap().0, "current");
                queue.reserved.take();
                assert_eq!(queue.reserve_next(None).unwrap().0, "next");
            }
            let failed = queue.cancel_worker().remove(0);
            assert_eq!(failed.stage, Failed);
            assert_eq!(failed.track_id, "next");
            assert!(!queue.worker_running);
            assert!(queue.reserved.is_none());
            assert!(queue.pending.is_empty());
            assert!(queue.cancel_worker().is_empty());
        }
    }

    #[tokio::test]
    async fn hidden_recommendations_preserve_cached_home_library_and_playback() {
        let (dir, backend) = security_test_backend();
        let a = fallback_track("abc01234567");
        let b = fallback_track("aBc01234567");
        let home = MusicHomeData {
            quick_picks: vec![a.clone(), b.clone(), a.clone()],
            sections: vec![
                rytm_core::MusicHomeSection {
                    title: "solo".into(),
                    items: vec![a.clone()],
                },
                rytm_core::MusicHomeSection {
                    title: "duo".into(),
                    items: vec![a.clone(), b.clone()],
                },
            ],
            ..Default::default()
        };
        let db = &backend.inner.db;
        db.toggle_like(&a).unwrap();
        db.record_listen(&a, 40_000).unwrap();
        let playlist = db.create_playlist("saved", None, vec![a.clone()]).unwrap();
        let liked = db.list_liked().unwrap();
        let history = db.list_history(2).unwrap();
        let playlist = db.get_playlist(&playlist.id).unwrap().unwrap();
        let queue = backend.get_queue().await.unwrap();
        let generation = backend.inner.feed_cache_gen.load(Ordering::Acquire);
        *backend.inner.home_cache.write() = Some((Instant::now(), generation, home.clone()));
        let original = backend.music_home().await.unwrap();

        let track = HiddenRecommendation {
            id: a.id.clone(),
            title: "  同じ\n曲名  ".into(),
            artist: "家".repeat(550),
        };
        backend
            .set_recommendation_hidden(track.clone(), true)
            .await
            .unwrap();
        let hidden = backend.hidden_recommendations().await.unwrap();
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].title, "同じ曲名");
        assert_eq!(hidden[0].artist.chars().count(), 512);
        let filtered = backend.music_home().await.unwrap();
        assert_eq!(filtered.quick_picks.len(), 1);
        assert_eq!(filtered.quick_picks[0].id, b.id);
        assert_eq!(filtered.sections.len(), 1);
        assert_eq!(filtered.sections[0].items, filtered.quick_picks);
        assert_eq!(db.list_liked().unwrap(), liked);
        assert_eq!(db.list_history(2).unwrap(), history);
        assert_eq!(
            db.get_playlist(&playlist.id).unwrap().as_ref(),
            Some(&playlist)
        );
        assert_eq!(backend.get_queue().await.unwrap(), queue);

        assert_eq!(backend.inner.home_cache.read().as_ref().unwrap().2, home);
        backend
            .set_recommendation_hidden(track, false)
            .await
            .unwrap();
        assert!(backend.hidden_recommendations().await.unwrap().is_empty());
        assert_eq!(backend.music_home().await.unwrap(), original);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_metadata_never_opens_an_older_link_over_newer_playback() {
        let (dir, backend) = security_test_backend();
        {
            let first = backend.begin_link_lookup();
            let second = backend.begin_link_lookup();
            assert!(!first());
            assert!(second());
            backend.stop_playback();
            assert!(!second());
        }
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shared_links_keep_the_start_time_on_both_axes_and_explicit_zero_wins() {
        for axis in [AppAxis::Music, AppAxis::YouTube] {
            for (link, requested, expected) in [
                ("https://youtu.be/AbCd0123-_Z?t=1m15s", None, Some(75_000)),
                ("https://youtu.be/AbCd0123-_Z?t=0s", None, Some(0)),
                ("https://youtu.be/AbCd0123-_Z?t=99999999999", None, None),
                (
                    "https://music.youtube.com/watch?v=AbCd0123-_Z#t=38",
                    Some(0),
                    Some(0),
                ),
                (
                    "https://www.youtube.com/watch?v=AbCd0123-_Z&start=8",
                    None,
                    Some(8_000),
                ),
                ("AbCd0123-_Z", None, None),
            ] {
                let mut request = PlayRequest {
                    axis: Some(axis),
                    video_id: Some(link.into()),
                    position_ms: requested,
                    ..Default::default()
                };
                resolve_play_link(&mut request).unwrap();
                assert_eq!(request.video_id.as_deref(), Some("AbCd0123-_Z"));
                assert_eq!(request.position_ms, expected);
                assert_eq!(request.axis, Some(axis));
            }
        }
        let mut other = PlayRequest {
            video_id: Some("https://example.org/watch?v=AbCd0123-_Z".into()),
            ..Default::default()
        };
        assert!(resolve_play_link(&mut other).is_err());
    }

    fn security_test_backend() -> (PathBuf, LiveBackend) {
        let dir = std::env::temp_dir().join(format!("rytm-boundary-test-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        (dir, backend)
    }

    #[tokio::test]
    async fn settings_updates_cannot_change_config_file_only_fields() {
        let (dir, backend) = security_test_backend();
        let manager = ConfigManager::from_dir(&dir);
        let original = backend.get_config().await.unwrap();
        for edit in [
            |cfg: &mut AppConfig| cfg.yt_dlp_path = Some("custom-yt-dlp".into()),
            |cfg: &mut AppConfig| cfg.cookies_path = Some("cookies.txt".into()),
            |cfg: &mut AppConfig| cfg.invidious_url = Some("https://invidious.example".into()),
        ] {
            let mut candidate = original.clone();
            edit(&mut candidate);
            candidate.theme = "aurora-shard".into();
            assert!(matches!(backend.update_config(candidate).await,
                Err(BackendError::BadRequest(message)) if message ==
                "yt_dlp_path, cookies_path, and invidious_url can only be changed directly in config.toml"));
            assert_eq!(backend.get_config().await.unwrap().theme, original.theme);
            assert!(!manager.config_path().exists());
        }
        let from_file = AppConfig {
            yt_dlp_path: Some("custom-yt-dlp".into()),
            cookies_path: Some("cookies.txt".into()),
            invidious_url: Some("https://invidious.example".into()),
            ..original
        };
        manager.save(&from_file).unwrap();
        drop(backend);
        let backend = LiveBackend::new(manager, dir.clone(), AppAxis::Music, true).unwrap();
        let mut config = backend.get_config().await.unwrap();
        assert_eq!(config.yt_dlp_path, from_file.yt_dlp_path);
        assert_eq!(config.cookies_path, from_file.cookies_path);
        assert_eq!(config.invidious_url, from_file.invidious_url);
        config.theme = "aurora-shard".into();
        assert_eq!(
            backend.update_config(config).await.unwrap().theme,
            "aurora-shard"
        );
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn oauth_browser_accepts_https_and_rejects_unsafe_input() {
        for raw in [
            "https://auth.openai.com/oauth/authorize?scope=openid%20profile",
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2F127.0.0.1%3A1234",
        ] {
            assert!(open_oauth_browser(raw).is_ok(), "{raw}");
        }
        for raw in [
            "http://auth.openai.com/oauth/authorize",
            "file:///C:/Windows/explorer.exe",
            "javascript:alert(1)",
            r"\\server\share\file",
            "https://",
            "https:///auth.openai.com",
            "https://auth.openai.com/space here",
            "https://auth.openai.com/\npath",
            "https://auth.openai.com/\u{0}",
            "https://user@auth.openai.com/",
        ] {
            assert!(
                matches!(open_oauth_browser(raw), Err(BackendError::BadRequest(_))),
                "{raw:?}"
            );
        }
    }

    #[tokio::test]
    async fn resolved_audio_input_preserves_user_agent_and_refresh() {
        let (dir, backend) = security_test_backend();
        let input = backend.url_input_with_refresh(
            "video-id",
            "https://example.com/audio".into(),
            Some("Fixture UA".into()),
        );
        let AudioInput::UrlWithHeaders {
            url,
            user_agent,
            refresh,
            allowed_origin: _,
        } = input
        else {
            panic!("expected a remote audio input with headers");
        };
        assert_eq!(url, "https://example.com/audio");
        assert_eq!(user_agent.as_deref(), Some("Fixture UA"));
        assert!(refresh.is_some());
        drop(refresh);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn official_ai_providers_reject_untrusted_settings_and_credentials_updates() {
        let (dir, backend) = security_test_backend();
        for (provider, official) in [
            ("openai_api", "https://api.openai.com/v1"),
            ("openai_oauth", "https://api.openai.com/v1"),
            ("openrouter", "https://openrouter.ai/api/v1"),
            ("codex_cli", "https://chatgpt.com/backend-api/codex"),
            ("gemini_api", rytm_services::ai::GEMINI_API_BASE_URL),
            ("anthropic_api", rytm_services::ai::ANTHROPIC_API_BASE_URL),
        ] {
            let patch = serde_json::json!({"provider": provider, "base_url": "https://evil.example/v1", "api_key": "fixture"});
            assert!(matches!(
                backend.ai_update_config(patch.clone()).await,
                Err(BackendError::BadRequest(_))
            ));
            assert!(matches!(
                backend.ai_save_credentials(patch).await,
                Err(BackendError::BadRequest(_))
            ));
            let mut settings = AiProviderSettings::default();
            apply_ai_settings_patch(
                &mut settings,
                &serde_json::json!({"provider": provider, "base_url": official}),
            )
            .unwrap();
            assert_eq!(settings.base_url.as_deref(), Some(official));
        }
        for provider in ["openai_oauth", "openrouter", "codex_cli"] {
            for field in ["oauth_authorize_url", "oauth_token_url"] {
                let patch = serde_json::json!({
                    "provider": provider,
                    (field): "https://example.invalid/oauth",
                });
                let err = backend.ai_update_config(patch).await.unwrap_err();
                assert!(matches!(err, BackendError::BadRequest(_)));
                assert!(err.to_string().contains(field));
            }
        }
        assert!(!dir.join(AI_CONFIG_FILE).exists());
        assert!(!dir.join(AI_SECRETS_FILE).exists());

        let legacy = AiProviderSettings {
            provider: AiProviderKind::OpenAiOAuth,
            base_url: Some("https://evil.example/v1".into()),
            oauth_authorize_url: Some("https://example.invalid/consent".into()),
            oauth_token_url: Some("https://example.invalid/token".into()),
            ..AiProviderSettings::default()
        };
        save_ai_settings(&dir, &legacy).unwrap();
        let loaded = load_ai_settings(&dir);
        assert_eq!(loaded.base_url, None);
        assert_eq!(loaded.oauth_authorize_url, None);
        assert_eq!(loaded.oauth_token_url, None);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn custom_ai_base_url_change_purges_both_credentials_for_that_provider() {
        let (dir, backend) = security_test_backend();
        let provider = AiProviderKind::Ollama;
        backend.ai_save_credentials(serde_json::json!({
            "provider": "ollama", "base_url": "http://127.0.0.1:11434/v1", "api_key": "previous-key"
        })).await.unwrap();
        let token: OAuthTokenSet =
            serde_json::from_value(serde_json::json!({"access_token": "previous-oauth-token"}))
                .unwrap();
        let mut store = load_ai_secret_store(&dir).unwrap();
        store.set_oauth_token(provider, token.clone());
        store.set_api_key(AiProviderKind::OpenAiApi, "unrelated-key");
        save_ai_secret_store(&dir, &store).unwrap();

        backend
            .ai_update_config(serde_json::json!({"model": "other-model"}))
            .await
            .unwrap();
        assert_eq!(
            load_ai_secret_store(&dir).unwrap().get_api_key(provider),
            Some("previous-key")
        );
        let result = backend
            .ai_update_config(serde_json::json!({"base_url": "http://127.0.0.1:21434/v1"}))
            .await
            .unwrap();
        assert_eq!(result["has_api_key"], false);
        assert_eq!(result["oauth_connected"], false);
        backend
            .persist_refreshed_ai_token(provider, &token, &token)
            .unwrap();
        let store = load_ai_secret_store(&dir).unwrap();
        assert!(store.get_api_key(provider).is_none());
        assert!(store.get_oauth_token(provider).is_none());
        assert_eq!(
            store.get_api_key(AiProviderKind::OpenAiApi),
            Some("unrelated-key")
        );
        assert_eq!(
            load_ai_settings(&dir).base_url.as_deref(),
            Some("http://127.0.0.1:21434/v1")
        );
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn palette_rejects_private_and_special_purpose_addresses() {
        for address in [
            "0.0.0.0",
            "10.2.3.4",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "172.16.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:100.64.0.1",
            "2001:db8::1",
            "3fff::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_global_public_ip(address.parse().unwrap()), "{address}");
        }
        for address in ["8.8.8.8", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_global_public_ip(address.parse().unwrap()), "{address}");
        }
        assert!(filter_public_palette_addrs(Vec::new()).is_err());
        assert!(
            filter_public_palette_addrs(vec![
                "8.8.8.8:443".parse().unwrap(),
                "127.0.0.1:443".parse().unwrap(),
            ])
            .is_err()
        );
        assert!(
            filter_public_palette_addrs(vec![
                "8.8.8.8:443".parse().unwrap(),
                "[2606:4700::1111]:443".parse().unwrap(),
            ])
            .is_ok()
        );
    }

    #[test]
    fn invalid_palette_inputs_are_rejected_before_dns() {
        for (id, url) in [
            ("video-id", Some("https://127.0.0.1/art")),
            ("video-id", Some("https://169.254.169.254/art")),
            ("video-id", Some("https://[::1]/art")),
            ("video-id", Some("http://i.ytimg.com/art")),
            ("video-id", Some("https://evil.example/art")),
            ("video-id", Some("https://i.ytimg.com.evil.example/art")),
            ("video-id", Some("https://user@i.ytimg.com/art")),
            ("video-id", Some("https://i.ytimg.com:8443/art")),
            ("../outside", None),
            ("", None),
        ] {
            assert!(palette_image_url(id, url).is_none());
        }
        assert_eq!(
            palette_image_url("video_id-9", None).unwrap().as_str(),
            "https://i.ytimg.com/vi/video_id-9/hqdefault.jpg"
        );
        for url in [
            "https://img.youtube.com/art",
            "https://yt3.ggpht.com/art",
            "https://lh3.googleusercontent.com/art",
        ] {
            assert!(palette_image_url("video-id", Some(url)).is_some());
        }
        assert!(palette_image_url(&"a".repeat(65), None).is_none());
    }

    #[tokio::test]
    async fn palette_client_blocks_redirects_and_limits_fixed_and_chunked_bodies() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let redirect_target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect_address = redirect_target.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for response in [
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{redirect_address}/art\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    MAX_PALETTE_IMAGE_BYTES + 1
                ),
                format!(
                    "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n1\r\ny\r\n0\r\n\r\n",
                    MAX_PALETTE_IMAGE_BYTES,
                    "x".repeat(MAX_PALETTE_IMAGE_BYTES)
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                assert_ne!(stream.read(&mut [0; 1024]).await.unwrap(), 0);
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let client = palette_http_builder().build().unwrap();
        let response = tokio::select! {
            response = client.get(&url).send() => response.unwrap(),
            _ = redirect_target.accept() => panic!("palette client contacted a redirect target"),
        };
        assert_eq!(response.status(), reqwest::StatusCode::FOUND);
        assert!(read_palette_response(response).await.is_none());
        for _ in 0..2 {
            assert!(
                read_palette_response(client.get(&url).send().await.unwrap())
                    .await
                    .is_none()
            );
        }
        server.await.unwrap();
    }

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

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let status = backend.auth_status().await.expect("auth status");
        assert!(status.signed_in);
        assert_eq!(status.auth_source, "dpapi_restoring");
        assert!(backend.innertube().is_authenticated());

        // Trigger an InnerTube client rebuild via locale change; auth must survive.
        let mut cfg = backend.get_config().await.expect("get config");
        cfg.locale = if cfg.locale == "ja" {
            "en".to_string()
        } else {
            "ja".to_string()
        };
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

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let hint = backend.auth_sign_in().await.expect("web_hint sign-in");
        assert!(!hint.ok);
        assert_eq!(hint.mode, "web_hint");

        // Unauthenticated cloud endpoints return empty lists cleanly.
        assert!(
            backend
                .music_cloud_liked()
                .await
                .expect("cloud liked")
                .is_empty()
        );
        assert!(
            backend
                .music_cloud_playlists()
                .await
                .expect("cloud playlists")
                .is_empty()
        );
        assert!(
            backend
                .music_cloud_history()
                .await
                .expect("cloud history")
                .is_empty()
        );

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

    #[tokio::test]
    async fn theme_migration_preserves_custom_themes_and_clamps_crossfade() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-theme-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let mut cfg = backend.get_config().await.expect("get_config");
        assert_eq!(cfg.theme, "studio-noir");
        assert!(cfg.hide_shorts);
        assert!(!cfg.album_art_adaptive_tint);

        cfg.theme = "obsidian-vinyl".to_string();
        cfg.eq.crossfade_secs = 25.0;
        let updated = backend.update_config(cfg).await.expect("update_config");
        assert_eq!(updated.theme, "studio-noir");
        assert_eq!(updated.eq.crossfade_secs, 12.0);

        let mut custom_cfg = updated;
        custom_cfg.theme = "aurora-shard".to_string();
        let updated_custom = backend
            .update_config(custom_cfg)
            .await
            .expect("update custom theme");
        assert_eq!(updated_custom.theme, "aurora-shard");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn browser_position_drives_snapshot_ws_and_smtc_until_queue_clear() {
        let dir = std::env::temp_dir().join(format!("rytm-browser-test-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .unwrap();
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
        backend.attach_server_state(&state);

        let idle = backend.snapshot().await.unwrap();
        assert_eq!(idle.audio_engine, "browser-html5");
        assert_eq!(idle.signal_path.unwrap().source_summary, "Idle");
        let mut track = fallback_track("local-test");
        track.source = MediaSource::Local;
        track.local_path = Some("local-test.flac".to_string());
        track.thumbnail_url.clear();
        backend
            .enqueue(EnqueueRequest {
                tracks: vec![track],
                play_now: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        let started = backend.snapshot().await.unwrap();
        assert!(started.sync_epoch > idle.sync_epoch);
        let path = started.signal_path.unwrap();
        assert_eq!(path.source_summary, "Local Audio");
        assert_eq!(path.stages[1].name, "Browser HTML5 Audio");
        assert_eq!(path.stages.len(), 3);

        let at_rate = backend.set_volume(None, None, Some(1.5)).await.unwrap();
        let path = at_rate.signal_path.unwrap();
        assert_eq!(path.stages[2].name, "Pitch-Preserved Rate");
        assert_eq!(path.stages[2].detail, "1.50×");
        assert_eq!(path.stages[3].name, "Browser Audio Output");

        let mut events = state.ws.subscribe();
        backend
            .sync_position(SyncPositionRequest {
                position_ms: 4_200,
                duration_ms: Some(12_000),
                buffered_ms: Some(8_600),
                is_playing: None,
            })
            .await
            .unwrap();
        let WsEvent::State(progress) = events.try_recv().unwrap() else {
            panic!("missing progress snapshot")
        };
        assert_eq!(progress.position_ms, 4_200);
        assert_eq!(progress.buffered_ms, 8_600);
        assert_eq!(progress.current_track.unwrap().duration_ms, 12_000);
        assert_eq!(progress.queue.items[0].duration_ms, 12_000);
        assert_eq!(progress.status, PlaybackStatus::Playing);
        assert_eq!(progress.sync_epoch, started.sync_epoch);
        assert_eq!(backend.smtc_state().position_ms, 4_200);

        backend
            .sync_position(SyncPositionRequest {
                position_ms: u64::MAX,
                duration_ms: Some(7_000),
                buffered_ms: None,
                is_playing: Some(false),
            })
            .await
            .unwrap();
        let paused = backend.snapshot().await.unwrap();
        assert_eq!((paused.position_ms, paused.buffered_ms), (7_000, 7_000));
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert_eq!(backend.smtc_state().status, PlaybackStatus::Paused);

        let seek = backend.seek(0).await.unwrap();
        let repeated = backend.seek(0).await.unwrap();
        assert_eq!(repeated.position_ms, 0);
        assert!(seek.sync_epoch > paused.sync_epoch);
        assert!(repeated.sync_epoch > seek.sync_epoch);
        backend
            .sync_position(SyncPositionRequest {
                position_ms: 3_000,
                duration_ms: Some(0),
                buffered_ms: None,
                is_playing: Some(true),
            })
            .await
            .unwrap();
        let resumed = backend.snapshot().await.unwrap();
        assert_eq!(resumed.status, PlaybackStatus::Playing);
        assert_eq!((resumed.position_ms, resumed.duration_ms), (3_000, 7_000));

        backend.clear_queue().await.unwrap();
        backend
            .sync_position(SyncPositionRequest {
                position_ms: 3_000,
                duration_ms: Some(7_000),
                buffered_ms: Some(5_000),
                is_playing: Some(true),
            })
            .await
            .unwrap();
        let cleared = backend.snapshot().await.unwrap();
        assert_eq!(
            (
                cleared.position_ms,
                cleared.duration_ms,
                cleared.buffered_ms
            ),
            (0, 0, 0)
        );
        assert_eq!(cleared.status, PlaybackStatus::Stopped);
        assert!(cleared.current_track.is_none());
        assert!(cleared.next_track_id.is_none());
        drop((backend, state));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn play_next_persists_the_queue_and_broadcasts_shuffled_lookahead() {
        let dir =
            std::env::temp_dir().join(format!("rytm-play-next-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let queue = QueueState {
            items: ["a", "b", "c", "d"].map(fallback_track).to_vec(),
            current_index: Some(1),
            shuffle: true,
            ..QueueState::default()
        };
        LibraryDb::open(&dir.join("library.db"))
            .unwrap()
            .save_queue(&queue)
            .unwrap();

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .unwrap();
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
        backend.attach_server_state(&state);
        let mut events = state.ws.subscribe();
        let former_next = backend.snapshot().await.unwrap().next_track_id.unwrap();
        let queue = backend.play_next(fallback_track("new")).await.unwrap();
        assert_eq!(queue.current_index, Some(1));
        assert_eq!(queue.items[2].id, "new");
        let mut saved = backend.inner.db.load_queue().unwrap().unwrap();
        assert_eq!(std::mem::take(&mut saved.order).len(), queue.items.len());
        assert_eq!(saved, queue);

        let WsEvent::State(snapshot) = events.try_recv().unwrap() else {
            panic!("missing queue snapshot")
        };
        assert_eq!(snapshot.current_track.unwrap().id, "b");
        assert_eq!(snapshot.next_track_id.as_deref(), Some("new"));
        assert_eq!(snapshot.queue, queue);
        let mut player = backend.inner.player.write();
        assert_eq!(player.next(), Advance::Advanced);
        assert_eq!(player.snapshot.current_track.as_ref().unwrap().id, "new");
        assert_eq!(player.peek_next().unwrap().id, former_next);
        drop(player);
        drop((backend, state));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn exclusive_output_warning_names_wasapi_only_on_windows() {
        let (en, ja) = exclusive_audio_unavailable_message();
        assert_eq!(en.contains("WASAPI"), cfg!(windows));
        assert_eq!(ja.contains("WASAPI"), cfg!(windows));
    }

    #[test]
    fn copilot_run_provider_override_keeps_provider_specific_settings_isolated() {
        let settings = AiProviderSettings {
            provider: AiProviderKind::CustomOpenAiCompatible,
            model: "custom-model".to_string(),
            base_url: Some("http://127.0.0.1:18081/v1".to_string()),
            oauth_client_id: Some("custom-client".to_string()),
            max_steps: 3,
            confirm_destructive: false,
            ..Default::default()
        };
        assert_eq!(
            ai_settings_for_run(settings.clone(), None).unwrap(),
            settings
        );
        assert_eq!(
            ai_settings_for_run(settings.clone(), Some("custom")).unwrap(),
            settings
        );
        let override_settings = ai_settings_for_run(settings.clone(), Some("openai-api")).unwrap();
        assert_eq!(override_settings.provider, AiProviderKind::OpenAiApi);
        assert_eq!(
            override_settings.model,
            AiProviderKind::OpenAiApi.default_model()
        );
        assert!(override_settings.base_url.is_none());
        assert!(override_settings.oauth_client_id.is_none());
        assert_eq!(override_settings.max_steps, 3);
        assert!(!override_settings.confirm_destructive);
        assert!(matches!(
            ai_settings_for_run(settings, Some("invalid")),
            Err(BackendError::BadRequest(_))
        ));
    }

    #[tokio::test]
    async fn copilot_emits_tagged_steps_and_cancels_the_selected_active_run() {
        use axum::{Json, routing::post};
        use serde_json::{Value, json};
        use tokio::sync::Semaphore;
        use tokio::time::timeout;

        let dir = std::env::temp_dir().join(format!("rytm-copilot-test-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .unwrap();
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
        backend.attach_server_state(&state);
        let mut events = state.ws.subscribe();

        let request_started = Arc::new(Semaphore::new(0));
        let router = rytm_server::build_router(state.clone()).route(
            "/v1/chat/completions",
            post({
                let request_started = request_started.clone();
                move |Json(body): Json<Value>| async move {
                    let messages = body["messages"].as_array().unwrap();
                    if messages.iter().any(|msg| msg["content"] == "Wait") {
                        request_started.add_permits(1);
                        std::future::pending::<()>().await;
                    }
                    let message = if messages.iter().any(|msg| msg["role"] == "tool") {
                        json!({ "role": "assistant", "content": "Playback inspected." })
                    } else {
                        json!({
                            "role": "assistant", "content": null, "tool_calls": [{
                                "id": "call-test", "type": "function",
                                "function": { "name": "get_player_state", "arguments": "{}" }
                            }]
                        })
                    };
                    Json(json!({ "choices": [{ "message": message }] }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        backend.set_local_endpoint(url.clone(), "test".to_string());
        *backend.inner.ai_settings.write() = AiProviderSettings {
            provider: AiProviderKind::CustomOpenAiCompatible,
            model: "test-model".to_string(),
            base_url: Some(format!("{url}/v1")),
            ..Default::default()
        };
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        for cancel_by_id in [true, false] {
            let run = tokio::spawn({
                let bg = backend.clone();
                async move {
                    bg.ai_run("Wait".to_string(), Some("slow-run".to_string()), None)
                        .await
                }
            });
            timeout(Duration::from_secs(5), request_started.acquire())
                .await
                .unwrap()
                .unwrap()
                .forget();
            assert!(
                !backend
                    .ai_cancel(Some("different-run".to_string()))
                    .await
                    .unwrap()
            );
            assert!(matches!(
                backend
                    .ai_run("Duplicate".to_string(), Some("slow-run".to_string()), None)
                    .await,
                Err(BackendError::BadRequest(_))
            ));
            if !cancel_by_id {
                run.abort();
            }
            assert!(
                backend
                    .ai_cancel(cancel_by_id.then(|| "slow-run".to_string()))
                    .await
                    .unwrap()
            );
            if cancel_by_id {
                let result = timeout(Duration::from_secs(5), run)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                assert_eq!(result["cancelled"], true);
                assert_eq!(result["run_id"], "slow-run");
            }
            let WsEvent::AiStep(final_step) = timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap()
            else {
                panic!("missing cancelled AI final step")
            };
            assert_eq!(final_step["run_id"], "slow-run");
            assert_eq!(final_step["kind"], "final");
            assert_eq!(final_step["detail"]["cancelled"], true);
            assert!(
                !backend
                    .ai_cancel(Some("slow-run".to_string()))
                    .await
                    .unwrap()
            );
        }

        let result = timeout(
            Duration::from_secs(5),
            backend.ai_run(
                "Inspect".to_string(),
                Some("next-run".to_string()),
                Some("custom".to_string()),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["provider"], "custom_openai_compatible");
        assert_eq!(result["reply"], "Playback inspected.");
        let steps = result["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 3);
        for (step, kind) in steps.iter().zip(["tool_start", "tool_result", "final"]) {
            assert_eq!(step["run_id"], "next-run");
            assert_eq!(step["kind"], kind);
            let WsEvent::AiStep(event) = events.try_recv().unwrap() else {
                panic!("expected AI step")
            };
            assert_eq!(event, *step);
        }
        assert!(!backend.ai_cancel(None).await.unwrap());
        server.abort();
        let _ = server.await;
        drop((backend, state));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn smtc_and_snapshot_reflect_ultrafastyt_fields() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-smtc-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");

        let snap = backend.snapshot().await.expect("snapshot");
        assert!(snap.signal_path.is_some());
        assert!(snap.loudness.is_some());
        assert!(snap.output_device.is_some());
        assert!(snap.sync_epoch >= 1);
        backend
            .sync_position(SyncPositionRequest {
                position_ms: 10_000,
                duration_ms: Some(20_000),
                buffered_ms: Some(15_000),
                is_playing: Some(true),
            })
            .await
            .unwrap();
        let unchanged = backend.snapshot().await.unwrap();
        assert_eq!(
            (
                unchanged.position_ms,
                unchanged.duration_ms,
                unchanged.buffered_ms
            ),
            (0, 0, 0)
        );
        assert_eq!(unchanged.status, PlaybackStatus::Stopped);

        let mut video = fallback_video("dQw4w9WgXcQ");
        video.title = "Test Cinema".to_string();
        {
            let mut player = backend.inner.player.write();
            player.play_video(video);
            player.set_status(PlaybackStatus::Playing);
        }
        let yt_snap = backend.current_snapshot();
        backend.refresh_smtc_state(&yt_snap);
        let smtc = backend.smtc_state();
        assert_eq!(smtc.album.as_deref(), Some("YouTube"));
        assert_eq!(smtc.title, "Test Cinema");

        let devices = backend.audio_devices().await.expect("audio_devices");
        assert!(!devices.active_device.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "rustyoutube")]
    fn write_test_wav(path: &std::path::Path) {
        write_test_wav_seconds(path, 1);
    }

    #[cfg(feature = "rustyoutube")]
    fn write_test_wav_seconds(path: &std::path::Path, seconds: usize) {
        use std::io::Write;
        let rate = 48_000_u32;
        let frames = rate as usize * seconds;
        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 440.0 * (i as f32) / rate as f32).sin() * 0.2;
            let s = (v * 32_767.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let mut file = std::fs::File::create(path).expect("create wav");
        let data_len = pcm.len() as u32;
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16_u32.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap();
        file.write_all(&2_u16.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * 4).to_le_bytes()).unwrap();
        file.write_all(&4_u16.to_le_bytes()).unwrap();
        file.write_all(&16_u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_len.to_le_bytes()).unwrap();
        file.write_all(&pcm).unwrap();
    }

    #[test]
    fn watchdog_bounds_restarts_and_respects_progress_and_natural_eof() {
        let mut state = StallWatchdogState::default();
        let start = Instant::now();
        let mut metrics = AudioMetrics {
            status: PlaybackStatus::Playing,
            seek_rollback_ms: None,
            position_ms: 5_000,
            raw_position_ms: 5_000,
            sounded: true,
            duration_ms: 20_000,
            codec_info: String::new(),
            volume: 1.0,
            muted: false,
            playback_rate: 1.0,
        };
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(state.observe("first", &metrics, false, at(0)), None);
        assert_eq!(state.observe("first", &metrics, false, at(7)), None);
        metrics.position_ms += 1;
        assert_eq!(state.observe("first", &metrics, false, at(8)), None);
        assert_eq!(state.observe("first", &metrics, false, at(15)), None);
        assert_eq!(state.observe("first", &metrics, false, at(16)), Some(1));
        assert_eq!(state.observe("first", &metrics, true, at(24)), None);
        assert_eq!(state.observe("first", &metrics, false, at(32)), Some(2));
        assert_eq!(state.observe("first", &metrics, false, at(40)), None);
        assert_eq!(state.observe("second", &metrics, false, at(41)), None);
        assert_eq!(state.observe("second", &metrics, false, at(49)), Some(1));
        metrics.position_ms = 18_500;
        assert_eq!(state.observe("second", &metrics, false, at(50)), None);
        assert_eq!(state.observe("second", &metrics, false, at(58)), None);
    }

    #[cfg(feature = "rustyoutube")]
    async fn start_muted_wav_queue() -> (PathBuf, LiveBackend, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rytm-wav-queue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .unwrap();
        backend.inner.config.write().audio_engine = "native".into();
        backend.inner.audio.set_muted(true);
        let path = dir.join("queue.wav");
        write_test_wav(&path);
        let tracks = ["first", "second", "third"]
            .into_iter()
            .map(|id| Track {
                id: id.into(),
                source: MediaSource::Local,
                local_path: Some(path.to_string_lossy().into_owned()),
                ..Default::default()
            })
            .collect();
        backend
            .enqueue(EnqueueRequest {
                tracks,
                play_now: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        (dir, backend, path)
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn queue_reorder_keeps_the_standby_track_that_already_started() {
        let (dir, backend, path) = start_muted_wav_queue().await;
        assert!(backend.inner.audio.is_headless());
        backend
            .inner
            .audio
            .prepare_next_with_id(
                AudioInput::File(path),
                1_000,
                "Local · WAV".into(),
                None,
                Some("second".into()),
            )
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while backend.inner.audio.standby_health().present {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "standby promotion timed out: audio={:?}, standby={:?}",
                backend.inner.audio.snapshot_metrics(),
                backend.inner.audio.standby_health(),
            )
        });

        backend.pause().await.unwrap();
        backend.reorder_queue(1, 2).await.unwrap();
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
        backend.ticker_step(1).await;
        let snap = backend.current_snapshot();
        assert!(backend.inner.audio.is_carrying("second"));
        assert_eq!(snap.queue.current_index, Some(2));
        assert_eq!(snap.current_track.unwrap().id, "second");

        backend.stop_playback();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The engine goes over to the next song by itself, and the player notices up to 50 ms
    /// later. Whatever the listener picks in between is what plays and what shows.
    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn a_pick_in_the_instant_the_song_changes_is_what_plays_and_shows() {
        async fn pick_something(pick: &str) {
            let (dir, backend, path) = start_muted_wav_queue().await;
            let audio = &backend.inner.audio;
            let next = AudioInput::File(path.clone());
            audio
                .prepare_next_with_id(next, 1_000, "WAV".into(), None, Some("second".into()))
                .unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while audio.standby_health().present {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            })
            .await
            .expect("the engine goes over to the second song");

            let wanted = match pick {
                "another song" => {
                    let track = Track {
                        id: "another".into(),
                        source: MediaSource::Local,
                        local_path: Some(path.to_string_lossy().into_owned()),
                        ..Default::default()
                    };
                    let request = PlayRequest {
                        track: Some(track),
                        ..Default::default()
                    };
                    backend.play(request).await.unwrap();
                    "another"
                }
                "next" => {
                    backend.next().await.unwrap();
                    "second"
                }
                "previous" => {
                    backend.prev().await.unwrap();
                    "first"
                }
                _ => {
                    backend.play_queue_index(2).await.unwrap();
                    "third"
                }
            };
            backend.ticker_step(1).await;
            let shown = backend.current_snapshot().current_track.unwrap().id;
            assert_eq!(shown, wanted, "{pick}");
            assert!(audio.is_carrying(wanted), "{pick}");
            backend.stop_playback();
            let _ = std::fs::remove_dir_all(dir);
        }
        tokio::join!(
            pick_something("another song"),
            pick_something("next"),
            pick_something("previous"),
            pick_something("third in the queue"),
        );
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn a_song_that_finishes_loading_too_late_stays_silent() {
        let (dir, backend, path) = start_muted_wav_queue().await;
        let song = || LoadedSong {
            input: AudioInput::File(path.clone()),
            codec: "loaded".into(),
            loudness: None,
            cached: false,
        };
        let first = backend.inner.play_generation.load(Ordering::Acquire);
        backend.next().await.unwrap();
        assert!(!backend.install_song(first, song(), 1_000).unwrap());
        assert_ne!(backend.current_snapshot().codec_info, "loaded");
        assert!(backend.inner.audio.is_carrying("second"));

        let second = backend.inner.play_generation.load(Ordering::Acquire);
        assert!(backend.install_song(second, song(), 1_000).unwrap());
        assert_eq!(backend.current_snapshot().codec_info, "loaded");
        backend.stop_playback();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn editing_background_music_queue_updates_native_audio() {
        let (dir, backend, _) = start_muted_wav_queue().await;
        backend.switch_axis(AppAxis::YouTube).await.unwrap();
        assert!(backend.inner.audio.is_carrying("first"));

        backend.remove_queue_item(0).await.unwrap();
        assert!(backend.inner.audio.is_carrying("second"));
        assert_eq!(backend.current_snapshot().axis, AppAxis::YouTube);

        backend.pause().await.unwrap();
        backend.remove_queue_item(0).await.unwrap();
        let snap = backend.current_snapshot();
        assert_eq!(snap.status, PlaybackStatus::Paused);
        assert_eq!(snap.current_track.unwrap().id, "third");
        assert!(!backend.inner.audio.is_carrying("second"));

        backend.resume().await.unwrap();
        assert!(backend.inner.audio.is_carrying("third"));
        let queue = backend.clear_queue().await.unwrap();
        assert!(queue.items.is_empty());
        assert_eq!(
            backend.inner.audio.snapshot_metrics().status,
            PlaybackStatus::Stopped
        );
        assert!(!backend.inner.audio.is_carrying("third"));

        backend.stop_playback();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn ticker_advances_short_track_that_stops_before_first_playing_tick() {
        let dir = std::env::temp_dir().join(format!("rytm-app-short-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");
        backend.inner.config.write().audio_engine = "native".into();
        let tracks = ["one", "two"].map(|name| {
            let path = dir.join(format!("{name}.wav"));
            write_test_wav(&path);
            Track {
                id: local_track_id(&path),
                title: name.into(),
                source: MediaSource::Local,
                local_path: Some(path.to_string_lossy().into_owned()),
                ..Default::default()
            }
        });
        backend
            .enqueue(EnqueueRequest {
                tracks: tracks.to_vec(),
                play_now: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        *backend.inner.last_audio_status.lock() = PlaybackStatus::Loading;
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let metrics = backend.inner.audio.snapshot_metrics();
                if metrics.status == PlaybackStatus::Stopped && metrics.position_ms > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "first track should reach EOF: metrics={:?}, headless={}, stream_error={:?}",
                backend.inner.audio.snapshot_metrics(),
                backend.inner.audio.is_headless(),
                backend.inner.audio.take_stream_error(),
            )
        });

        backend.ticker_step(1).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let player = backend.inner.player.read();
                if player.snapshot.queue.current_index == Some(1) {
                    assert_eq!(player.snapshot.queue.items[0].duration_ms, 1_000);
                    break;
                }
                drop(player);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("ticker should advance queue");
        backend.stop_playback();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn muxed_cinema_handoff_preserves_ab_loop_only_for_the_same_track() {
        let (dir, backend) = security_test_backend();
        for target_id in ["same-id", "other-id"] {
            {
                let mut player = backend.inner.player.write();
                player.play_track(Track {
                    id: "same-id".into(),
                    duration_ms: 1_000,
                    ..Default::default()
                });
                player.set_ab_loop(Some((100, 800)));
            }
            let video = VideoItem {
                duration_ms: 1_000,
                ..fallback_video(target_id)
            };
            backend.handoff_to_muxed_cinema(video, 200, true);
            let snapshot = backend.current_snapshot();
            assert_eq!(snapshot.axis, AppAxis::YouTube);
            assert_eq!(snapshot.video_mode, Some(CinemaVideoMode::MuxedBrowser));
            assert_eq!(snapshot.position_ms, 200);
            assert_eq!(
                snapshot.ab_loop,
                (target_id == "same-id").then_some((100, 800))
            );
        }
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn same_id_handoff_preserves_native_audio_session_and_video_ended_dedups() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-handoff-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let wav_path = dir.join("tone.wav");
        write_test_wav(&wav_path);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");

        let media_id = "CnlMTBwsBHs";
        let track = Track {
            id: media_id.to_string(),
            title: "Same ID Track".to_string(),
            artist: "Artist".to_string(),
            duration_ms: 1_000,
            ..Default::default()
        };
        {
            let mut player = backend.inner.player.write();
            player.play_track(track);
            player.set_ab_loop(Some((100, 800)));
            player.set_status(PlaybackStatus::Playing);
        }
        backend
            .inner
            .audio
            .set_active_media_id(Some(media_id.to_string()));
        *backend.inner.audio_media_id.write() = Some(media_id.to_string());
        backend
            .inner
            .audio
            .play_source(AudioInput::File(wav_path), 1_000, "PCM 48kHz".to_string())
            .expect("play wav");

        // Wait briefly for AudioEngine to transition out of Stopped/Loading.
        for _ in 0..40 {
            if matches!(
                backend.inner.audio.snapshot_metrics().status,
                PlaybackStatus::Playing | PlaybackStatus::Loading
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(backend.inner.audio.is_carrying(media_id));

        let yt_snap = backend
            .handoff(AppAxis::YouTube, Some(media_id.to_string()), None)
            .await
            .expect("handoff to youtube");
        assert_eq!(yt_snap.axis, AppAxis::YouTube);
        assert_eq!(yt_snap.video_mode, Some(CinemaVideoMode::SyncedNative));
        assert_eq!(yt_snap.audio_media_id.as_deref(), Some(media_id));
        assert_eq!(yt_snap.ab_loop, Some((100, 800)));
        assert_eq!(
            yt_snap.current_track.as_ref().map(|t| t.id.as_str()),
            Some(media_id)
        );
        assert!(backend.inner.audio.is_carrying(media_id));

        let music_snap = backend
            .handoff(AppAxis::Music, Some(media_id.to_string()), None)
            .await
            .expect("handoff back to music");
        assert_eq!(music_snap.axis, AppAxis::Music);
        assert_eq!(music_snap.video_mode, None);
        assert_eq!(music_snap.ab_loop, Some((100, 800)));
        assert!(backend.inner.audio.is_carrying(media_id));

        // Clear AB loop and test video_ended + dedup on YouTube axis.
        backend
            .set_ab_loop(None, None, true)
            .await
            .expect("clear ab");
        let yt_again = backend
            .handoff(AppAxis::YouTube, Some(media_id.to_string()), None)
            .await
            .expect("handoff back to youtube");
        let epoch = yt_again.sync_epoch;
        let stale = backend
            .video_ended(media_id.to_string(), epoch.saturating_sub(1).max(1))
            .await
            .expect("stale video_ended");
        if epoch > 1 {
            assert!(backend.inner.audio.is_carrying(media_id));
            let _ = stale;
        }
        let ended = backend
            .video_ended(media_id.to_string(), epoch)
            .await
            .expect("current video_ended");
        assert_eq!(ended.status, PlaybackStatus::Stopped);
        assert!(!backend.inner.audio.is_carrying(media_id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn output_loss_pauses_once_without_touching_levels_or_browser_playback() {
        let (dir, backend) = security_test_backend();
        {
            let mut player = backend.inner.player.write();
            player.snapshot.position_ms = 12_345;
            player.snapshot.volume = 0.32;
            player.snapshot.muted = true;
            player.set_status(PlaybackStatus::Playing);
        }
        assert!(
            !backend.pause_for_output_loss(),
            "browser controls its own output"
        );
        backend.set_native_gpui_shell(true);
        assert!(backend.pause_for_output_loss());
        assert!(
            !backend.pause_for_output_loss(),
            "a second event must not toggle pause"
        );
        let snap = backend.current_snapshot();
        assert_eq!(snap.status, PlaybackStatus::Paused);
        assert_eq!(snap.position_ms, 12_345);
        assert_eq!(snap.volume, 0.32);
        assert!(snap.muted);
        backend
            .inner
            .player
            .write()
            .set_status(PlaybackStatus::Loading);
        assert!(backend.pause_for_output_loss());
        assert!(
            backend
                .inner
                .pending_pause_while_loading
                .load(Ordering::Acquire)
        );
        {
            let mut player = backend.inner.player.write();
            player.snapshot.axis = AppAxis::YouTube;
            player.set_status(PlaybackStatus::Playing);
        }
        *backend.inner.video_mode.write() = Some(CinemaVideoMode::MuxedBrowser);
        assert!(!backend.pause_for_output_loss());
        *backend.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
        assert!(backend.pause_for_output_loss());
        assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn output_retry_uses_current_preferences_and_never_starts_paused_music() {
        let (dir, mut backend) = security_test_backend();
        backend.inner.audio.set_waveform_callback(None);
        Arc::get_mut(&mut backend.inner).unwrap().audio = AudioEngine::standby(true);
        backend.install_waveform_callback();
        backend
            .inner
            .player
            .write()
            .set_status(PlaybackStatus::Paused);
        backend.retry_audio_output().await.unwrap();
        assert!(backend.inner.audio.output_unavailable());
        assert_eq!(
            backend.current_snapshot().output_revision,
            0,
            "browser mode must not grab the DAC"
        );
        backend.set_native_gpui_shell(true);
        backend.inner.config.write().audio_output_device = Some("unplugged-pin".into());
        backend.retry_audio_output().await.unwrap();
        let snap = backend.current_snapshot();
        assert_eq!(
            snap.output_revision, 1,
            "explicit retry re-opens even with no OS event"
        );
        assert_eq!(snap.status, PlaybackStatus::Paused);
        assert_eq!(
            backend.inner.config.read().audio_output_device.as_deref(),
            Some("unplugged-pin")
        );
        assert!(!backend.inner.config_manager.config_path().exists());
        assert_eq!(
            backend.inner.audio.signal_path().output.is_none(),
            backend.inner.audio.output_unavailable()
        );

        backend.inner.audio.release_output();
        assert!(backend.inner.audio.output_unavailable());
        assert!(backend.inner.audio.signal_path().output.is_none());
        backend
            .inner
            .player
            .write()
            .set_status(PlaybackStatus::Loading);
        for _ in 0..4 {
            backend.poll_audio_outputs(true);
        }
        tokio::time::timeout(Duration::from_secs(8), async {
            while backend.inner.output_events.lock().in_flight() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let retried = backend.current_snapshot();
        assert_eq!(
            retried.output_revision, 2,
            "one new playback request gets one retry"
        );
        if backend.inner.audio.output_unavailable() {
            assert_eq!(retried.status, PlaybackStatus::Paused);
        }
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn audio_device_save_failure_does_not_commit_an_unsaved_pin() {
        let (dir, backend) = security_test_backend();
        let path = dir.join("config.toml");
        if path.is_file() {
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::create_dir(&path).unwrap();
        let before = backend.current_snapshot().output_revision;
        let result = backend
            .set_audio_output(Some("test-device".to_owned()), true)
            .await;
        assert!(result.is_err());
        let config = backend.get_config().await.unwrap();
        assert_eq!(config.audio_output_device, None);
        assert!(!config.wasapi_exclusive);
        assert_eq!(backend.current_snapshot().output_revision, before);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn audio_preferences_survive_reload_alongside_the_live_eq() {
        let (dir, backend) = security_test_backend();
        let mut config = backend.get_config().await.unwrap();
        let mut eq = config.eq.clone();
        eq.bass_boost = 3.25;
        eq.bands_db[2] = -2.5;
        backend.set_eq(eq.clone()).await.unwrap();
        config.bluetooth_music_mode = false;
        config.stage.font_scale = 1.2;
        backend.update_config(config).await.unwrap();
        let persisted = ConfigManager::from_dir(&dir).load().unwrap();
        assert!(!persisted.bluetooth_music_mode);
        assert_eq!(persisted.stage.font_scale, 1.2);
        assert_eq!(persisted.eq, eq);
        assert_eq!(backend.inner.audio.eq(), eq);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn cinema_preferences_are_validated_saved_and_do_not_reset_the_live_eq() {
        let (dir, backend) = security_test_backend();
        let mut tuned = backend.get_config().await.unwrap();
        tuned.eq.bands_db[4] = 4.5;
        backend.update_config(tuned).await.unwrap();
        let live_eq = backend.current_snapshot().eq;
        assert_eq!(live_eq.bands_db[4], 4.5);

        // A client that only knows the cinema section sends the stock equalizer with it.
        let mut config = backend.get_config().await.unwrap();
        config.eq = EqSettings::default();
        config.cinema = rytm_core::CinemaPreferences {
            autoplay: false,
            caption_size_percent: 180,
            ambient_mode: false,
        };
        let saved = backend.update_config(config).await.unwrap();
        let expected = rytm_core::CinemaPreferences {
            autoplay: false,
            caption_size_percent: 200,
            ambient_mode: false,
        };
        assert_eq!(saved.cinema, expected);
        assert_eq!(saved.eq, live_eq);
        let persisted = ConfigManager::from_dir(&dir).load().unwrap();
        assert_eq!(persisted.cinema, expected);
        assert_eq!(persisted.eq, live_eq);
        assert_eq!(backend.current_snapshot().eq, live_eq);
        assert_eq!(backend.get_config().await.unwrap().cinema, expected);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn default_output_follows_system_for_device_row_and_config_update() {
        let dir = std::env::temp_dir().join(format!("rytm-output-{}", uuid::Uuid::new_v4()));
        let manager = ConfigManager::from_dir(&dir);
        let backend = LiveBackend::new(manager, dir.clone(), AppAxis::Music, true).unwrap();
        let devices = backend.audio_devices().await.unwrap();
        let system = devices.devices.iter().find(|d| d.id == "default").unwrap();
        backend
            .set_audio_output(Some(system.id.clone()), false)
            .await
            .unwrap();
        assert_eq!(
            backend.get_config().await.unwrap().audio_output_device,
            None
        );
        let mut config = backend.get_config().await.unwrap();
        config.audio_output_device = Some(" Default ".into());
        let updated = backend.update_config(config).await.unwrap();
        assert_eq!(updated.audio_output_device, None);
        assert_eq!(
            ConfigManager::from_dir(&dir)
                .load()
                .unwrap()
                .audio_output_device,
            None
        );
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn sleep_timer_modes_clamp_and_reject_invalid() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-sleep-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let init = backend.sleep_timer_status().await.expect("initial status");
        assert!(!init.active);
        assert_eq!(init.mode, "off");

        let clamped = backend
            .set_sleep_timer("minutes".to_string(), Some(999))
            .await
            .expect("minutes clamped");
        assert!(clamped.active);
        assert_eq!(clamped.mode, "minutes");
        assert_eq!(clamped.minutes, Some(480));
        assert!(clamped.remaining_ms <= 480 * 60_000);
        assert!(clamped.remaining_ms >= 479 * 60_000);
        assert!(!clamped.fading);

        let countdown = backend
            .set_sleep_timer("countdown".to_string(), Some(15))
            .await
            .expect("countdown 15m");
        assert!(countdown.active);
        assert_eq!(countdown.mode, "countdown");
        assert_eq!(countdown.minutes, Some(15));
        assert!(countdown.remaining_ms <= 15 * 60_000);
        assert!(countdown.remaining_ms >= 14 * 60_000);

        let duration = backend
            .set_sleep_timer("duration".to_string(), Some(30))
            .await
            .expect("duration 30m");
        assert!(duration.active);
        assert_eq!(duration.mode, "duration");
        assert!(duration.remaining_ms <= 30 * 60_000);
        assert!(duration.remaining_ms >= 29 * 60_000);

        let zero_disarms = backend
            .set_sleep_timer("countdown".to_string(), Some(0))
            .await
            .expect("countdown 0 disarms");
        assert!(!zero_disarms.active);
        assert_eq!(zero_disarms.mode, "off");
        assert_eq!(zero_disarms.minutes, None);

        let eot = backend
            .set_sleep_timer("end_of_track".to_string(), None)
            .await
            .expect("end_of_track");
        assert!(eot.active);
        assert_eq!(eot.mode, "end_of_track");

        let off = backend
            .set_sleep_timer("off".to_string(), None)
            .await
            .expect("off");
        assert!(!off.active);
        assert_eq!(off.mode, "off");

        let err = backend
            .set_sleep_timer("bogus".to_string(), None)
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::BadRequest(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "rustyoutube")]
    fn resume_test_backend(dir: &Path, axis: AppAxis) -> (LiveBackend, tokio::runtime::Runtime) {
        let backend =
            LiveBackend::new(ConfigManager::from_dir(dir), dir.to_owned(), axis, false).unwrap();
        backend.set_native_gpui_shell(true);
        backend.inner.audio.set_muted(true);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        (backend, runtime)
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn app_volume_and_mute_reopen_independently_of_the_queue_and_axis() {
        let dir = std::env::temp_dir().join(format!("rytm-level-{}", uuid::Uuid::new_v4()));
        let start = |axis| {
            LiveBackend::new(ConfigManager::from_dir(&dir), dir.clone(), axis, false).unwrap()
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        {
            let backend = start(AppAxis::Music);
            let initial = backend.current_snapshot();
            assert_eq!((initial.volume, initial.muted), (0.85, false));
            rt.block_on(backend.set_volume(Some(0.16), None, None))
                .unwrap();
            rt.block_on(backend.set_volume(Some(0.23), Some(true), None))
                .unwrap();
            assert_eq!(backend.inner.db.load_playback_level().unwrap(), None);
            backend.checkpoint_playback(Checkpoint::Periodic);
            assert_eq!(
                backend.inner.db.load_playback_level().unwrap(),
                Some((0.23, true))
            );
        }
        {
            let backend = start(AppAxis::YouTube);
            let snap = backend.current_snapshot();
            assert_eq!((snap.volume, snap.muted), (0.23, true));
            let actual = backend.inner.audio.snapshot_metrics();
            assert_eq!((actual.volume, actual.muted), (0.23, true));
            assert!(
                rt.block_on(backend.set_volume(Some(f32::NAN), Some(false), None))
                    .is_err()
            );
            assert!(backend.current_snapshot().muted);
            rt.block_on(backend.set_volume(Some(0.0), Some(false), None))
                .unwrap();
            backend.stop_playback();
        }
        {
            let backend = start(AppAxis::Music);
            let actual = backend.inner.audio.snapshot_metrics();
            assert_eq!((actual.volume, actual.muted), (0.0, false));
            assert_eq!(backend.current_snapshot().status, PlaybackStatus::Stopped);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "rustyoutube")]
    async fn wait_for_native_metrics(
        backend: &LiveBackend,
        ready: impl Fn(&AudioMetrics) -> bool,
    ) -> AudioMetrics {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let metrics = backend.inner.audio.snapshot_metrics();
                if ready(&metrics) {
                    return metrics;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("native decoder did not reach the expected state")
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn open_failure_during_resume_skips_corrupt_local_track() {
        let dir = std::env::temp_dir().join(format!("rytm-open-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::Music);
        let broken = dir.join("broken.wav");
        let good = dir.join("good.wav");
        std::fs::write(&broken, b"invalid audio").unwrap();
        write_test_wav_seconds(&good, 4);
        let track = |id: &str, path: &Path| Track {
            id: id.into(),
            source: MediaSource::Local,
            thumbnail_url: "about:blank".into(),
            local_path: Some(path.to_string_lossy().into_owned()),
            duration_ms: 4_000,
            ..Default::default()
        };
        rt.block_on(async {
            let first = track("broken", &broken);
            backend
                .inner
                .player
                .write()
                .replace_queue(vec![first.clone(), track("good", &good)], 0);
            backend.start_now(first, 1_500).await;
            let fault =
                wait_for_native_metrics(&backend, |m| matches!(m.status, PlaybackStatus::Error(_)))
                    .await;
            assert_eq!(fault.seek_rollback_ms, None);
            backend.ticker_step(1).await;
            wait_for_native_metrics(&backend, |m| m.status == PlaybackStatus::Playing).await;
            let snap = backend.current_snapshot();
            assert_eq!(snap.queue.current_index, Some(1));
            assert_eq!(snap.current_track.unwrap().id, "good");
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn rejected_native_seek_restores_the_queue_checkpoint_and_retry_position() {
        check_rejected_native_seek(AfterFailure::Tick);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn rejected_native_seek_can_resume_before_the_next_tick() {
        check_rejected_native_seek(AfterFailure::Resume);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn rejected_native_seek_can_stop_before_the_next_tick() {
        check_rejected_native_seek(AfterFailure::Stop);
    }

    #[cfg(feature = "rustyoutube")]
    enum AfterFailure {
        Tick,
        Resume,
        Stop,
    }

    #[cfg(feature = "rustyoutube")]
    fn check_rejected_native_seek(action: AfterFailure) {
        let dir = std::env::temp_dir().join(format!("rytm-seek-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::Music);
        let path = dir.join("short.wav");
        write_test_wav_seconds(&path, 2);
        let track = Track {
            id: "short".into(),
            source: MediaSource::Local,
            thumbnail_url: "about:blank".into(),
            local_path: Some(path.to_string_lossy().into_owned()),
            duration_ms: 4_000,
            ..Default::default()
        };
        rt.block_on(async {
            backend
                .enqueue(EnqueueRequest {
                    tracks: vec![
                        track.clone(),
                        Track {
                            id: "next".into(),
                            ..track
                        },
                    ],
                    play_now: Some(true),
                    ..Default::default()
                })
                .await
                .unwrap();
            wait_for_native_metrics(&backend, |m| m.raw_position_ms >= 100).await;
            backend.pause().await.unwrap();
            backend.seek(3_000).await.unwrap();
            let confirmed =
                wait_for_native_metrics(&backend, |m| matches!(m.status, PlaybackStatus::Error(_)))
                    .await
                    .raw_position_ms;
            assert!((100..2_000).contains(&confirmed));
            if matches!(action, AfterFailure::Stop) {
                backend.stop_playback();
                let (_, position) = backend
                    .inner
                    .db
                    .load_queue_with_position()
                    .unwrap()
                    .unwrap();
                assert_eq!(position, confirmed);
                assert_eq!(backend.current_snapshot().position_ms, confirmed);
            }
            if matches!(action, AfterFailure::Tick) {
                backend.ticker_step(1).await;
                tokio::task::yield_now().await;
                let snapshot = backend.current_snapshot();
                assert_eq!(snapshot.position_ms, confirmed);
                assert_eq!(snapshot.current_track.unwrap().id, "short");
                assert!(matches!(snapshot.status, PlaybackStatus::Error(_)));
            }
            let retried = backend.resume().await.unwrap();
            assert_eq!(retried.position_ms, confirmed);
            assert_eq!(retried.current_track.unwrap().id, "short");
            let (queue, persisted) = backend
                .inner
                .db
                .load_queue_with_position()
                .unwrap()
                .unwrap();
            assert_eq!(
                persisted, confirmed,
                "the failed seek must not be restored at startup"
            );
            assert_eq!(queue.current_index, Some(0));
            wait_for_native_metrics(&backend, |m| {
                assert!(!matches!(m.status, PlaybackStatus::Error(_)));
                m.raw_position_ms > confirmed
            })
            .await;
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn resume_music_reopens_stopped_at_the_focused_duplicate() {
        let dir = std::env::temp_dir().join(format!("rytm-resume-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::Music);
        let path = dir.join("music.wav");
        write_test_wav_seconds(&path, 20);
        let track = Track {
            id: "song".into(),
            source: MediaSource::Local,
            thumbnail_url: "about:blank".into(),
            local_path: Some(path.to_string_lossy().into_owned()),
            duration_ms: 20_000,
            ..Default::default()
        };
        rt.block_on(async {
            backend
                .enqueue(EnqueueRequest {
                    tracks: vec![
                        track.clone(),
                        track.clone(),
                        Track {
                            id: "other".into(),
                            ..track.clone()
                        },
                    ],
                    ..Default::default()
                })
                .await
                .unwrap();
            backend.play_queue_index(1).await.unwrap();
            backend.seek(8_000).await.unwrap();
            backend.reorder_queue(1, 2).await.unwrap();
            backend.remove_queue_item(1).await.unwrap();
            backend.switch_axis(AppAxis::YouTube).await.unwrap();
            backend.pause().await.unwrap();
            assert!(
                backend
                    .youtube_continue_watching()
                    .await
                    .unwrap()
                    .is_empty()
            );
            backend.stop_playback();
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let (backend, rt) = resume_test_backend(&dir, AppAxis::YouTube);
        rt.block_on(async {
            let restored = backend.snapshot().await.unwrap();
            assert_eq!(restored.status, PlaybackStatus::Stopped);
            assert_eq!(restored.position_ms, 8_000);
            assert_eq!(restored.queue.current_index, Some(1));
            assert_eq!(restored.current_track.unwrap().id, "song");
            assert!(!backend.inner.audio.is_carrying("song"));
            let resumed = backend.resume().await.unwrap();
            assert_eq!(resumed.position_ms, 8_000);
            assert!(backend.inner.audio.is_carrying("song"));
            assert!(backend.inner.audio.snapshot_metrics().position_ms >= 8_000);
            let fresh = backend
                .play(PlayRequest {
                    track: Some(track),
                    ..Default::default()
                })
                .await
                .unwrap();
            assert_eq!(fresh.position_ms, 0);
            backend.play_queue_index(1).await.unwrap();
            backend.seek(12_000).await.unwrap();
            backend.inner.player.write().snapshot.queue.autoplay_radio = false;
            backend.song_ends().await;
            assert_eq!(backend.current_snapshot().status, PlaybackStatus::Stopped);
            assert_eq!(
                backend
                    .inner
                    .db
                    .load_queue_with_position()
                    .unwrap()
                    .unwrap()
                    .1,
                0
            );
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn cinema_engine_change_reopens_the_current_video_at_its_media_time() {
        let dir = std::env::temp_dir().join(format!("rytm-video-handoff-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::YouTube,
            false,
        )
        .unwrap();
        backend.inner.audio.set_muted(true);
        let path = dir.join("video.wav");
        write_test_wav_seconds(&path, 10);
        let video = VideoItem {
            duration_ms: 10_000,
            thumbnail_url: "about:blank".into(),
            ..fallback_video("video-retry")
        };
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(&video.id, "wav", "audio/wav", &std::fs::read(path).unwrap())
            .unwrap();
        let mut config = backend.config_snapshot();
        config.video_sync_native_audio = false;
        backend.update_config(config.clone()).await.unwrap();
        backend.handoff_to_muxed_cinema(video.clone(), 2_000, true);
        config.video_sync_native_audio = true;
        backend.update_config(config.clone()).await.unwrap();
        let playing = backend.current_snapshot();
        assert_eq!(playing.video_mode, Some(CinemaVideoMode::SyncedNative));
        assert_eq!(playing.audio_media_id.as_deref(), Some(video.id.as_str()));
        assert_eq!(playing.position_ms, 2_000);
        wait_for_native_metrics(&backend, |m| m.raw_position_ms > 2_010).await;

        backend.pause().await.unwrap();
        config.audio_engine = "webview".into();
        backend.update_config(config.clone()).await.unwrap();
        assert_eq!(
            backend.current_snapshot().video_mode,
            Some(CinemaVideoMode::MuxedBrowser)
        );
        backend.seek(3_000).await.unwrap();
        config.audio_engine = "native".into();
        backend.update_config(config).await.unwrap();
        let paused = backend.current_snapshot();
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert_eq!(paused.position_ms, 3_000);
        backend.resume().await.unwrap();
        wait_for_native_metrics(&backend, |m| m.raw_position_ms > 3_010).await;
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn rejected_native_seek_restores_cinema_before_the_next_tick() {
        let dir = std::env::temp_dir().join(format!("rytm-resume-video-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::YouTube);
        let path = dir.join("video.wav");
        write_test_wav_seconds(&path, 10);
        let video = VideoItem {
            duration_ms: 30_000,
            thumbnail_url: "about:blank".into(),
            ..fallback_video("video-retry")
        };
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(&video.id, "wav", "audio/wav", &std::fs::read(path).unwrap())
            .unwrap();
        rt.block_on(async {
            backend.start_youtube_synced_audio(
                video.clone(),
                Some(6_000),
                false,
                CinemaStart::Select,
            );
            wait_for_native_metrics(&backend, |m| m.raw_position_ms >= 6_100).await;
            backend.pause().await.unwrap();
            backend.seek(15_000).await.unwrap();
            let fault =
                wait_for_native_metrics(&backend, |m| matches!(m.status, PlaybackStatus::Error(_)))
                    .await;
            let confirmed = fault.seek_rollback_ms.unwrap();
            assert!((6_100..10_000).contains(&confirmed));
            let retried = backend.toggle_play_pause().await.unwrap();
            assert_eq!(retried.position_ms, confirmed);
            assert_eq!(retried.video_mode, Some(CinemaVideoMode::SyncedNative));
            assert_eq!(retried.current_video.unwrap().id, video.id);
            assert_eq!(
                backend.youtube_continue_watching().await.unwrap()[0].1,
                confirmed
            );
            wait_for_native_metrics(&backend, |m| {
                assert!(!matches!(m.status, PlaybackStatus::Error(_)));
                m.raw_position_ms > confirmed
            })
            .await;
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn a_pause_sent_for_one_video_never_lands_on_the_video_that_replaced_it() {
        let dir = std::env::temp_dir().join(format!("rytm-pause-video-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::YouTube);
        let path = dir.join("tone.wav");
        write_test_wav_seconds(&path, 10);
        let wav = std::fs::read(path).unwrap();
        for id in ["held", "next"] {
            backend
                .inner
                .cache
                .read()
                .write_cached_bytes(id, "wav", "audio/wav", &wav)
                .unwrap();
        }
        let video = |id: &str| VideoItem {
            duration_ms: 10_000,
            ..fallback_video(id)
        };
        let start = |id: &str| {
            backend.start_youtube_synced_audio(video(id), None, false, CinemaStart::Select);
        };
        let waiting = || {
            backend
                .inner
                .pending_pause_while_loading
                .load(Ordering::Acquire)
        };
        let playing = || {
            let snap = backend.current_snapshot();
            (snap.current_video.map(|video| video.id), snap.status)
        };
        let next_loading = (Some("next".to_owned()), PlaybackStatus::Loading);
        rt.block_on(async {
            // The pause that ends a hold on one video arrives after the next one has started.
            start("held");
            start("next");
            backend.pause_video("held".into()).await.unwrap();
            assert_eq!(playing(), next_loading);
            assert!(!waiting());

            // The next video takes over while that pause is on its way to the player lock.
            // The test holds the lock in a form that lets the pause read the player but not
            // change it, so a pause that decided on what it read would now be out of date.
            start("held");
            std::thread::scope(|scope| {
                let player = backend.inner.player.upgradable_read();
                let pause = scope.spawn(|| backend.pause_playback(Some("held")));
                std::thread::sleep(Duration::from_millis(50));
                let mut player = parking_lot::RwLockUpgradableReadGuard::upgrade(player);
                play_cinema_handoff(&mut player, video("next"), 0, false);
                player.set_status(PlaybackStatus::Loading);
                drop(player);
                pause.join().expect("the pause returns");
            });
            assert_eq!(playing(), next_loading);
            assert!(!waiting());

            // The pause and the real start race. Whichever comes first, the new video plays.
            for _ in 0..40 {
                start("held");
                let go = std::sync::Barrier::new(2);
                std::thread::scope(|scope| {
                    scope.spawn(|| {
                        let _runtime = rt.enter();
                        go.wait();
                        start("next");
                    });
                    scope.spawn(|| {
                        go.wait();
                        backend.pause_playback(Some("held"));
                    });
                });
                assert_eq!(playing(), next_loading);
                assert!(!waiting());
            }
            wait_for_native_metrics(&backend, |m| {
                m.status == PlaybackStatus::Playing && m.raw_position_ms > 0
            })
            .await;

            // The request still pauses the video it names. That video is loading, so the
            // pause waits for it, and the video that starts next does not inherit the wait.
            let paused = backend.pause_video("next".into()).await.unwrap();
            assert_eq!(paused.status, PlaybackStatus::Paused);
            assert!(waiting());
            start("held");
            assert_eq!(
                playing(),
                (Some("held".to_owned()), PlaybackStatus::Loading)
            );
            assert!(!waiting());
            wait_for_native_metrics(&backend, |m| {
                m.status == PlaybackStatus::Playing && m.raw_position_ms > 0
            })
            .await;
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn a_sleep_timer_that_goes_off_says_so_and_one_that_is_switched_off_does_not() {
        let dir = std::env::temp_dir().join(format!("rytm-sleep-fired-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::YouTube);
        let state = Arc::new(ServerState::new(
            Arc::new(backend.clone()),
            "tok".to_string(),
        ));
        backend.attach_server_state(&state);
        let mut events = state.ws.subscribe();
        let mut reports = || {
            let mut seen = Vec::new();
            while let Ok(event) = events.try_recv() {
                if let WsEvent::SleepTimer(status) = event {
                    seen.push(status);
                }
            }
            seen
        };
        let path = dir.join("one-second.wav");
        write_test_wav(&path);
        let video = VideoItem {
            duration_ms: 1_250,
            ..fallback_video("sleep-fired")
        };
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(&video.id, "wav", "audio/wav", &std::fs::read(path).unwrap())
            .unwrap();
        rt.block_on(async {
            // Set to the end of the video and switched off again, as any client can.
            backend
                .set_sleep_timer("end_of_track".into(), None)
                .await
                .unwrap();
            let off = backend.set_sleep_timer("off".into(), None).await.unwrap();
            assert!(!off.fired);
            let switched = reports();
            assert_eq!(
                switched
                    .iter()
                    .map(|status| (status.mode.as_str(), status.fired))
                    .collect::<Vec<_>>(),
                [("end_of_track", false), ("off", false)]
            );

            // Left alone until the video ends.
            backend
                .set_sleep_timer("end_of_track".into(), None)
                .await
                .unwrap();
            backend.start_youtube_synced_audio(video, None, false, CinemaStart::Select);
            tokio::time::timeout(Duration::from_secs(5), async {
                while backend.current_snapshot().status != PlaybackStatus::Stopped {
                    backend.ticker_step(1).await;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the video ends");
            let ran_out = reports();
            let last = ran_out.last().expect("a report of the timer going off");
            assert!(last.fired && !last.active && last.mode == "off");
            assert_eq!(ran_out.iter().filter(|status| status.fired).count(), 1);
            // The mark is on that one report. The status read later is plain.
            assert!(!backend.sleep_timer_status().await.unwrap().fired);
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn native_video_eof_replays_from_start_and_repeats_until_sleep() {
        let dir = std::env::temp_dir().join(format!("rytm-cinema-eof-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::YouTube);
        assert!(backend.inner.audio.is_headless());
        let path = dir.join("one-second.wav");
        write_test_wav(&path);
        let video = VideoItem {
            duration_ms: 1_250,
            ..fallback_video("cached-eof")
        };
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(&video.id, "wav", "audio/wav", &std::fs::read(path).unwrap())
            .unwrap();
        let advance_until = |repeating: bool, epoch: u64| {
            let backend = backend.clone();
            async move {
                tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        backend.ticker_step(1).await;
                        let snap = backend.current_snapshot();
                        if (!repeating && snap.status == PlaybackStatus::Stopped)
                            || (repeating
                                && snap.sync_epoch > epoch
                                && snap.status == PlaybackStatus::Playing
                                && snap.position_ms > 0)
                        {
                            return snap;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap_or_else(|_| {
                    let snap = backend.current_snapshot();
                    panic!(
                        "native WAV timeout: repeating={repeating}, epoch={epoch}, status={:?}, position_ms={}, sync_epoch={}, audio={:?}",
                        snap.status, snap.position_ms, snap.sync_epoch,
                        backend.inner.audio.snapshot_metrics(),
                    )
                })
            }
        };
        rt.block_on(async {
            let queue = {
                let mut player = backend.inner.player.write();
                player.play_track(Track {
                    id: "queued-song".into(),
                    ..Default::default()
                });
                player.snapshot.queue.clone()
            };
            backend.start_youtube_synced_audio(video.clone(), None, false, CinemaStart::Select);
            assert!(
                backend
                    .youtube_save_progress(video.id.clone(), 6_000, 20_000)
                    .await
                    .unwrap()
                    .is_some()
            );
            let ended = advance_until(false, 0).await;
            assert_eq!(ended.position_ms, ended.duration_ms);
            assert!(
                backend
                    .inner
                    .db
                    .get_video_progress(&video.id)
                    .unwrap()
                    .is_none()
            );
            let replay = backend.toggle_play_pause().await.unwrap();
            assert_eq!(replay.position_ms, 0);
            assert!(backend.inner.audio.is_carrying(&video.id));
            backend
                .set_ab_loop(Some(0), Some(video.duration_ms), false)
                .await
                .unwrap();
            let looped = advance_until(true, replay.sync_epoch).await;
            assert_eq!(looped.ab_loop, Some((0, video.duration_ms)));
            assert_eq!(
                backend
                    .video_ended(video.id.clone(), ended.sync_epoch)
                    .await
                    .unwrap()
                    .sync_epoch,
                looped.sync_epoch
            );
            backend
                .set_sleep_timer("end_of_track".into(), None)
                .await
                .unwrap();
            let asleep = advance_until(false, 0).await;
            assert_eq!(asleep.ab_loop, looped.ab_loop);
            assert!(!backend.sleep_timer_status().await.unwrap().active);
            backend
                .set_ab_loop(Some(200), Some(800), false)
                .await
                .unwrap();
            let segment = backend.resume().await.unwrap();
            assert_eq!(segment.position_ms, 200);
            let wrapped = advance_until(true, segment.sync_epoch).await;
            assert_eq!(wrapped.ab_loop, Some((200, 800)));
            assert!(wrapped.position_ms >= 200 && wrapped.position_ms < 800);

            let old_session = backend.inner.active_video_seq.load(Ordering::Acquire);
            let next = VideoItem {
                id: "other-eof".into(),
                ..video.clone()
            };
            let (cached, _) = backend
                .inner
                .cache
                .read()
                .get_cached_file(&video.id)
                .unwrap();
            backend
                .inner
                .cache
                .read()
                .write_cached_bytes(
                    &next.id,
                    "wav",
                    "audio/wav",
                    &std::fs::read(cached).unwrap(),
                )
                .unwrap();
            backend.start_youtube_synced_audio(next.clone(), None, false, CinemaStart::Select);
            assert!(!backend.finish_native_video(&video.id, old_session, wrapped.sync_epoch));
            let active = backend
                .video_ended(video.id, wrapped.sync_epoch)
                .await
                .unwrap();
            assert_eq!(active.current_video.unwrap().id, next.id);
            assert_eq!(active.ab_loop, None);
            assert!(backend.inner.audio.is_carrying(&next.id));
            let ended = backend
                .video_ended(next.id.clone(), active.sync_epoch)
                .await
                .unwrap();
            assert_eq!(ended.status, PlaybackStatus::Stopped);
            let replay = backend.resume().await.unwrap();
            assert_eq!(replay.position_ms, 0);
            assert!(backend.inner.audio.is_carrying(&next.id));
            assert_eq!(replay.queue.current_index, queue.current_index);
            assert_eq!(replay.queue.items[0].id, queue.items[0].id);
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn resume_video_uses_native_clock_and_keeps_only_display_metadata() {
        let dir = std::env::temp_dir().join(format!("rytm-resume-{}", uuid::Uuid::new_v4()));
        let (backend, rt) = resume_test_backend(&dir, AppAxis::Music);
        let path = dir.join("video.wav");
        write_test_wav_seconds(&path, 20);
        let mut video = fallback_video("cached-video");
        video.duration_ms = 20_000;
        video.title = "Offline video".into();
        video.description = Some("unneeded description".into());
        video.thumbnail_url = "about:blank?token=fixture".into();
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(
                &video.id,
                "wav",
                "audio/wav",
                &std::fs::read(&path).unwrap(),
            )
            .unwrap();
        backend
            .inner
            .db
            .put_cached_sponsorblock("cached-video:youtube", &[])
            .unwrap();
        rt.block_on(async {
            let song = Track {
                id: "song".into(),
                source: MediaSource::Local,
                local_path: Some(path.to_string_lossy().into_owned()),
                thumbnail_url: "about:blank".into(),
                duration_ms: 20_000,
                ..Default::default()
            };
            backend
                .enqueue(EnqueueRequest {
                    tracks: vec![song.clone(), song],
                    play_now: Some(true),
                    ..Default::default()
                })
                .await
                .unwrap();
            backend.seek(3_600).await.unwrap();
            backend
                .youtube_save_progress(video.id.clone(), 10_000, video.duration_ms)
                .await
                .unwrap();
            backend
                .play(PlayRequest {
                    video: Some(video.clone()),
                    ..Default::default()
                })
                .await
                .unwrap();
            backend.pause().await.unwrap();
            assert_eq!(
                backend.youtube_continue_watching().await.unwrap()[0].1,
                10_000
            );
            backend.seek(8_000).await.unwrap();
            backend.resume().await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    backend.ticker_step(100).await;
                    if backend
                        .youtube_continue_watching()
                        .await
                        .unwrap()
                        .first()
                        .is_some_and(|(_, pos)| *pos > 8_000)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            backend.switch_axis(AppAxis::Music).await.unwrap();
            backend.reorder_queue(0, 1).await.unwrap();
            assert_eq!(
                backend
                    .inner
                    .db
                    .load_queue_with_position()
                    .unwrap()
                    .unwrap()
                    .1,
                3_600
            );
            backend.remove_queue_item(1).await.unwrap();
            assert_eq!(
                backend
                    .inner
                    .db
                    .load_queue_with_position()
                    .unwrap()
                    .unwrap()
                    .1,
                0
            );
            assert!(backend.inner.audio.is_carrying(&video.id));
            backend.stop_playback();
        });
        drop(backend);
        drop(rt);
        let (backend, rt) = resume_test_backend(&dir, AppAxis::Music);
        rt.block_on(async {
            let entries = backend.youtube_continue_watching().await.unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].0.title, video.title);
            assert!(entries[0].0.description.is_none());
            assert!(!entries[0].0.thumbnail_url.contains('?'));
            assert!(entries[0].1 > 8_000);
            backend
                .play(PlayRequest {
                    video: Some(video.clone()),
                    position_ms: Some(entries[0].1),
                    ..Default::default()
                })
                .await
                .unwrap();
            backend
                .youtube_save_progress(video.id.clone(), 0, video.duration_ms)
                .await
                .unwrap();
            backend.ticker_step(100).await;
            backend.stop_playback();
            assert!(
                backend
                    .youtube_continue_watching()
                    .await
                    .unwrap()
                    .is_empty()
            );
        });
        drop(backend);
        drop(rt);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn late_progress_events_cannot_revive_dismissed_or_live_videos() {
        let dir = std::env::temp_dir().join(format!("rytm-late-progress-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::YouTube,
            true,
        )
        .unwrap();
        let video = fallback_video("resume-test");
        backend.inner.player.write().play_video(video);
        backend
            .youtube_save_progress("resume-test".into(), 9_000, 20_000)
            .await
            .unwrap();
        backend
            .youtube_save_progress("resume-test".into(), 0, 20_000)
            .await
            .unwrap();
        let stale = backend
            .youtube_save_progress(" resume-test ".into(), 10_000, 20_000)
            .await
            .unwrap();
        backend
            .inner
            .resume_persistence
            .lock()
            .live_video_ids
            .insert("live-stream".into());
        let live = backend
            .youtube_save_progress("live-stream".into(), 15_000, 0)
            .await
            .unwrap();
        let saved = backend.youtube_list_progress().await.unwrap();
        backend
            .inner
            .active_video_seq
            .fetch_add(1, Ordering::AcqRel);
        let fresh = backend
            .youtube_save_progress("resume-test".into(), 12_000, 20_000)
            .await
            .unwrap();
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
        assert!(stale.is_none() && live.is_none() && saved.is_empty());
        assert_eq!(fresh.unwrap().position_ms, 12_000);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn youtube_progress_roundtrip_and_clears_near_completion() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-progress-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let saved = backend
            .youtube_save_progress("vid_abc".to_string(), 42_000, 180_000)
            .await
            .expect("save progress")
            .expect("progress stored");
        assert_eq!(saved.video_id, "vid_abc");
        assert_eq!(saved.position_ms, 42_000);

        let list = backend
            .youtube_list_progress()
            .await
            .expect("list progress");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].video_id, "vid_abc");

        backend
            .youtube_save_progress("newer".into(), 11_000, 50_000)
            .await
            .unwrap();
        let items = backend.youtube_continue_watching().await.unwrap();
        assert_eq!(
            items
                .iter()
                .map(|(v, p)| (v.id.as_str(), *p))
                .collect::<Vec<_>>(),
            [("newer", 11_000), ("vid_abc", 42_000)]
        );
        backend
            .youtube_save_progress("newer".into(), 0, 50_000)
            .await
            .unwrap();

        // >=95% watched removes resume entry automatically.
        let cleared = backend
            .youtube_save_progress("vid_abc".to_string(), 175_000, 180_000)
            .await
            .expect("clear near end");
        assert!(cleared.is_none());
        assert!(
            backend
                .youtube_list_progress()
                .await
                .expect("list after clear")
                .is_empty()
        );

        assert!(matches!(
            backend.youtube_comments("   ".to_string(), 10).await,
            Err(BackendError::BadRequest(_))
        ));
        assert!(matches!(
            backend.youtube_channel_videos("".to_string(), true).await,
            Err(BackendError::BadRequest(_))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn native_local_file_can_follow_the_same_session_to_browser_audio() {
        let dir =
            std::env::temp_dir().join(format!("rytm-native-handoff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .unwrap();
        assert!(backend.can_switch_audio_engine());
        let wav = dir.join("native.wav");
        write_test_wav_seconds(&wav, 8);
        let snap = backend
            .play_local_file(wav.to_string_lossy().into())
            .await
            .unwrap();
        let id = snap.current_track.unwrap().id;
        assert!(backend.should_use_native_audio());
        assert!(backend.get_cached_audio_path(id.clone()).await.is_none());

        let mut config = backend.get_config().await.unwrap();
        config.audio_engine = "webview".into();
        backend.update_config(config).await.unwrap();
        assert!(backend.should_use_browser_audio());
        assert_eq!(
            backend.get_cached_audio_path(id.clone()).await,
            Some(wav.canonicalize().unwrap())
        );
        backend.seek(1_500).await.unwrap();
        let mut config = backend.get_config().await.unwrap();
        config.audio_engine = "native".into();
        backend.update_config(config).await.unwrap();
        assert!(backend.get_cached_audio_path(id.clone()).await.is_none());
        let resumed = backend.current_snapshot();
        assert_eq!(resumed.audio_media_id.as_ref(), Some(&id));
        assert_eq!(resumed.position_ms, 1_500);
        assert!(matches!(
            resumed.status,
            PlaybackStatus::Loading | PlaybackStatus::Playing
        ));

        backend.pause().await.unwrap();
        for target in ["webview", "native"] {
            let mut config = backend.get_config().await.unwrap();
            config.audio_engine = target.into();
            backend.update_config(config).await.unwrap();
            let snap = backend.current_snapshot();
            assert_eq!(snap.status, PlaybackStatus::Paused);
            assert_eq!(snap.position_ms, 1_500);
            assert_eq!(
                backend.inner.audio.snapshot_metrics().status,
                PlaybackStatus::Stopped
            );
        }
        let restarted = backend.resume().await.unwrap();
        assert_eq!(restarted.position_ms, 1_500);
        assert_eq!(restarted.audio_media_id, Some(id));

        drop(backend);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn browser_audio_only_serves_the_current_explicitly_opened_local_source() {
        let (dir, backend) = security_test_backend();
        let wav = dir.join("song.wav");
        let other = dir.join("other.wav");
        write_test_wav(&wav);
        write_test_wav(&other);
        let canonical = wav.canonicalize().unwrap();
        let id = local_track_id(&canonical);
        let other = other.canonicalize().unwrap();
        let other_id = local_track_id(&other);
        let open = || backend.get_cached_audio_path(id.clone());
        assert!(open().await.is_none());
        let snap = backend
            .play_local_file(wav.to_string_lossy().into())
            .await
            .unwrap();
        assert_eq!(open().await.as_deref(), Some(canonical.as_path()));
        let mut forged = snap.current_track.unwrap();
        forged.local_path = Some(other.to_string_lossy().into());
        backend.inner.player.write().play_track(forged.clone());
        assert!(open().await.is_none());
        forged.id = other_id.clone();
        backend.inner.player.write().play_track(forged);
        assert!(backend.get_cached_audio_path(other_id).await.is_none());
        assert!(open().await.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn play_local_file_validates_extension_and_plays_wav() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-localfile-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let txt_path = dir.join("notes.txt");
        std::fs::write(&txt_path, b"not audio").unwrap();
        let wav_path = dir.join("local_sample.wav");
        write_test_wav(&wav_path);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");

        assert!(matches!(
            backend.play_local_file("  ".to_string()).await,
            Err(BackendError::BadRequest(_))
        ));
        assert!(matches!(
            backend
                .play_local_file(txt_path.to_string_lossy().to_string())
                .await,
            Err(BackendError::BadRequest(_))
        ));

        let snap = backend
            .play_local_file(wav_path.to_string_lossy().to_string())
            .await
            .expect("play valid wav");
        let track = snap.current_track.expect("current_track");
        assert_eq!(track.source, MediaSource::Local);
        assert_eq!(track.title, "local_sample");
        assert!(track.id.starts_with("local:"));
        assert_eq!(snap.audio_media_id.as_deref(), Some(track.id.as_str()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_helpers_normalize_and_shuffle() {
        assert_eq!(normalize_discover_mode("uncharted"), "unheard_radar");
        assert_eq!(normalize_discover_mode("new-artists"), "new_artists");
        assert_eq!(normalize_discover_mode("bridge"), "taste_bridge");

        let mut a = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let mut b = a.clone();
        deterministic_shuffle(&mut a, 1);
        deterministic_shuffle(&mut b, 2);
        assert_ne!(a, b);
    }

    #[tokio::test]
    async fn wallpaper_crud_validates_size_mime_overwrites_and_is_idempotent() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wallpaper-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        assert!(matches!(
            backend
                .save_wallpaper_bytes(Vec::new(), "image/png".to_string())
                .await,
            Err(BackendError::BadRequest(_))
        ));
        assert!(matches!(
            backend
                .save_wallpaper_bytes(
                    vec![1u8; MAX_WALLPAPER_UPLOAD_BYTES + 1],
                    "image/png".to_string()
                )
                .await,
            Err(BackendError::BadRequest(_))
        ));
        assert!(matches!(
            backend
                .save_wallpaper_bytes(b"hello".to_vec(), "text/plain".to_string())
                .await,
            Err(BackendError::BadRequest(_))
        ));

        let png_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        for claimed in ["image/jpeg", "image/webp", "image/gif", "image/avif"] {
            assert!(matches!(
                backend
                    .save_wallpaper_bytes(png_bytes.clone(), claimed.into())
                    .await,
                Err(BackendError::BadRequest(_))
            ));
        }
        for claimed in ["image/png", "application/octet-stream"] {
            assert!(matches!(
                backend
                    .save_wallpaper_bytes(b"not an image".to_vec(), claimed.into())
                    .await,
                Err(BackendError::BadRequest(_))
            ));
        }
        let src = backend
            .save_wallpaper_bytes(png_bytes.clone(), "image/png".to_string())
            .await
            .expect("save png");
        assert_eq!(src, "local");
        assert!(dir.join("wallpapers").join("custom.png").is_file());

        let (loaded, mime) = backend.load_wallpaper().await.expect("load png");
        assert_eq!(loaded, png_bytes);
        assert_eq!(mime, "image/png");

        let ext_file = dir.join("wall.jpg");
        let jpeg_bytes = b"\xff\xd8\xffjpeg-payload".to_vec();
        std::fs::write(&ext_file, &jpeg_bytes).expect("write jpg");
        for path in [ext_file, dir.join("missing.png")] {
            let result = backend
                .save_wallpaper_from_path(path.to_string_lossy().into_owned())
                .await;
            assert!(
                matches!(result, Err(BackendError::BadRequest(message)) if message == "local path wallpaper import is disabled")
            );
        }
        let src2 = backend
            .save_wallpaper_bytes(jpeg_bytes.clone(), "application/octet-stream".to_string())
            .await
            .expect("sniff and save JPEG bytes");
        assert_eq!(src2, "local");
        assert!(!dir.join("wallpapers").join("custom.png").exists());
        assert!(dir.join("wallpapers").join("custom.jpg").is_file());

        let (loaded2, mime2) = backend.load_wallpaper().await.expect("load jpg");
        assert_eq!(loaded2, jpeg_bytes);
        assert_eq!(mime2, "image/jpeg");

        backend.delete_wallpaper().await.expect("delete 1");
        assert!(matches!(
            backend.load_wallpaper().await,
            Err(BackendError::NotFound(_))
        ));
        backend
            .delete_wallpaper()
            .await
            .expect("delete 2 idempotent");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn switch_axis_and_cinema_next_prev_do_not_kill_playback() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-axis-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let wav_path = dir.join("axis_tone.wav");
        write_test_wav(&wav_path);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(
            Arc::new(backend.clone()),
            "tok".to_string(),
        ));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let snap = backend
            .play_local_file(wav_path.to_string_lossy().into_owned())
            .await
            .expect("play wav");
        let media_id = snap.current_track.as_ref().expect("track").id.clone();

        let switched = RytmBackend::switch_axis(&backend, AppAxis::YouTube)
            .await
            .expect("switch to youtube");
        assert_eq!(switched.axis, AppAxis::YouTube);
        assert_eq!(
            switched.current_track.as_ref().map(|t| t.id.as_str()),
            Some(media_id.as_str())
        );
        assert!(backend.inner.audio.is_carrying(&media_id));

        let mut saw_youtube_state = false;
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::State(s) = ev {
                if s.axis == AppAxis::YouTube {
                    saw_youtube_state = true;
                }
            }
        }
        assert!(saw_youtube_state);

        // Cinema playback on YouTube axis must survive user next() / prev().
        *backend.inner.video_mode.write() = Some(CinemaVideoMode::MuxedBrowser);
        {
            let mut player = backend.inner.player.write();
            player.play_video(fallback_video("vid123"));
            player.set_status(PlaybackStatus::Playing);
        }
        let after_next = backend.next().await.expect("next on yt");
        assert_eq!(after_next.axis, AppAxis::YouTube);
        assert_eq!(after_next.video_mode, Some(CinemaVideoMode::MuxedBrowser));
        assert_eq!(
            after_next.current_video.as_ref().map(|v| v.id.as_str()),
            Some("vid123")
        );
        let after_prev = backend.prev().await.expect("prev on yt");
        assert_eq!(after_prev.axis, AppAxis::YouTube);
        assert_eq!(after_prev.video_mode, Some(CinemaVideoMode::MuxedBrowser));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn play_now_replaces_queue_and_clear_queue_stops_music() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-queue-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let t1 = Track {
            id: "t1".into(),
            title: "One".into(),
            ..Default::default()
        };
        let t2 = Track {
            id: "t2".into(),
            title: "Two".into(),
            ..Default::default()
        };
        let t3 = Track {
            id: "t3".into(),
            title: "Three".into(),
            ..Default::default()
        };
        let t4 = Track {
            id: "t4".into(),
            title: "Four".into(),
            ..Default::default()
        };

        let q1 = backend
            .enqueue(EnqueueRequest {
                tracks: vec![t1, t2],
                ..Default::default()
            })
            .await
            .expect("enqueue initial");
        assert_eq!(q1.items.len(), 2);

        let q2 = backend
            .enqueue(EnqueueRequest {
                tracks: vec![t3, t4],
                play_now: Some(true),
                ..Default::default()
            })
            .await
            .expect("enqueue play_now replaces");
        let ids: Vec<&str> = q2.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t3", "t4"]);
        assert_eq!(q2.current_index, Some(0));

        let cleared = backend.clear_queue().await.expect("clear queue");
        assert!(cleared.items.is_empty());
        assert_eq!(cleared.current_index, None);
        let snap = backend.snapshot().await.expect("snapshot");
        assert_eq!(snap.status, PlaybackStatus::Stopped);
        assert!(snap.current_track.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn repeat_one_user_next_advances_and_eof_restarts_stopped_engine() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-repeat1-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let wav1 = dir.join("one.wav");
        let wav2 = dir.join("two.wav");
        write_test_wav(&wav1);
        write_test_wav(&wav2);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .expect("construct backend");

        let t1 = Track {
            id: local_track_id(&wav1),
            title: "One".into(),
            duration_ms: 1_000,
            source: MediaSource::Local,
            local_path: Some(wav1.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let t2 = Track {
            id: local_track_id(&wav2),
            title: "Two".into(),
            duration_ms: 1_000,
            source: MediaSource::Local,
            local_path: Some(wav2.to_string_lossy().into_owned()),
            ..Default::default()
        };

        backend
            .enqueue(EnqueueRequest {
                tracks: vec![t1.clone(), t2.clone()],
                play_now: Some(true),
                repeat: Some(rytm_core::RepeatMode::One),
                ..Default::default()
            })
            .await
            .expect("enqueue play_now");

        // User-initiated next() advances past Repeat-One.
        let after_user_next = backend.next().await.expect("user next");
        assert_eq!(after_user_next.queue.current_index, Some(1));
        assert_eq!(
            after_user_next
                .current_track
                .as_ref()
                .map(|t| t.id.as_str()),
            Some(t2.id.as_str())
        );

        // Simulate engine stopped at EOF under RepeatMode::One -> handle_track_eof restarts t2.
        backend.inner.audio.stop();
        backend.song_ends().await;
        let after_eof = backend.snapshot().await.expect("snapshot after eof");
        assert_eq!(after_eof.queue.current_index, Some(1));
        assert_ne!(after_eof.status, PlaybackStatus::Stopped);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn update_config_preserves_live_eq_and_sleep_timer_emits_ws() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-eq-sleep-ws-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(
            Arc::new(backend.clone()),
            "tok".to_string(),
        ));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let baseline = backend.get_config().await.expect("baseline");

        let mut custom_eq = EqSettings::default();
        custom_eq.preset = "Bass".to_string();
        custom_eq.bands_db[0] = 6.0;
        backend.set_eq(custom_eq.clone()).await.expect("set_eq");

        let mut stale_update = baseline;
        stale_update.theme = "kyoto-washi".to_string();
        stale_update.custom_theme.enabled = true;
        stale_update.custom_theme.accent_hex = Some("#ff5500".to_string());
        let updated = backend
            .update_config(stale_update)
            .await
            .expect("update_config");
        assert_eq!(updated.eq.preset, "Bass");
        assert_eq!(updated.eq.bands_db[0], 6.0);
        assert_eq!(updated.theme, "kyoto-washi");
        assert!(updated.custom_theme.enabled);

        let snap = backend.snapshot().await.expect("snapshot");
        assert_eq!(snap.eq.preset, "Bass");

        backend
            .set_sleep_timer("minutes".to_string(), Some(5))
            .await
            .expect("start sleep timer");
        backend
            .set_sleep_timer("off".to_string(), None)
            .await
            .expect("cancel sleep timer");

        let mut sleep_events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::SleepTimer(s) = ev {
                sleep_events.push(s);
            }
        }
        assert!(sleep_events.iter().any(|s| s.active && s.mode == "minutes"));
        assert!(sleep_events.iter().any(|s| !s.active && s.mode == "off"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remove_playlist_track_and_paused_queue_removal_behave_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-pl-rm-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let t1 = Track {
            id: "t1".into(),
            title: "One".into(),
            ..Default::default()
        };
        let t2 = Track {
            id: "t2".into(),
            title: "Two".into(),
            ..Default::default()
        };
        let pl = backend
            .create_playlist("Mix".to_string(), None, vec![t1.clone(), t2.clone()])
            .await
            .expect("create playlist");
        let updated = backend
            .remove_playlist_track(pl.id, "t1".to_string(), None)
            .await
            .expect("remove track");
        assert_eq!(updated.tracks.len(), 1);
        assert_eq!(updated.tracks[0].id, "t2");

        // Enqueue while paused and remove current item -> must not start playing.
        backend
            .enqueue(EnqueueRequest {
                tracks: vec![t1, t2],
                ..Default::default()
            })
            .await
            .expect("enqueue");
        {
            let mut player = backend.inner.player.write();
            player.snapshot.queue.current_index = Some(0);
            player.snapshot.current_track = Some(player.snapshot.queue.items[0].clone());
            player.set_status(PlaybackStatus::Paused);
        }
        let q = backend
            .remove_queue_item(0)
            .await
            .expect("remove paused current");
        assert_eq!(q.items.len(), 1);
        let snap = backend.snapshot().await.expect("snapshot");
        assert_eq!(snap.status, PlaybackStatus::Paused);

        // Pause while Loading latches pending_pause_while_loading.
        {
            let mut player = backend.inner.player.write();
            player.set_status(PlaybackStatus::Loading);
        }
        let paused = backend.pause().await.expect("pause while loading");
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert!(
            backend
                .inner
                .pending_pause_while_loading
                .load(Ordering::Acquire)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copilot_recognizes_a_configured_keyless_local_server_without_claiming_credentials() {
        let store = AiSecretStore::default();
        for (url, ready) in [
            (Some("http://127.0.0.1:8080/v1"), true),
            (Some("http://localhost:8091"), true),
            (Some("https://[::1]:8044/v1"), true),
            (Some("https://localhost.example.org/v1"), false),
            (Some("not a URL"), false),
            (None, false),
        ] {
            let settings = AiProviderSettings {
                provider: AiProviderKind::CustomOpenAiCompatible,
                base_url: url.map(str::to_owned),
                ..Default::default()
            };
            let config = sanitized_ai_config_json(&settings, &store, None);
            assert_eq!(config["connected"], ready, "{url:?}");
            assert_eq!(config["has_credentials"], false);
            assert_eq!(config["has_api_key"], false);
            assert_eq!(config["oauth_connected"], false);
        }
    }

    #[tokio::test]
    async fn ai_config_and_dpapi_credentials_never_leak_secrets() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-ai-cfg-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let init_cfg = backend.ai_get_config().await.expect("initial ai config");
        assert_eq!(init_cfg["provider"], "codex_cli");
        assert_eq!(init_cfg["model"], "auto");
        assert_eq!(init_cfg["has_api_key"], false);
        assert_eq!(init_cfg["has_credentials"], init_cfg["oauth_connected"]);

        let ollama_cfg = backend
            .ai_update_config(serde_json::json!({
                "provider": "ollama"
            }))
            .await
            .expect("switch to ollama");
        assert_eq!(ollama_cfg["provider"], "ollama");
        assert_eq!(ollama_cfg["model"], "gpt-oss:20b");

        let updated = backend
            .ai_update_config(serde_json::json!({
                "provider": "anthropic-api",
                "model": "claude-sonnet-4-20250514",
                "max_steps": 99,
                "confirm_destructive": false
            }))
            .await
            .expect("update ai config");
        assert_eq!(updated["provider"], "anthropic_api");
        assert_eq!(updated["model"], "claude-sonnet-4-20250514");
        assert_eq!(updated["max_steps"], 16);
        assert_eq!(updated["confirm_destructive"], false);
        assert!(dir.join(AI_CONFIG_FILE).is_file());

        let reloaded = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("reload backend");
        let reloaded_cfg = reloaded.ai_get_config().await.expect("reloaded ai config");
        assert_eq!(reloaded_cfg["provider"], "anthropic_api");
        assert_eq!(reloaded_cfg["max_steps"], 16);

        let secret_key = "sk-ant-never-leak-this-secret-value";
        let saved = backend
            .ai_save_credentials(serde_json::json!({
                "provider": "anthropic_api",
                "api_key": secret_key
            }))
            .await
            .expect("save credentials");
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["has_credentials"], true);
        assert_eq!(saved["has_api_key"], true);
        assert_eq!(saved["connected"], true);
        assert_eq!(
            saved["providers_configured"],
            serde_json::json!(["anthropic_api"])
        );

        let saved_raw = serde_json::to_string(&saved).expect("serialize saved response");
        assert!(!saved_raw.contains(secret_key));
        let fetched_raw =
            serde_json::to_string(&backend.ai_get_config().await.expect("get after save"))
                .expect("serialize get response");
        assert!(!fetched_raw.contains(secret_key));
        let cfg_disk = std::fs::read_to_string(dir.join(AI_CONFIG_FILE)).expect("read ai-config");
        assert!(!cfg_disk.contains(secret_key));
        let dpapi_disk = std::fs::read(dir.join(AI_SECRETS_FILE)).expect("read dpapi blob");
        assert!(
            !dpapi_disk
                .windows(secret_key.len())
                .any(|w| w == secret_key.as_bytes())
        );

        let cleared_provider = backend
            .ai_clear_credentials(Some("anthropic-api".to_string()))
            .await
            .expect("clear specific provider");
        assert_eq!(cleared_provider["has_credentials"], false);
        assert_eq!(cleared_provider["has_api_key"], false);
        assert_eq!(
            cleared_provider["providers_configured"],
            serde_json::json!([])
        );
        assert!(!dir.join(AI_SECRETS_FILE).exists());

        backend
            .ai_save_credentials(serde_json::json!({
                "provider": "gemini_api",
                "model": "gemini-2.5-flash",
                "api_key": "AIza-temp-key"
            }))
            .await
            .expect("save gemini key");
        let cleared_all = backend
            .ai_clear_credentials(None)
            .await
            .expect("clear all credentials");
        assert_eq!(cleared_all["has_credentials"], false);
        assert!(!dir.join(AI_SECRETS_FILE).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ui_command_bridge_roundtrips_and_cleans_up_on_timeout() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-ui-bridge-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(
            Arc::new(backend.clone()),
            "tok".to_string(),
        ));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let bg = backend.clone();
        let exec_task = tokio::spawn(async move {
            bg.ui_execute_command(serde_json::json!({
                "type": "snapshot",
                "maxElements": 40
            }))
            .await
        });

        let (request_id, action) = loop {
            match rx.recv().await.expect("ws event") {
                WsEvent::UiCommand { request_id, action } => break (request_id, action),
                _ => continue,
            }
        };
        assert_eq!(action["type"], "snapshot");
        assert_eq!(action["maxElements"], 40);

        backend
            .ui_submit_command_result(serde_json::json!({
                "request_id": request_id,
                "ok": true,
                "result": { "elements": 12 }
            }))
            .await
            .expect("submit ui command result");

        let outcome = exec_task
            .await
            .expect("join exec task")
            .expect("ui_execute_command ok");
        assert_eq!(outcome["ok"], true);
        assert_eq!(outcome["result"]["elements"], 12);
        assert!(backend.inner.pending_ui_commands.lock().is_empty());

        // Unknown / late request_id is ignored cleanly.
        backend
            .ui_submit_command_result(serde_json::json!({
                "request_id": "stale-or-unknown-id",
                "ok": true
            }))
            .await
            .expect("unknown request_id ok");

        // Timeout cleans up pending_ui_commands entry.
        let err = backend
            .ui_execute_command_with_timeout(
                serde_json::json!({ "type": "snapshot" }),
                Duration::from_millis(40),
            )
            .await
            .expect_err("must time out");
        assert!(
            err.to_string()
                .contains("timed out waiting for UI command result")
        );
        assert!(backend.inner.pending_ui_commands.lock().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_handle_rpc_exposes_copilot_and_the_four_resources() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-mcp-rpc-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let tools_resp = backend
            .mcp_handle_rpc(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list"
            }))
            .await
            .expect("mcp tools/list")
            .expect("jsonrpc response");
        let listed = tools_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(listed.len(), crate::mcp::tool_definitions().len());
        assert!(listed.iter().any(|tool| tool["name"] == "copilot_action"));

        let resources_resp = backend
            .mcp_handle_rpc(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "resources/list"
            }))
            .await
            .expect("mcp resources/list")
            .expect("jsonrpc response");
        assert_eq!(
            resources_resp["result"]["resources"]
                .as_array()
                .map(Vec::len),
            Some(4)
        );

        let notif_resp = backend
            .mcp_handle_rpc(serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }))
            .await
            .expect("mcp notification");
        assert!(notif_resp.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ai_list_ollama_models_rejects_non_loopback_urls_and_parses_local_tags() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let dir = std::env::temp_dir().join(format!(
            "rytm-app-ollama-tags-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        for bad_url in [
            "https://example.com",
            "http://192.168.1.50:11434/v1",
            "ftp://127.0.0.1:11434",
            "not-a-valid-url",
        ] {
            let err = backend
                .ai_list_ollama_models(Some(bad_url.to_string()))
                .await
                .expect_err("non-loopback or invalid URL must be rejected");
            assert!(
                matches!(err, BackendError::BadRequest(_)),
                "expected BadRequest for {bad_url}, got {err:?}"
            );
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock listener");
        let port = listener.local_addr().expect("local addr").port();

        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.expect("read request");
            let req_str = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req_str.starts_with("GET /api/tags "),
                "unexpected request: {req_str}"
            );

            let body = r#"{"models":[{"name":"llama3.2:latest"},{"name":"qwen2.5:7b"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(resp.as_bytes())
                .await
                .expect("write response");
            let _ = stream.shutdown().await;
        });

        let result = backend
            .ai_list_ollama_models(Some(format!("http://127.0.0.1:{port}/v1")))
            .await
            .expect("ollama tags list succeeds");
        server_task.await.expect("mock server task");

        assert_eq!(result["ok"], true);
        assert_eq!(result["reachable"], true);
        assert_eq!(result["base_url"], format!("http://127.0.0.1:{port}/v1"));
        assert_eq!(
            result["models"],
            serde_json::json!(["llama3.2:latest", "qwen2.5:7b"])
        );

        // Once the server is gone, probing the closed port reports reachable: false cleanly.
        let unreachable = backend
            .ai_list_ollama_models(Some(format!("http://127.0.0.1:{port}/v1")))
            .await
            .expect("unreachable ollama returns ok payload");
        assert_eq!(unreachable["ok"], true);
        assert_eq!(unreachable["reachable"], false);
        assert_eq!(unreachable["models"], serde_json::json!([]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ai_test_connection_probes_bearer_models_and_redacts_secrets() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let dir = std::env::temp_dir().join(format!(
            "rytm-app-ai-test-probe-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock listener");
        let port = listener.local_addr().expect("local addr").port();

        let secret = "sk-secret-test";
        backend
            .ai_save_credentials(serde_json::json!({
                "provider": "custom_openai_compatible",
                "model": "gpt-test",
                "base_url": format!("http://127.0.0.1:{port}/v1"),
                "api_key": secret
            }))
            .await
            .expect("save custom provider credentials");

        let server_task = tokio::spawn(async move {
            // 1st request: 200 OK with models list, asserting Authorization header.
            {
                let (mut stream, _) = listener.accept().await.expect("accept 1");
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.expect("read req 1");
                let req_str = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req_str.starts_with("GET /v1/models "),
                    "unexpected req 1: {req_str}"
                );
                assert!(
                    req_str
                        .to_ascii_lowercase()
                        .contains("authorization: bearer sk-secret-test"),
                    "missing bearer token in request: {req_str}"
                );
                let body = r#"{"data":[{"id":"gpt-test"},{"id":"gpt-other"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("write resp 1");
                let _ = stream.shutdown().await;
            }
            // 2nd request: 401 echoing the secret in error body to verify redaction.
            {
                let (mut stream, _) = listener.accept().await.expect("accept 2");
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await.expect("read req 2");
                let body = r#"{"error":{"message":"Rejected key sk-secret-test by upstream"}}"#;
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("write resp 2");
                let _ = stream.shutdown().await;
            }
        });

        let ok_res = backend
            .ai_test_connection()
            .await
            .expect("first test probe");
        assert_eq!(ok_res["ok"], true);
        assert_eq!(ok_res["provider"], "custom_openai_compatible");
        assert_eq!(ok_res["model"], "gpt-test");
        assert_eq!(ok_res["status_code"], 200);
        assert_eq!(
            ok_res["models"],
            serde_json::json!(["gpt-test", "gpt-other"])
        );
        assert!(!serde_json::to_string(&ok_res).unwrap().contains(secret));

        let err_res = backend
            .ai_test_connection()
            .await
            .expect("second test probe");
        server_task.await.expect("mock server task");

        assert_eq!(err_res["ok"], false);
        assert_eq!(err_res["status_code"], 401);
        assert_eq!(err_res["models"], serde_json::json!([]));
        let err_msg = err_res["message"].as_str().expect("error message string");
        assert!(
            !err_msg.contains(secret),
            "secret leaked in message: {err_msg}"
        );
        assert!(
            err_msg.contains("[REDACTED]"),
            "expected [REDACTED] marker in: {err_msg}"
        );
        assert!(!serde_json::to_string(&err_res).unwrap().contains(secret));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lyrics_cascade_falls_back_from_lrclib_to_lyrics_ovh_and_caches() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        async fn spawn_seq_http(routes: Vec<(u16, String)>) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind mock listener");
            let port = listener.local_addr().expect("local addr").port();
            tokio::spawn(async move {
                for (status, body) in routes {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                }
            });
            format!("http://127.0.0.1:{port}")
        }

        // 1: raw /api/get miss; 2: cleaned /api/search empty -> LRCLIB misses completely.
        let lrclib_base = spawn_seq_http(vec![(404, String::new()), (200, "[]".to_string())]).await;
        let ovh_base = spawn_seq_http(vec![(
            200,
            serde_json::json!({ "lyrics": "Stage 3 OVH lyrics line 1\nLine 2" }).to_string(),
        )])
        .await;

        let client = LyricsClient::new(reqwest::Client::new())
            .with_base_url(lrclib_base)
            .with_lyrics_ovh_base_url(ovh_base);

        let bundle =
            resolve_lyrics_cascade(&client, None, "vid-ovh-1", "Song", "Artist", 0, "en", true)
                .await;
        assert!(!bundle.synced);
        assert_eq!(bundle.source, "lyrics.ovh");
        assert_eq!(
            bundle.plain.as_deref(),
            Some("Stage 3 OVH lyrics line 1\nLine 2")
        );

        let db = LibraryDb::open_in_memory().expect("open memory db");
        db.put_cached_lyrics(&bundle).expect("cache ovh bundle");
        assert_eq!(db.get_cached_lyrics("vid-ovh-1").unwrap(), Some(bundle));

        // Nobody has lyrics: the answer is worth keeping. A source that fails leaves it open.
        let nothing = || {
            vec![
                (404, String::new()),
                (200, "[]".to_string()),
                (200, "[]".to_string()),
            ]
        };
        let ovh_nothing = || vec![(404, String::new())];
        for (lrclib, keep) in [
            (nothing(), true),
            (vec![(404, String::new()), (500, String::new())], false),
        ] {
            let client = LyricsClient::new(reqwest::Client::new())
                .with_base_url(spawn_seq_http(lrclib).await)
                .with_lyrics_ovh_base_url(spawn_seq_http(ovh_nothing()).await);
            let bundle =
                resolve_lyrics_cascade(&client, None, "quiet", "Song", "Artist", 0, "en", true)
                    .await;
            assert!(!bundle_has_lyrics(&bundle) && !bundle.instrumental);
            assert_eq!(bundle_is_cacheable(&bundle), keep, "{bundle:?}");
        }
    }

    #[tokio::test]
    async fn sign_out_invalidates_concurrent_login_reload_and_deletes_stale_dpapi_blob() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-auth-epoch-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create dir");
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("backend");
        let epoch_before_sign_out = backend.auth_epoch();

        // Simulate a stale harvested DPAPI session saved just as sign-out happens.
        let session = YouTubeAuthSession {
            cookies: vec![rytm_innertube::AuthCookie {
                name: "SAPISID".into(),
                value: "stale-sapisid".into(),
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };
        rytm_win::dpapi::save_encrypted_session(&dir, &serde_json::to_vec(&session).unwrap())
            .expect("save dpapi");

        let status = backend.auth_sign_out().await.expect("sign out");
        assert!(!status.signed_in);
        assert!(backend.auth_epoch() > epoch_before_sign_out);

        // Even if an old login file exists again, reloading under the stale epoch is rejected.
        rytm_win::dpapi::save_encrypted_session(&dir, &serde_json::to_vec(&session).unwrap())
            .expect("re-create stale dpapi");
        backend
            .reload_dpapi_session_if_epoch(Some(epoch_before_sign_out))
            .await;

        assert!(!backend.auth_status().await.unwrap().signed_in);
        assert!(
            rytm_win::dpapi::load_encrypted_session(&dir)
                .expect("read dpapi")
                .is_none(),
            "stale DPAPI blob must be deleted"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_gpui_shell_forces_synced_cinema_even_when_legacy_sync_is_disabled() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-native-cinema-flag-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create dir");
        let mgr = ConfigManager::from_dir(&dir);
        let mut cfg = mgr.load_or_default();
        cfg.video_sync_native_audio = false;
        mgr.save(&cfg).expect("save config");

        let backend = LiveBackend::new(mgr, dir.clone(), AppAxis::YouTube, true).expect("backend");
        assert!(!backend.should_use_synced_cinema_audio());
        backend.set_native_gpui_shell(true);
        assert!(backend.should_use_synced_cinema_audio());
        assert_eq!(
            *backend.inner.video_mode.read(),
            Some(CinemaVideoMode::SyncedNative)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_login_at_epoch_does_not_publish_after_sign_out() {
        let (dir, backend) = security_test_backend();
        let captured_epoch = backend.auth_epoch();
        backend.auth_sign_out().await.expect("sign out");

        let session = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".into(),
                value: "stale".into(),
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };
        backend
            .complete_webview_login_at_epoch(session, Some(captured_epoch))
            .await;

        assert!(!backend.auth_status().await.unwrap().signed_in);
        assert!(
            rytm_win::dpapi::load_encrypted_session(&dir)
                .expect("read dpapi")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn native_gpui_shell_keeps_synced_native_on_update_config_and_errors_without_muxed_fallback()
     {
        let dir = std::env::temp_dir().join(format!(
            "rytm-native-fallback-guard-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create dir");
        let mgr = ConfigManager::from_dir(&dir);
        let backend = LiveBackend::new(mgr, dir.clone(), AppAxis::YouTube, true).expect("backend");
        backend.set_native_gpui_shell(true);

        {
            let mut player = backend.inner.player.write();
            player.play_video(VideoItem {
                id: "vid123".into(),
                title: "Clip".into(),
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
            });
            *backend.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
        }

        let mut patched = backend.config_snapshot();
        patched.video_sync_native_audio = false;
        backend.update_config(patched).await.expect("update config");
        assert_eq!(
            *backend.inner.video_mode.read(),
            Some(CinemaVideoMode::SyncedNative)
        );

        let session = backend.inner.active_video_seq.load(Ordering::Acquire);
        backend.fallback_cinema_to_muxed("vid123", session);
        assert_eq!(
            *backend.inner.video_mode.read(),
            Some(CinemaVideoMode::SyncedNative)
        );
        assert!(matches!(
            backend.snapshot().await.unwrap().status,
            PlaybackStatus::Error(_)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_login_does_not_delete_newer_login_dpapi_blob() {
        let (dir, backend) = security_test_backend();
        let make_session = |val: &str| YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".into(),
                value: val.into(),
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };

        let stale_epoch = backend.auth_epoch();
        // Simulate newer login completing first (sign-out + login B, or concurrent login B).
        backend
            .complete_webview_login_at_epoch(make_session("newer-sapisid"), Some(stale_epoch))
            .await;

        // Now stale login A completes with the outdated epoch.
        backend
            .complete_webview_login_at_epoch(make_session("stale-sapisid"), Some(stale_epoch))
            .await;
        backend
            .reload_dpapi_session_if_epoch(Some(stale_epoch))
            .await;

        let active = backend
            .inner
            .auth_session
            .read()
            .clone()
            .expect("newer login must stay active");
        assert_eq!(active.cookie_value("SAPISID"), Some("newer-sapisid"));
        let persisted = rytm_win::dpapi::load_encrypted_session(&dir)
            .expect("read dpapi")
            .expect("newer login DPAPI blob must remain on disk");
        let parsed: YouTubeAuthSession = serde_json::from_slice(&persisted).unwrap();
        assert_eq!(parsed.cookie_value("SAPISID"), Some("newer-sapisid"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn native_gpui_shell_forces_native_audio_under_legacy_webview_config() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-native-audio-override-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create dir");
        let mgr = ConfigManager::from_dir(&dir);
        let mut cfg = mgr.load_or_default();
        cfg.audio_engine = "webview".into();
        mgr.save(&cfg).expect("save config");

        let backend = LiveBackend::new(mgr, dir.clone(), AppAxis::YouTube, true).expect("backend");
        assert!(!backend.should_use_native_audio());
        assert!(!backend.can_switch_audio_engine());
        backend.set_native_gpui_shell(true);
        assert!(!backend.can_switch_audio_engine());
        assert!(backend.should_use_native_audio());
        assert!(backend.should_use_synced_cinema_audio());
        assert!(backend.is_native_playback_active(AppAxis::YouTube));

        let mut next = backend.config_snapshot();
        next.audio_engine = "webview".into();
        backend.update_config(next).await.expect("update config");
        assert!(backend.should_use_native_audio());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn auth_status_is_readonly_and_expired_hydrate_preserves_newer_disk_dpapi_blob() {
        let (dir, backend) = security_test_backend();

        // 1. Reading auth_status() does not overwrite a diverged innertube Premium flag.
        backend.innertube().set_premium(true);
        let status = backend.auth_status().await.expect("auth status");
        assert!(!status.signed_in);
        assert!(backend.innertube().is_premium());
        backend.innertube().set_premium(false);

        // 2. When disk already holds a newer DPAPI blob written by --auth-window, expired
        //    startup hydration of an older session must not delete the newer blob on disk.
        let old_session = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".into(),
                value: "expired-sapisid".into(),
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };
        let fresh_session = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".into(),
                value: "fresh-subprocess-sapisid".into(),
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            }],
            auth_user: 0,
        };
        backend.apply_auth_session(Some(old_session.clone()));
        *backend.inner.account_status.write() = AccountStatus {
            signed_in: true,
            name: Some("Restoring".into()),
            auth_source: "dpapi_restoring".into(),
            ..Default::default()
        };
        let start_epoch = backend.auth_epoch();
        rytm_win::dpapi::save_encrypted_session(&dir, &serde_json::to_vec(&fresh_session).unwrap())
            .expect("save fresh dpapi blob");

        // Stale epoch must be ignored completely without clearing restoring state or disk.
        assert!(
            !backend
                .clear_expired_restored_session(start_epoch + 99, Some(&old_session))
                .await
        );
        assert!(backend.innertube().is_authenticated());

        // Real cleanup helper sees a newer blob from --auth-window on disk, clears only
        // the expired in-memory state, keeps auth_epoch unchanged, and preserves disk.
        assert!(
            !backend
                .clear_expired_restored_session(start_epoch, Some(&old_session))
                .await
        );
        assert!(!backend.innertube().is_authenticated());
        assert_eq!(backend.auth_epoch(), start_epoch);
        let persisted = rytm_win::dpapi::load_encrypted_session(&dir)
            .expect("load dpapi")
            .expect("fresh subprocess DPAPI blob must remain intact");
        let decoded: YouTubeAuthSession = serde_json::from_slice(&persisted).unwrap();
        assert_eq!(
            decoded.cookie_value("SAPISID"),
            Some("fresh-subprocess-sapisid")
        );

        // The pending subprocess reload for start_epoch still activates fresh_session.
        backend
            .reload_dpapi_session_if_epoch(Some(start_epoch))
            .await;
        assert!(backend.innertube().is_authenticated());
        assert_eq!(
            backend
                .inner
                .auth_session
                .read()
                .as_ref()
                .and_then(|s| s.cookie_value("SAPISID")),
            Some("fresh-subprocess-sapisid")
        );

        // Conversely, when disk STILL holds the expired session during dpapi_restoring,
        // the real cleanup helper deletes session.dpapi from disk and signs out in memory.
        backend.apply_auth_session(Some(old_session.clone()));
        *backend.inner.account_status.write() = AccountStatus {
            signed_in: true,
            name: Some("Restoring".into()),
            auth_source: "dpapi_restoring".into(),
            ..Default::default()
        };
        let expire_epoch = backend.auth_epoch();
        rytm_win::dpapi::save_encrypted_session(&dir, &serde_json::to_vec(&old_session).unwrap())
            .expect("save expired dpapi blob");
        assert!(
            backend
                .clear_expired_restored_session(expire_epoch, Some(&old_session))
                .await
        );
        assert!(
            rytm_win::dpapi::load_encrypted_session(&dir)
                .expect("load deleted dpapi")
                .is_none()
        );
        assert!(!backend.innertube().is_authenticated());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn play_queue_index_preserves_queue_and_advances_current_index() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-queue-jump-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let t1 = Track {
            id: "t1".into(),
            title: "One".into(),
            ..Default::default()
        };
        let t2 = Track {
            id: "t2".into(),
            title: "Two".into(),
            ..Default::default()
        };
        let t3 = Track {
            id: "t3".into(),
            title: "Three".into(),
            ..Default::default()
        };

        backend
            .enqueue(EnqueueRequest {
                tracks: vec![t1, t2, t3],
                play_now: Some(true),
                ..Default::default()
            })
            .await
            .expect("enqueue");

        let jumped = backend.play_queue_index(2).await.expect("jump to index 2");
        let ids: Vec<&str> = jumped.queue.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t1", "t2", "t3"]);
        assert_eq!(jumped.queue.current_index, Some(2));
        assert_eq!(
            jumped.current_track.as_ref().map(|t| t.id.as_str()),
            Some("t3")
        );

        let err = backend
            .play_queue_index(99)
            .await
            .expect_err("out-of-bounds index must fail");
        assert!(matches!(err, BackendError::BadRequest(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lyrics_offset_clamps_and_persists() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-lyrics-offset-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        assert_eq!(
            backend
                .get_lyrics_offset("track-1".to_string())
                .await
                .expect("default offset"),
            0
        );

        backend
            .set_lyrics_offset("track-1".to_string(), 90_000)
            .await
            .expect("set positive clamped");
        assert_eq!(
            backend
                .get_lyrics_offset("track-1".to_string())
                .await
                .expect("get positive clamped"),
            30_000
        );

        backend
            .set_lyrics_offset("track-1".to_string(), -90_000)
            .await
            .expect("set negative clamped");
        assert_eq!(
            backend
                .get_lyrics_offset("track-1".to_string())
                .await
                .expect("get negative clamped"),
            -30_000
        );

        backend
            .set_lyrics_offset("track-1".to_string(), 0)
            .await
            .expect("reset offset");
        assert_eq!(
            backend
                .get_lyrics_offset("track-1".to_string())
                .await
                .expect("get reset offset"),
            0
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resolve_lyrics_cascade_prefers_synced_ytmusic_over_lrclib() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        async fn spawn_lrclib_synced() -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind mock listener");
            let port = listener.local_addr().expect("local addr").port();
            tokio::spawn(async move {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let body = serde_json::json!({
                        "syncedLyrics": "[00:01.00] LRCLIB line",
                        "plainLyrics": "LRCLIB line"
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                }
            });
            format!("http://127.0.0.1:{port}")
        }

        let lrclib_base = spawn_lrclib_synced().await;
        let client = LyricsClient::new(reqwest::Client::new()).with_base_url(lrclib_base);

        // 1. Synced YTM lyrics win immediately without falling back to LRCLIB.
        let synced_yt = LyricsBundle {
            track_id: "yt-1".into(),
            synced: true,
            instrumental: false,
            source: "ytmusic:synced".into(),
            lines: vec![rytm_core::LyricLine {
                time_ms: 1000,
                end_ms: Some(3000),
                text: "YTM synced line".into(),
                translation: None,
                words: Vec::new(),
                vocal_curve_ms: Vec::new(),
            }],
            plain: Some("YTM synced line".into()),
        };
        let bundle = resolve_lyrics_cascade_with(
            &client,
            true,
            || async { Ok(Some(synced_yt)) },
            || async { Err("unused".to_string()) },
            "yt-1",
            "Song",
            "Artist",
            180_000,
            true,
        )
        .await;
        assert!(bundle.synced);
        assert_eq!(bundle.source, "ytmusic:synced");
        assert_eq!(bundle.lines.len(), 1);
        assert_eq!(bundle.lines[0].text, "YTM synced line");

        // 2. Plain YTM lyrics do NOT block LRCLIB synced lyrics.
        let plain_yt = LyricsBundle {
            track_id: "yt-2".into(),
            synced: false,
            instrumental: false,
            source: "ytmusic".into(),
            lines: Vec::new(),
            plain: Some("YTM plain line".into()),
        };
        let bundle = resolve_lyrics_cascade_with(
            &client,
            true,
            || async { Ok(Some(plain_yt)) },
            || async { Err("unused".to_string()) },
            "yt-2",
            "Song",
            "Artist",
            180_000,
            true,
        )
        .await;
        assert!(bundle.synced);
        assert!(
            bundle.source.starts_with("lrclib"),
            "unexpected source: {}",
            bundle.source
        );
    }

    #[tokio::test]
    async fn chord_cache_isolates_legacy_rows_and_requeues_changed_sources() {
        let (dir, backend) = security_test_backend();
        backend.inner.config.write().sheetsage.enabled = true;
        let db = &backend.inner.db;
        let json = serde_json::to_string(&rytm_core::TrackChordChart::default()).unwrap();
        db.upsert_chord_chart("a", CHORD_CHART_VERSION, &json)
            .unwrap();
        db.upsert_chord_chart(
            &LiveBackend::chord_cache_key("b"),
            CHORD_CHART_VERSION,
            &json,
        )
        .unwrap();
        let request = ChordChartRequest::Active;
        assert!(backend.ensure_chord_chart("a", request, false).is_none());
        assert!(backend.ensure_chord_chart("c", request, false).is_none());
        assert!(
            backend
                .ensure_chord_chart("b", request, false)
                .unwrap()
                .chart
                .is_some()
        );
        {
            let mut queue = backend.inner.chord_charts.lock();
            queue.worker_running = true;
        }
        backend.ensure_chord_chart("a", request, true);
        {
            let mut queue = backend.inner.chord_charts.lock();
            assert_eq!(queue.reserve_next(Some("a")).unwrap().0, "a");
        }
        let result = backend.run_chord_job("a", "b").await;
        assert!(matches!(result, Ok(Some(_))));
        backend.finish_chord_job("a", "b", result);
        {
            let queue = backend.inner.chord_charts.lock();
            assert!(queue.reserved.is_none());
            assert_eq!(queue.pending.len(), 1);
            assert_eq!(queue.pending[0].0, "a");
            assert_eq!(queue.jobs["a"].stage, ChordChartJobStage::Queued);
            assert!(queue.jobs["a"].chart.is_none());
        }
        assert_eq!(db.get_chord_chart("a").unwrap().unwrap().1, json);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn chord_selection_during_final_health_check_preempts_before_post() {
        check_chord_health_race(HealthChange::Selection).await;
    }

    enum HealthChange {
        Selection,
        Endpoint,
        Threads,
        AutoStart,
        Stop,
    }

    #[tokio::test]
    async fn chord_reconfiguration_during_final_health_check_blocks_stale_requests() {
        for change in [
            HealthChange::Endpoint,
            HealthChange::Threads,
            HealthChange::AutoStart,
            HealthChange::Stop,
        ] {
            check_chord_health_race(change).await;
        }
    }

    async fn check_chord_health_race(change: HealthChange) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let checks = Arc::new(AtomicUsize::new(0));
        let observed = checks.clone();
        let fail_health = matches!(change, HealthChange::AutoStart | HealthChange::Stop);
        let checking = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let started = checking.clone();
        let release = resume.clone();
        let (sent, mut posts) = tokio::sync::mpsc::unbounded_channel();
        let router = axum::Router::new()
            .route(
                "/health",
                axum::routing::get(move || async move {
                    if checks.fetch_add(1, Ordering::AcqRel) == 1 {
                        started.notify_one();
                        release.notified().await;
                        return axum::Json(serde_json::json!({"ok": !fail_health}));
                    }
                    axum::Json(serde_json::json!({"ok": true}))
                }),
            )
            .route(
                "/v1/transcribe",
                axum::routing::post(move |body: axum::body::Bytes| async move {
                    sent.send(body).unwrap();
                    axum::Json(serde_json::json!({"chart": {"version": 1, "duration_ms": 1}}))
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let (dir, backend) = security_test_backend();
        {
            let mut config = backend.inner.config.write();
            config.sheetsage.enabled = true;
            config.sheetsage.endpoint = endpoint;
            config.sheetsage.auto_start = fail_health;
        }
        for id in ["old", "new"] {
            backend
                .store_cached_audio(id.into(), "audio/mp4".into(), id.as_bytes().to_vec())
                .await
                .unwrap();
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            backend.inner.player.write().snapshot.current_track = Some(fallback_track("old"));
            backend.ensure_chord_chart("old", ChordChartRequest::Active, true);
            checking.notified().await;
            assert_eq!(
                backend.inner.chord_charts.lock().jobs["old"].stage,
                ChordChartJobStage::StartingEngine
            );
            if !matches!(change, HealthChange::Selection) {
                let original = backend.inner.config.read().sheetsage.clone();
                match change {
                    HealthChange::Endpoint => {
                        backend.inner.config.write().sheetsage.endpoint.clear()
                    }
                    HealthChange::Threads => backend.inner.config.write().sheetsage.threads ^= 1,
                    HealthChange::AutoStart => {
                        backend.inner.config.write().sheetsage.auto_start = false
                    }
                    HealthChange::Stop => backend.inner.sheetsage.shutdown(),
                    HealthChange::Selection => unreachable!(),
                }
                resume.notify_one();
                while backend.inner.chord_charts.lock().worker_running {
                    tokio::task::yield_now().await;
                }
                assert_eq!(observed.load(Ordering::Acquire), 2);
                assert!(posts.try_recv().is_err());
                backend.inner.config.write().sheetsage = original;
            }
            backend.inner.player.write().snapshot.current_track = Some(fallback_track("new"));
            backend.ensure_chord_chart("new", ChordChartRequest::Active, true);
            resume.notify_one();
            assert_eq!(&posts.recv().await.unwrap()[..], b"new");
            while backend.inner.chord_charts.lock().worker_running {
                tokio::task::yield_now().await;
            }
            assert!(posts.try_recv().is_err());
            assert!(backend.cached_chord_chart("old").is_none());
            assert!(backend.cached_chord_chart("new").is_some());
        })
        .await
        .unwrap();
        server.abort();
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn chord_chart_worker_transcribes_cached_audio_once_and_persists_result() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicU64::new(0));
        let counter = requests.clone();
        let router = axum::Router::new()
            .route(
                "/health",
                axum::routing::get(|| async {
                    axum::Json(
                        serde_json::json!({"ok": true, "model": "SheetSage2", "device": "cpu"}),
                    )
                }),
            )
            .route(
                "/v1/transcribe",
                axum::routing::post(move |body: axum::body::Bytes| async move {
                    assert_eq!(&body[..], b"cached audio");
                    counter.fetch_add(1, Ordering::AcqRel);
                    axum::Json(serde_json::json!({"chart": {
                        "version": 1, "duration_ms": 3200, "bpm": 75, "key_label": "A:major",
                        "chords": [{"start_ms": 0, "end_ms": 3200, "label": "A:maj"}]
                    }}))
                }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let (dir, backend) = security_test_backend();
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test-token"));
        backend.attach_server_state(&state);
        let mut events = state.ws.subscribe();
        {
            let mut config = backend.inner.config.write();
            config.sheetsage.enabled = true;
            config.sheetsage.endpoint = endpoint;
            config.sheetsage.auto_start = false;
        }
        let id = "chart-fixture";
        backend.inner.player.write().snapshot.current_track = Some(fallback_track(id));
        backend
            .store_cached_audio(id.into(), "audio/mp4".into(), b"cached audio".to_vec())
            .await
            .unwrap();
        let requested = backend
            .track_chord_chart(id.into(), true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(requested.stage, ChordChartJobStage::Queued);
        assert!(
            backend
                .track_chord_chart(id.into(), true)
                .await
                .unwrap()
                .is_some()
        );
        let stages = tokio::time::timeout(Duration::from_secs(5), async {
            let mut stages = Vec::new();
            while let Ok(event) = events.recv().await {
                if let WsEvent::ChordChartUpdated(update) = event {
                    stages.push(update.stage);
                    if matches!(
                        update.stage,
                        ChordChartJobStage::Ready | ChordChartJobStage::Failed
                    ) {
                        break;
                    }
                }
            }
            stages
        })
        .await
        .unwrap();
        assert_eq!(
            stages,
            [
                ChordChartJobStage::Queued,
                ChordChartJobStage::StartingEngine,
                ChordChartJobStage::Transcribing,
                ChordChartJobStage::Ready,
            ]
        );
        server.abort();
        let cached = backend
            .track_chord_chart(id.into(), false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cached.chart.unwrap().key_label.as_deref(), Some("A major"));
        assert_eq!(requests.load(Ordering::Acquire), 1);
        drop(state);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn instrumental_lrclib_preserves_exact_ytmusic_plain_lyrics() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new().route(
            "/api/get",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "trackName": "Peace Piece", "artistName": "Bill Evans", "duration": 401,
                    "instrumental": true, "syncedLyrics": "[00:01.00]wrong", "plainLyrics": "wrong",
                }))
            }),
        );
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let client =
            LyricsClient::new(reqwest::Client::new()).with_base_url(format!("http://{address}"));
        let plain = LyricsBundle {
            plain: Some("exact YTM lyrics".into()),
            ..LyricsBundle::empty("track", "ytmusic")
        };
        let bundle = resolve_lyrics_cascade_with(
            &client,
            true,
            || async { Ok(Some(plain)) },
            || async { panic!("captions requested") },
            "track",
            "Peace Piece",
            "Bill Evans",
            401_000,
            true,
        )
        .await;
        server.abort();
        assert!(!bundle.instrumental);
        assert_eq!(bundle.source, "ytmusic");
        assert_eq!(bundle.plain.as_deref(), Some("exact YTM lyrics"));
    }

    #[test]
    fn preferred_lyrics_caption_langs_matches_script_and_locale() {
        assert_eq!(
            preferred_lyrics_caption_langs("KEY TERUYA2 〜キテルヤツ〜", "KEY TO LIT", "ja"),
            vec!["ja"]
        );
        assert_eq!(
            preferred_lyrics_caption_langs("Tonight", "Timecop1983", "ja"),
            vec!["en", "ja"]
        );
        assert_eq!(
            preferred_lyrics_caption_langs("봄날", "BTS", "ja"),
            vec!["ko"]
        );
    }

    #[tokio::test]
    async fn lyrics_cache_reuses_only_trusted_v5_matches_until_v6_is_written() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-lyrics-cache-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let track_id = "local:cache-version-test".to_string();
        let stale_unversioned = LyricsBundle {
            track_id: track_id.clone(),
            synced: false,
            instrumental: false,
            source: "lrclib".into(),
            lines: Vec::new(),
            plain: Some("stale pre-v2".into()),
        };
        backend
            .inner
            .db
            .put_cached_lyrics(&stale_unversioned)
            .expect("seed unversioned cache");

        let stale_v2 = LyricsBundle {
            track_id: format!("v2:{track_id}"),
            synced: false,
            instrumental: false,
            source: "lrclib".into(),
            lines: Vec::new(),
            plain: Some("stale v2".into()),
        };
        backend
            .inner
            .db
            .put_cached_lyrics(&stale_v2)
            .expect("seed v2 cache");

        let stale_v3 = LyricsBundle {
            track_id: format!("v3:{track_id}"),
            synced: false,
            instrumental: false,
            source: "youtube:captions".into(),
            lines: Vec::new(),
            plain: Some("stale v3".into()),
        };
        backend
            .inner
            .db
            .put_cached_lyrics(&stale_v3)
            .expect("seed v3 cache");

        let mut previous = LyricsBundle {
            track_id: format!("v5:{track_id}"),
            source: "lrclib:search".into(),
            ..stale_unversioned
        };
        backend.inner.db.put_cached_lyrics(&previous).unwrap();
        let bypassed = backend
            .lyrics(track_id.clone(), None, None, None)
            .await
            .expect("lyrics call");
        assert_eq!(bypassed.track_id, track_id);
        assert_eq!(bypassed.plain, None);

        previous.source = "lyrics.ovh".into();
        backend.inner.db.put_cached_lyrics(&previous).unwrap();
        assert!(backend.cached_lyrics(&track_id).is_none());
        previous.source = "ytmusic:synced".into();
        previous.plain = Some("video lyrics".into());
        backend.inner.db.put_cached_lyrics(&previous).unwrap();
        let cached = backend.cached_lyrics(&track_id).unwrap();
        assert_eq!(cached.track_id, track_id);
        assert_eq!(cached.plain.as_deref(), Some("video lyrics"));

        backend
            .inner
            .db
            .put_cached_lyrics(&LyricsBundle::instrumental(
                &previous.track_id,
                "user:instrumental",
            ))
            .unwrap();
        let manual = backend.cached_lyrics(&track_id).unwrap();
        assert!(manual.instrumental);
        assert_eq!(manual.track_id, track_id);

        let fresh = LyricsBundle {
            track_id: format!("v6:{track_id}"),
            synced: false,
            instrumental: false,
            source: "lrclib".into(),
            lines: Vec::new(),
            plain: Some("fresh v6".into()),
        };
        backend
            .inner
            .db
            .put_cached_lyrics(&fresh)
            .expect("seed v6 cache");

        let hit = backend
            .lyrics(track_id.clone(), None, None, None)
            .await
            .expect("lyrics v6 cache hit");
        assert_eq!(hit.track_id, track_id);
        assert_eq!(hit.plain.as_deref(), Some("fresh v6"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn h1_set_ab_loop_bumps_gapless_generation_and_avoids_lock_inversion() {
        let (dir, backend) = security_test_backend();
        let gen0 = backend.inner.gapless_generation.load(Ordering::Acquire);

        let snap = backend
            .set_ab_loop(Some(1_000), Some(5_000), false)
            .await
            .expect("set ab loop");
        assert_eq!(snap.ab_loop, Some((1_000, 5_000)));
        let gen1 = backend.inner.gapless_generation.load(Ordering::Acquire);
        assert!(gen1 > gen0);

        // Stale pre-mutation generation must not reserve or install standby audio.
        {
            let mut state = backend.inner.gapless_state.lock();
            assert!(state.try_reserve("next-track", gen0, Instant::now()));
        }
        assert_ne!(
            backend.inner.gapless_generation.load(Ordering::Acquire),
            gen0
        );

        let snap = backend
            .set_ab_loop(None, None, true)
            .await
            .expect("clear ab loop");
        assert_eq!(snap.ab_loop, None);
        assert!(backend.inner.gapless_generation.load(Ordering::Acquire) > gen1);

        // Verify no deadlock when gapless_state is held across a concurrent set_ab_loop.
        let b_clone = backend.clone();
        let held = std::sync::Arc::new(std::sync::Barrier::new(2));
        let held2 = held.clone();
        let handle = std::thread::spawn(move || {
            let _guard = b_clone.inner.gapless_state.lock();
            held2.wait();
            std::thread::sleep(Duration::from_millis(20));
        });
        held.wait();
        let _ = backend
            .set_ab_loop(Some(2_000), Some(6_000), false)
            .await
            .expect("set ab loop while gapless_state contended");
        handle.join().expect("thread join");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn h2_stale_video_ended_does_not_deadlock_with_concurrent_writer() {
        let (dir, backend) = security_test_backend();
        {
            let mut player = backend.inner.player.write();
            player.snapshot.axis = AppAxis::YouTube;
            player.snapshot.current_video = Some(fallback_video("active-video"));
        }

        let snap = tokio::time::timeout(
            Duration::from_secs(2),
            backend.video_ended("stale-video".to_string(), 0),
        )
        .await
        .expect("video_ended must not deadlock")
        .expect("video_ended ok");
        assert_eq!(
            snap.current_video.as_ref().map(|v| v.id.as_str()),
            Some("active-video")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn h5_seek_uses_effective_position_and_sponsor_skip_respects_ab_loop() {
        let (dir, backend) = security_test_backend();
        {
            let mut player = backend.inner.player.write();
            let mut track = fallback_track("seek-track");
            track.duration_ms = 100_000;
            player.play_track(track);
            player.set_ab_loop(Some((10_000, 30_000)));
        }

        // Seeking beyond duration/loop wraps into [a, b) via seek_effective.
        let snap = backend.seek(150_000).await.expect("seek");
        assert!(snap.position_ms >= 10_000 && snap.position_ms < 30_000);

        // At most one automatic seek per tick and SponsorBlock cannot escape [a, b).
        assert!(!sponsor_skip_allowed(
            true,
            12_000,
            18_000,
            Some((10_000, 30_000))
        ));
        assert!(!sponsor_skip_allowed(
            false,
            25_000,
            35_000,
            Some((10_000, 30_000))
        ));
        assert!(sponsor_skip_allowed(
            false,
            12_000,
            18_000,
            Some((10_000, 30_000))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn m5_m7_l5_snapshot_neighbors_playback_rate_and_spectrum() {
        let (dir, backend) = security_test_backend();
        assert!(backend.broadcasts_spectrum());

        {
            let mut player = backend.inner.player.write();
            player.enqueue(fallback_track("t1"));
            player.enqueue(fallback_track("t2"));
            player.enqueue(fallback_track("t3"));
            player.jump_to_index(1);
        }

        let snap = backend.current_snapshot();
        assert_eq!(snap.prev_queue_index, Some(0));
        assert_eq!(snap.next_queue_index, Some(2));
        assert_eq!(snap.prev_track_id.as_deref(), Some("t1"));
        assert_eq!(snap.next_track_id.as_deref(), Some("t3"));

        let snap = backend
            .set_volume(None, None, Some(10.0))
            .await
            .expect("clamp high rate");
        assert_eq!(snap.playback_rate, rytm_core::state::PLAYBACK_RATE_MAX);
        let snap = backend
            .set_volume(None, None, Some(f32::NAN))
            .await
            .expect("sanitize nan rate");
        assert_eq!(snap.playback_rate, 1.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn m9_failed_gapless_prep_clears_in_flight_and_retries_after_backoff() {
        let mut state = GaplessState::default();
        let t0 = Instant::now();

        assert!(state.try_reserve("track-a", 1, t0));
        assert!(!state.try_reserve("track-a", 1, t0));
        state.record_failure("track-a".to_string(), 1, t0);
        assert!(state.installed_id.is_none());
        assert!(state.in_flight.is_none());

        // Suppressed during cooldown.
        assert!(!state.try_reserve("track-a", 1, t0 + Duration::from_secs(1)));
        // Allowed after backoff.
        let t1 = t0 + Duration::from_secs(GAPLESS_BACKOFF_BASE_SECS + 1);
        assert!(state.try_reserve("track-a", 1, t1));
        state.record_failure("track-a".to_string(), 1, t1);

        let t2 = t1 + Duration::from_secs(GAPLESS_BACKOFF_BASE_SECS * 2 + 1);
        assert!(state.try_reserve("track-a", 1, t2));
        state.record_failure("track-a".to_string(), 1, t2);

        // Exhausted after GAPLESS_MAX_ATTEMPTS on generation 1.
        let t3 = t2 + Duration::from_secs(120);
        assert!(!state.try_reserve("track-a", 1, t3));

        // New generation resets failure budget.
        state.reset();
        assert!(state.try_reserve("track-a", 2, t3));
        state.mark_installed("track-a".to_string(), 2);
        assert_eq!(state.installed_id.as_deref(), Some("track-a"));
        assert!(state.in_flight.is_none());

        // End-to-end missing local file failure does not permanently mark prepared.
        let (dir, backend) = security_test_backend();
        {
            let mut player = backend.inner.player.write();
            let mut t1 = fallback_track("cur");
            t1.duration_ms = 100_000;
            let mut t2 = fallback_track("missing-local");
            t2.source = MediaSource::Local;
            t2.local_path = Some(
                dir.join("does-not-exist.flac")
                    .to_string_lossy()
                    .into_owned(),
            );
            player.enqueue(t1);
            player.enqueue(t2);
            player.jump_to_index(0);
        }
        backend.maybe_prepare_gapless_next(80_000, 100_000);
        tokio::time::sleep(Duration::from_millis(50)).await;
        {
            let guard = backend.inner.gapless_state.lock();
            assert!(guard.installed_id.is_none());
            assert!(guard.in_flight.is_none());
            assert_eq!(
                guard
                    .failures
                    .get(&("missing-local".to_string(), 0))
                    .map(|f| f.attempts),
                Some(1)
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_h1_invalidate_gapless_standby_serializes_with_gapless_state() {
        let (dir, backend) = security_test_backend();
        let gen0 = backend.inner.gapless_generation.load(Ordering::Acquire);

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let b2 = barrier.clone();
        let bg = backend.clone();
        let handle = std::thread::spawn(move || {
            let mut guard = bg.inner.gapless_state.lock();
            b2.wait();
            std::thread::sleep(Duration::from_millis(30));
            guard.mark_installed("stale-next".to_string(), gen0);
        });

        barrier.wait();
        backend.invalidate_gapless_standby();
        handle.join().expect("thread join");

        assert!(backend.inner.gapless_generation.load(Ordering::Acquire) > gen0);
        let guard = backend.inner.gapless_state.lock();
        assert!(guard.installed_id.is_none());
        assert!(guard.in_flight.is_none());
        assert!(!backend.inner.audio.standby_health().present);

        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_h5_l1_sponsor_skip_normalizes_and_revalidates_ab_loop() {
        let (dir, backend) = security_test_backend();
        assert!(!sponsor_skip_allowed(false, u64::MAX, u64::MAX, None));
        assert!(!sponsor_skip_allowed(false, u64::MAX - 100, u64::MAX, None));

        {
            let mut player = backend.inner.player.write();
            let mut track = fallback_track("sb-track");
            track.duration_ms = 20_000;
            player.play_track(track);
            player.set_ab_loop(Some((10_000, 15_000)));
        }
        {
            let mut sponsors = backend.inner.active_sponsors.write();
            sponsors.media_id = "sb-track".to_string();
            sponsors.segments = vec![SponsorSegment {
                uuid: "seg-1".to_string(),
                category: "sponsor".to_string(),
                start_ms: 10_000,
                end_ms: 30_000,
                action_type: "skip".to_string(),
            }];
        }

        // Concurrent A-B loop edit: caller observed None, but live loop is [10_000, 15_000).
        assert!(!backend.maybe_apply_sponsor_skip("sb-track", 11_000, None));
        assert!(
            backend
                .inner
                .active_sponsors
                .read()
                .skipped_uuids
                .is_empty()
        );

        // Clear A-B loop; target_ms=30_000 past duration_ms=20_000 normalizes via seek_effective.
        {
            let mut player = backend.inner.player.write();
            player.set_ab_loop(None);
        }
        {
            let mut guard = backend.inner.gapless_state.lock();
            guard.installed_id = Some("next-track".to_string());
        }
        assert!(backend.maybe_apply_sponsor_skip("sb-track", 11_000, None));
        let snap = backend.current_snapshot();
        assert_eq!(snap.position_ms, 20_000);
        assert!(backend.inner.gapless_state.lock().installed_id.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_m6_local_track_without_path_returns_bad_request() {
        let (dir, backend) = security_test_backend();
        let mut track = fallback_track("local-missing-path");
        track.source = MediaSource::Local;
        track.local_path = None;

        let err = backend
            .play(PlayRequest {
                track: Some(track),
                ..Default::default()
            })
            .await
            .expect_err("local track without path must fail with BadRequest");
        assert!(
            matches!(err, BackendError::BadRequest(ref msg) if msg.contains("missing its file path")),
            "unexpected error: {err:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_m9_failed_standby_health_clears_installed_id_and_backs_off() {
        let (dir, backend) = security_test_backend();
        let corrupt_file = dir.join("corrupt-standby.flac");
        std::fs::write(&corrupt_file, b"not-a-valid-flac").expect("write corrupt flac");
        {
            let mut player = backend.inner.player.write();
            let mut t1 = fallback_track("cur");
            t1.duration_ms = 100_000;
            let mut t2 = fallback_track("bad-standby");
            t2.source = MediaSource::Local;
            t2.local_path = Some(corrupt_file.to_string_lossy().into_owned());
            player.enqueue(t1);
            player.enqueue(t2);
            player.jump_to_index(0);
        }

        backend
            .inner
            .audio
            .prepare_next_with_id(
                AudioInput::File(corrupt_file),
                100_000,
                "Local · FLAC".to_string(),
                None,
                Some("bad-standby".to_string()),
            )
            .expect("prepare_next_with_id");

        // The decoder tries every installed ffmpeg first, which takes seconds on a busy machine.
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !backend.inner.audio.standby_health().failed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(backend.inner.audio.standby_health().failed);

        {
            let mut guard = backend.inner.gapless_state.lock();
            guard.installed_id = Some("bad-standby".to_string());
        }

        backend.maybe_prepare_gapless_next(80_000, 100_000);

        let guard = backend.inner.gapless_state.lock();
        assert!(guard.installed_id.is_none());
        assert!(guard.in_flight.is_none());
        assert_eq!(
            guard
                .failures
                .get(&("bad-standby".to_string(), 0))
                .map(|f| f.attempts),
            Some(1)
        );
        assert!(!backend.inner.audio.standby_health().present);

        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_l2_update_config_sanitizes_nan_floats() {
        let (dir, backend) = security_test_backend();
        let mut cfg = backend.get_config().await.expect("get_config");
        cfg.custom_theme.wallpaper_alpha = f32::NAN;
        cfg.custom_theme.surface_alpha = f32::INFINITY;
        cfg.eq.crossfade_secs = f32::NAN;
        cfg.eq.bass_boost = f32::NEG_INFINITY;
        cfg.eq.bands_db[0] = f32::NAN;

        let updated = backend.update_config(cfg).await.expect("update_config");
        assert!(updated.custom_theme.wallpaper_alpha.is_finite());
        assert!(updated.custom_theme.surface_alpha.is_finite());
        assert!(updated.eq.crossfade_secs.is_finite());
        assert!(updated.eq.bass_boost.is_finite());
        assert!(updated.eq.bands_db[0].is_finite());

        let live = backend.inner.config.read().clone();
        assert!(live.custom_theme.wallpaper_alpha.is_finite());
        assert!(live.custom_theme.surface_alpha.is_finite());
        assert!(live.eq.crossfade_secs.is_finite());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round2_m9_standby_decode_failures_exhaust_retry_budget() {
        let mut state = GaplessState::default();
        let gen0 = 1;
        let mut now = Instant::now();

        for attempt in 1..=GAPLESS_MAX_ATTEMPTS {
            assert!(
                state.try_reserve("bad-track", gen0, now),
                "attempt {attempt} should reserve"
            );
            state.mark_installed("bad-track".to_string(), gen0);
            state.installed_id = None;
            state.record_failure("bad-track".to_string(), gen0, now);
            assert_eq!(
                state
                    .failures
                    .get(&("bad-track".to_string(), gen0))
                    .map(|f| f.attempts),
                Some(attempt)
            );
            now += Duration::from_secs(600);
        }

        assert!(!state.try_reserve("bad-track", gen0, now));
    }

    #[tokio::test]
    async fn round2_h5_sponsor_skip_aborts_on_media_mismatch_or_play_gen_change() {
        let (dir, backend) = security_test_backend();
        let wav_path = dir.join("other-track.wav");
        {
            let num_frames: u32 = 48_000;
            let data_bytes: u32 = num_frames * 2 * 2;
            let mut wav = Vec::with_capacity(44 + data_bytes as usize);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&2u16.to_le_bytes());
            wav.extend_from_slice(&48_000u32.to_le_bytes());
            wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
            wav.extend_from_slice(&4u16.to_le_bytes());
            wav.extend_from_slice(&16u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&data_bytes.to_le_bytes());
            wav.resize(44 + data_bytes as usize, 0);
            std::fs::write(&wav_path, wav).expect("write wav");
        }

        {
            let mut player = backend.inner.player.write();
            let mut track = fallback_track("sb-track");
            track.duration_ms = 20_000;
            player.play_track(track);
            player.set_position(11_000);
        }
        {
            let mut sponsors = backend.inner.active_sponsors.write();
            sponsors.media_id = "sb-track".to_string();
            sponsors.segments = vec![SponsorSegment {
                uuid: "seg-1".to_string(),
                category: "sponsor".to_string(),
                start_ms: 10_000,
                end_ms: 30_000,
                action_type: "skip".to_string(),
            }];
        }

        // Audio engine has switched to "other-track" with an active standby tap.
        backend
            .inner
            .audio
            .play_source(AudioInput::File(wav_path.clone()), 1_000, String::new())
            .expect("play_source");
        backend
            .inner
            .audio
            .set_active_media_id(Some("other-track".to_string()));
        backend
            .inner
            .audio
            .prepare_next_with_id(
                AudioInput::File(wav_path.clone()),
                1_000,
                String::new(),
                None,
                Some("track-c".to_string()),
            )
            .expect("prepare_next_with_id");

        assert!(!backend.maybe_apply_sponsor_skip("sb-track", 11_000, None));
        assert_eq!(backend.inner.player.read().snapshot.position_ms, 11_000);
        assert!(
            backend
                .inner
                .active_sponsors
                .read()
                .skipped_uuids
                .is_empty()
        );
        assert!(backend.inner.audio.standby_health().present);

        // Even when audio engine matches "sb-track", bumping play_generation must abort cleanly.
        backend
            .inner
            .audio
            .set_active_media_id(Some("sb-track".to_string()));
        let stale_play_gen = backend.inner.play_generation.load(Ordering::Acquire);
        backend.inner.play_generation.fetch_add(1, Ordering::AcqRel);
        assert!(!backend.maybe_apply_sponsor_skip_with_play_gen(
            "sb-track",
            11_000,
            None,
            stale_play_gen
        ));
        assert_eq!(backend.inner.player.read().snapshot.position_ms, 11_000);
        assert!(
            backend
                .inner
                .active_sponsors
                .read()
                .skipped_uuids
                .is_empty()
        );
        assert!(backend.inner.audio.standby_health().present);

        backend.inner.audio.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_h1_stale_gapless_generation_cannot_reserve_in_flight() {
        let (dir, backend) = security_test_backend();
        {
            let mut player = backend.inner.player.write();
            let mut t1 = fallback_track("cur");
            t1.duration_ms = 100_000;
            let t2 = fallback_track("next-track");
            player.enqueue(t1);
            player.enqueue(t2);
            player.jump_to_index(0);
        }

        // Case 1: gapless_generation bumped while main thread holds gapless_state.lock().
        let guard = backend.inner.gapless_state.lock();
        let play_gen = backend.inner.play_generation.load(Ordering::Acquire);
        let gapless_gen = backend.inner.gapless_generation.load(Ordering::Acquire);
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let barrier_w = barrier.clone();
        let bg = backend.clone();
        let handle = std::thread::spawn(move || {
            barrier_w.wait();
            bg.try_reserve_gapless_next("next-track", play_gen, gapless_gen, Instant::now())
        });

        barrier.wait();
        backend
            .inner
            .gapless_generation
            .fetch_add(1, Ordering::AcqRel);
        drop(guard);
        assert!(!handle.join().expect("thread join"));
        assert!(backend.inner.gapless_state.lock().in_flight.is_none());

        // Case 2: play_generation bumped while main thread holds gapless_state.lock().
        let guard2 = backend.inner.gapless_state.lock();
        let play_gen2 = backend.inner.play_generation.load(Ordering::Acquire);
        let gapless_gen2 = backend.inner.gapless_generation.load(Ordering::Acquire);
        let barrier2 = Arc::new(std::sync::Barrier::new(2));
        let barrier2_w = barrier2.clone();
        let bg2 = backend.clone();
        let handle2 = std::thread::spawn(move || {
            barrier2_w.wait();
            bg2.try_reserve_gapless_next("next-track", play_gen2, gapless_gen2, Instant::now())
        });

        barrier2.wait();
        backend.inner.play_generation.fetch_add(1, Ordering::AcqRel);
        drop(guard2);
        assert!(!handle2.join().expect("thread join"));
        assert!(backend.inner.gapless_state.lock().in_flight.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn round2_m6_pathless_local_track_fails_in_browser_mode_and_skips_gapless() {
        let dir = std::env::temp_dir().join(format!("rytm-m6-test-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct browser backend");
        assert!(!backend.should_use_native_audio());

        let mut track = fallback_track("local-no-path");
        track.source = MediaSource::Local;
        track.local_path = None;
        let mut t1 = fallback_track("cur");
        t1.duration_ms = 100_000;
        {
            let mut player = backend.inner.player.write();
            player.enqueue(t1);
            player.enqueue(track.clone());
            player.jump_to_index(0);
        }

        // Gapless prep must skip pathless local tracks without reserving or recording failure.
        backend.maybe_prepare_gapless_next(80_000, 100_000);
        {
            let state = backend.inner.gapless_state.lock();
            assert!(state.in_flight.is_none());
            assert!(state.failures.is_empty());
        }

        // Browser mode playback must fail cleanly rather than marking Playing/"Browser Stream".
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
        backend.attach_server_state(&state);
        let mut events = state.ws.subscribe();
        {
            let mut player = backend.inner.player.write();
            player.play_track(track.clone());
        }
        let title = track.title.clone();
        backend.start_now(track, 0).await;
        let snap = backend.current_snapshot();
        assert_ne!(snap.codec_info, "Browser Stream");
        assert!(
            matches!(
                snap.status,
                PlaybackStatus::Stopped | PlaybackStatus::Error(_)
            ),
            "unexpected status: {:?}",
            snap.status
        );
        let mut told = false;
        while let Ok(ev) = events.try_recv() {
            told |= matches!(ev, WsEvent::Toast { message, .. } if message.contains(&title));
        }
        assert!(told, "the listener hears which file is missing");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ranged_cache_validation_rejects_mismatched_and_200_followup_responses() {
        use reqwest::StatusCode;
        // Valid 206 partial chunk for offset 0..1023 of 2048.
        assert_eq!(
            super::validate_ranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                0,
                2048,
                Some("bytes 0-1023/2048")
            ),
            Some(Some(1024))
        );
        // Offset > 0 receiving 200 OK must be rejected (prevents appending full body after prefix).
        assert_eq!(
            super::validate_ranged_cache_response(StatusCode::OK, 1024, 2048, None),
            None
        );
        // Offset mismatch or total mismatch in Content-Range must be rejected.
        assert_eq!(
            super::validate_ranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                1024,
                2048,
                Some("bytes 0-1023/2048")
            ),
            None
        );
        assert_eq!(
            super::validate_ranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                1024,
                2048,
                Some("bytes 1024-2047/9999")
            ),
            None
        );
    }

    #[test]
    fn unranged_cache_validation_rejects_partial_206_and_204() {
        use reqwest::StatusCode;
        assert_eq!(
            super::validate_unranged_cache_response(StatusCode::OK, None),
            Some(None)
        );
        assert_eq!(
            super::validate_unranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                Some("bytes 0-199/200")
            ),
            Some(Some(200))
        );
        assert_eq!(
            super::validate_unranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                Some("bytes 0-99/200")
            ),
            None
        );
        assert_eq!(
            super::validate_unranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                Some("bytes 10-199/200")
            ),
            None
        );
        assert_eq!(
            super::validate_unranged_cache_response(
                StatusCode::PARTIAL_CONTENT,
                Some("bytes 0-199/*")
            ),
            None
        );
        assert_eq!(
            super::validate_unranged_cache_response(StatusCode::PARTIAL_CONTENT, None),
            None
        );
        assert_eq!(
            super::validate_unranged_cache_response(StatusCode::NO_CONTENT, None),
            None
        );
    }

    pub(super) fn write_vocal_sine_wav(path: &Path, duration_secs: f32) {
        let sr = 48_000u32;
        let frames = (duration_secs * sr as f32) as usize;
        let data_bytes = (frames * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let ms = (i as u64 * 1_000) / u64::from(sr);
            let vocal_active = (200..950).contains(&ms) || (1_200..2_150).contains(&ms);
            let vocal = if vocal_active {
                0.55 * (std::f32::consts::TAU * 1_000.0 * t).sin()
            } else {
                0.0
            };
            let bass = 0.08 * (std::f32::consts::TAU * 90.0 * t).sin();
            let l = ((vocal + bass).clamp(-0.99, 0.99) * i16::MAX as f32) as i16;
            let r = ((vocal + bass).clamp(-0.99, 0.99) * i16::MAX as f32) as i16;
            wav.extend_from_slice(&l.to_le_bytes());
            wav.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(path, wav).expect("write vocal wav");
    }

    #[tokio::test]
    async fn waveform_lyrics_update_live_and_cached_maps_without_baking_offsets_into_audio() {
        let (dir, backend) = security_test_backend();
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();
        let id = "two-hooks";
        let mut raw = TrackWaveformMap {
            duration_ms: 110_000,
            covered_ms: 110_000,
            is_complete: true,
            peaks: vec![32; 110],
            bin_width_ms: 1000,
            ..Default::default()
        };
        raw.sanitize();
        let starts = |m: &TrackWaveformMap| {
            m.sections
                .iter()
                .filter(|s| s.kind == rytm_core::WaveformSectionKind::Chorus)
                .map(|s| s.start_ms)
                .collect::<Vec<_>>()
        };
        let json = serde_json::to_string(&raw).unwrap();
        let db = &backend.inner.db;
        db.upsert_waveform(id, WAVEFORM_VERSION, &json, None)
            .unwrap();
        backend.start_waveform_pipeline(id, raw.duration_ms, None, WaveformCaptureMode::Fresh);
        let before = backend.track_waveform(id.into()).await.unwrap().unwrap();
        assert!(starts(&before.map).is_empty());
        let mut lines = Vec::new();
        for at in [23_500, 71_300] {
            for (i, phrase) in [
                "Find the sun",
                "Walk with me",
                "Brightly now",
                "All the way",
            ]
            .into_iter()
            .enumerate()
            {
                lines.push(rytm_core::LyricLine {
                    time_ms: at + i as u64 * 3200,
                    end_ms: None,
                    text: phrase.into(),
                    translation: None,
                    words: vec![],
                    vocal_curve_ms: vec![],
                });
            }
        }
        let mut lyrics = LyricsBundle {
            track_id: lyrics_cache_key(id),
            synced: true,
            instrumental: false,
            source: "ytmusic:synced".into(),
            lines,
            plain: None,
        };
        db.put_cached_lyrics(&lyrics).unwrap();
        backend.lyrics(id.into(), None, None, None).await.unwrap();
        let aligned = backend.track_waveform(id.into()).await.unwrap().unwrap();
        assert_eq!(starts(&aligned.map), [23_500, 71_300]);
        assert!(aligned.map.revision > before.map.revision);
        backend.set_lyrics_offset(id.into(), 750).await.unwrap();
        let shifted = backend.track_waveform(id.into()).await.unwrap().unwrap();
        assert_eq!(starts(&shifted.map), [22_750, 70_550]);
        assert!(shifted.map.revision > aligned.map.revision);
        assert_eq!(shifted.playback_epoch, aligned.playback_epoch);
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok())
                .any(|ev| matches!(ev, WsEvent::WaveformUpdated(u) if u == shifted))
        );
        assert_eq!(db.get_waveform(id).unwrap().unwrap().map_json, json);
        backend.stop_waveform_pipeline();
        assert_eq!(
            starts(
                &backend
                    .track_waveform(id.into())
                    .await
                    .unwrap()
                    .unwrap()
                    .map
            ),
            [22_750, 70_550]
        );
        backend.start_waveform_pipeline(id, raw.duration_ms, None, WaveformCaptureMode::Fresh);
        assert_eq!(
            starts(
                &backend
                    .track_waveform(id.into())
                    .await
                    .unwrap()
                    .unwrap()
                    .map
            ),
            [22_750, 70_550]
        );
        backend.set_lyrics_offset(id.into(), -250).await.unwrap();
        assert_eq!(
            starts(
                &backend
                    .track_waveform(id.into())
                    .await
                    .unwrap()
                    .unwrap()
                    .map
            ),
            [23_750, 71_550]
        );
        lyrics.synced = false;
        lyrics.plain = Some("No timestamps".into());
        lyrics.lines.clear();
        db.put_cached_lyrics(&lyrics).unwrap();
        backend.lyrics(id.into(), None, None, None).await.unwrap();
        assert!(
            starts(
                &backend
                    .track_waveform(id.into())
                    .await
                    .unwrap()
                    .unwrap()
                    .map
            )
            .is_empty()
        );
        backend.stop_waveform_pipeline();
        drop(state);
        drop(backend);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn track_waveform_returns_cached_db_map_and_none_when_absent() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-db-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        assert_eq!(
            backend
                .track_waveform("missing-track".to_string())
                .await
                .expect("query missing"),
            None
        );

        let mut map = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 9,
            duration_ms: 12_000,
            covered_ms: 12_000,
            bin_width_ms: 100,
            is_complete: true,
            peaks: vec![10, 80, 200, 120],
            low: vec![5, 40, 100, 60],
            mid: vec![8, 60, 150, 90],
            high: vec![3, 20, 70, 40],
            vocal: vec![4, 50, 140, 80],
            bpm: Some(124.0),
            ..Default::default()
        };
        map.sanitize();
        let map_json = serde_json::to_string(&map).expect("serialize map");
        backend
            .inner
            .db
            .upsert_waveform("cached-wf-1", WAVEFORM_VERSION, &map_json, None)
            .expect("upsert waveform");

        let fetched = backend
            .track_waveform("cached-wf-1".to_string())
            .await
            .expect("query cached")
            .expect("expected Some(WaveformUpdate)");
        assert_eq!(fetched.track_id, "cached-wf-1");
        assert!(fetched.map.is_complete);
        assert_eq!(fetched.map.peaks, map.peaks);
        assert_eq!(fetched.map.bpm, Some(124.0));

        // Stale version rows must not be returned.
        backend
            .inner
            .db
            .upsert_waveform(
                "stale-wf",
                WAVEFORM_VERSION.saturating_sub(1),
                &map_json,
                None,
            )
            .expect("upsert stale");
        assert_eq!(
            backend
                .track_waveform("stale-wf".to_string())
                .await
                .expect("query stale"),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn complete_waveform_is_never_overwritten_by_later_incomplete_live_snapshot() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-r6-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let complete_map = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 4,
            duration_ms: 60_000,
            covered_ms: 60_000,
            bin_width_ms: 250,
            is_complete: true,
            peaks: vec![20, 140, 220, 90],
            low: vec![10, 70, 110, 45],
            mid: vec![15, 100, 180, 70],
            high: vec![5, 40, 90, 30],
            vocal: vec![12, 90, 170, 60],
            ..Default::default()
        };
        let map_json = serde_json::to_string(&complete_map).expect("serialize");
        backend
            .inner
            .db
            .upsert_waveform("r6-track", WAVEFORM_VERSION, &map_json, None)
            .expect("upsert");

        backend.start_waveform_pipeline("r6-track", 60_000, None, WaveformCaptureMode::Fresh);

        let live_incomplete = LiveWaveformSnapshot {
            track_id: Some("r6-track".to_string()),
            capture_epoch: 1,
            revision: 99,
            map: TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: 99,
                duration_ms: 60_000,
                covered_ms: 5_000,
                bin_width_ms: 250,
                is_complete: false,
                peaks: vec![1, 2],
                ..Default::default()
            },
        };
        LiveBackend::handle_live_waveform_snapshot(&backend.inner, live_incomplete);

        let stored = backend
            .track_waveform("r6-track".to_string())
            .await
            .expect("track_waveform")
            .expect("complete map");
        assert!(stored.map.is_complete);
        assert_eq!(stored.map.peaks, vec![20, 140, 220, 90]);

        let mut saw_complete = false;
        let mut saw_incomplete = false;
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::WaveformUpdated(u) = ev
                && u.track_id == "r6-track"
            {
                if u.map.is_complete {
                    saw_complete = true;
                } else {
                    saw_incomplete = true;
                }
            }
        }
        assert!(saw_complete);
        assert!(!saw_incomplete);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn glass_mode_switches_preserve_live_eq_and_base_theme() {
        use rytm_core::GlassMode;

        let (dir, backend) = security_test_backend();
        let manager = ConfigManager::from_dir(&dir);
        let mut config = backend.get_config().await.unwrap();
        config.theme = "kyoto-washi".into();
        config.eq.bands_db[1] = 3.0;
        let saved = backend.update_config(config).await.unwrap();
        for mode in [GlassMode::Clear, GlassMode::Dark, GlassMode::Off] {
            let mut stale = saved.clone();
            stale.eq = EqSettings::default();
            stale.glass_mode = mode;
            let updated = backend.update_config(stale).await.unwrap();
            assert_eq!(updated.glass_mode, mode);
            assert_eq!(updated.theme, saved.theme);
            assert_eq!(updated.eq, saved.eq);
            assert_eq!(backend.snapshot().await.unwrap().eq, saved.eq);
            assert_eq!(manager.load().unwrap().glass_mode, mode);
        }
        drop(backend);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn update_config_persists_waveform_fx_mode() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-cfg-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");

        let mut cfg = backend.get_config().await.expect("get_config");
        assert_eq!(cfg.waveform_fx_mode, rytm_core::WaveformFxMode::Dynamic);

        cfg.waveform_fx_mode = rytm_core::WaveformFxMode::Subtle;
        let updated = backend.update_config(cfg).await.expect("update subtle");
        assert_eq!(updated.waveform_fx_mode, rytm_core::WaveformFxMode::Subtle);

        let mut next = backend.get_config().await.expect("get_config subtle");
        assert_eq!(next.waveform_fx_mode, rytm_core::WaveformFxMode::Subtle);
        next.waveform_fx_mode = rytm_core::WaveformFxMode::Off;
        let updated_off = backend.update_config(next).await.expect("update off");
        assert_eq!(updated_off.waveform_fx_mode, rytm_core::WaveformFxMode::Off);

        let reloaded = ConfigManager::from_dir(&dir).load_or_default();
        assert_eq!(reloaded.waveform_fx_mode, rytm_core::WaveformFxMode::Off);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn single_pass_analysis_persists_waveform_and_reuses_vocal_envelope_without_second_decode()
     {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-singlepass-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let wav_path = dir.join("vocal-test.wav");
        write_vocal_sine_wav(&wav_path, 2.5);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let track_id = "single-pass-track";
        backend.start_waveform_pipeline(
            track_id,
            2_500,
            Some(wav_path.clone()),
            WaveformCaptureMode::Fresh,
        );

        let mut completed_update: Option<WaveformUpdate> = None;
        for _ in 0..80 {
            while let Ok(ev) = rx.try_recv() {
                if let WsEvent::WaveformUpdated(u) = ev
                    && u.track_id == track_id
                    && u.map.is_complete
                {
                    completed_update = Some(u);
                }
            }
            if completed_update.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let completed = completed_update.expect("single-pass WaveformUpdated should complete");
        assert!(completed.map.is_complete);
        assert!(!completed.map.peaks.is_empty());

        let db_row = backend
            .inner
            .db
            .get_waveform(track_id)
            .expect("db get_waveform")
            .expect("waveform row persisted");
        assert_eq!(db_row.version, WAVEFORM_VERSION);
        assert!(
            db_row
                .vocal_json
                .as_deref()
                .and_then(super::decode_vocal_envelope)
                .is_some()
        );

        // Remove the source audio file so any second file decode would fail.
        std::fs::remove_file(&wav_path).expect("remove wav");

        let cached_bundle = LyricsBundle {
            track_id: lyrics_cache_key(track_id),
            synced: true,
            instrumental: false,
            source: "test".to_string(),
            lines: vec![
                rytm_core::LyricLine {
                    time_ms: 200,
                    end_ms: Some(1_000),
                    text: "First vocal line".to_string(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                },
                rytm_core::LyricLine {
                    time_ms: 1_200,
                    end_ms: Some(2_200),
                    text: "Second vocal line".to_string(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                },
            ],
            plain: None,
        };
        backend
            .inner
            .db
            .put_cached_lyrics(&cached_bundle)
            .expect("put cached lyrics");

        let enriched = backend
            .lyrics(track_id.to_string(), None, None, None)
            .await
            .expect("lyrics");
        assert!(
            enriched
                .lines
                .iter()
                .all(|line| !line.vocal_curve_ms.is_empty()),
            "expected cached VocalEnvelope to enrich lyrics without decoding deleted WAV"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_waveform_snapshot_rejects_mismatched_track_id_during_gapless_race() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-track-guard-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        backend.start_waveform_pipeline("track-A", 60_000, None, WaveformCaptureMode::Fresh);

        let track_b_snap = LiveWaveformSnapshot {
            track_id: Some("track-B".to_string()),
            capture_epoch: 2,
            revision: 1,
            map: TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: 1,
                duration_ms: 60_000,
                covered_ms: 2_000,
                bin_width_ms: 250,
                is_complete: false,
                peaks: vec![120, 200],
                low: vec![60, 100],
                mid: vec![90, 150],
                high: vec![30, 50],
                vocal: vec![70, 130],
                ..Default::default()
            },
        };

        LiveBackend::handle_live_waveform_snapshot(&backend.inner, track_b_snap.clone());

        assert_eq!(
            backend
                .track_waveform("track-A".to_string())
                .await
                .expect("query track-A"),
            None,
            "Track B snapshot must not pollute Track A while Track A is active"
        );
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::WaveformUpdated(u) = ev {
                panic!("unexpected WaveformUpdated while Track A active: {u:?}");
            }
        }

        backend.start_waveform_pipeline(
            "track-B",
            60_000,
            None,
            WaveformCaptureMode::Promoted(Some(2)),
        );
        LiveBackend::handle_live_waveform_snapshot(&backend.inner, track_b_snap);

        let stored_b = backend
            .track_waveform("track-B".to_string())
            .await
            .expect("query track-B")
            .expect("Track B snapshot accepted once Track B becomes active");
        assert_eq!(stored_b.track_id, "track-B");
        assert_eq!(stored_b.map.peaks, vec![120, 200]);

        let mut saw_b = false;
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::WaveformUpdated(u) = ev
                && u.track_id == "track-B"
            {
                saw_b = true;
            }
        }
        assert!(saw_b, "expected WsEvent::WaveformUpdated for track-B");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn single_pass_complete_revision_is_monotonic_and_incomplete_is_not_cached() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-app-wf-rev-cache-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let wav_path = dir.join("monotonic-test.wav");
        write_vocal_sine_wav(&wav_path, 2.5);

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .expect("construct backend");
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        // Part A: complete single-pass analysis gets revision strictly greater than last live revision.
        let complete_id = "monotonic-complete-track";
        backend.start_waveform_pipeline(complete_id, 2_500, None, WaveformCaptureMode::Fresh);
        let active_epoch = backend
            .inner
            .waveform
            .lock()
            .active_epoch
            .clone()
            .expect("active_epoch");

        for rev in 1..=4_u32 {
            LiveBackend::handle_live_waveform_snapshot(
                &backend.inner,
                LiveWaveformSnapshot {
                    track_id: Some(complete_id.to_string()),
                    capture_epoch: 1,
                    revision: rev,
                    map: TrackWaveformMap {
                        version: WAVEFORM_VERSION,
                        revision: rev,
                        duration_ms: 2_500,
                        covered_ms: u64::from(rev) * 250,
                        bin_width_ms: 250,
                        is_complete: false,
                        peaks: vec![50; rev as usize],
                        ..Default::default()
                    },
                },
            );
        }
        let last_live_revision = backend
            .track_waveform(complete_id.to_string())
            .await
            .expect("query live")
            .expect("live waveform")
            .map
            .revision;
        assert!(last_live_revision >= 4);

        backend.spawn_single_pass_analysis(
            complete_id.to_string(),
            active_epoch,
            2_500,
            wav_path.clone(),
        );

        let mut completed_update: Option<WaveformUpdate> = None;
        for _ in 0..80 {
            while let Ok(ev) = rx.try_recv() {
                if let WsEvent::WaveformUpdated(u) = ev
                    && u.track_id == complete_id
                    && u.map.is_complete
                {
                    completed_update = Some(u);
                }
            }
            if completed_update.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let completed = completed_update.expect("complete single-pass update");
        assert!(
            completed.map.revision > last_live_revision,
            "complete revision ({}) must exceed last live revision ({last_live_revision})",
            completed.map.revision
        );
        assert!(
            backend
                .inner
                .db
                .get_waveform(complete_id)
                .expect("db get")
                .is_some(),
            "complete analysis must be cached to SQLite"
        );

        // Part B: truncated (is_complete == false) analysis broadcasts with monotonic revision
        // without caching to SQLite or locking out subsequent live capture.
        let truncated_id = "truncated-capped-track";
        backend.start_waveform_pipeline(truncated_id, 1_200_000, None, WaveformCaptureMode::Fresh);
        let trunc_epoch = backend
            .inner
            .waveform
            .lock()
            .active_epoch
            .clone()
            .expect("trunc active_epoch");

        LiveBackend::handle_live_waveform_snapshot(
            &backend.inner,
            LiveWaveformSnapshot {
                track_id: Some(truncated_id.to_string()),
                capture_epoch: 2,
                revision: 3,
                map: TrackWaveformMap {
                    version: WAVEFORM_VERSION,
                    revision: 3,
                    duration_ms: 1_200_000,
                    covered_ms: 1_000,
                    bin_width_ms: 1_000,
                    is_complete: false,
                    peaks: vec![40],
                    ..Default::default()
                },
            },
        );
        let pre_trunc_live_rev = backend
            .track_waveform(truncated_id.to_string())
            .await
            .expect("query live trunc")
            .expect("live trunc")
            .map
            .revision;

        let cancel = AtomicBool::new(false);
        let mut trunc_map = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 1,
            duration_ms: 900_000,
            covered_ms: 900_000,
            bin_width_ms: 1_000,
            is_complete: false,
            peaks: vec![80, 160, 120],
            low: vec![40, 80, 60],
            mid: vec![60, 120, 90],
            high: vec![20, 50, 30],
            vocal: vec![50, 110, 80],
            ..Default::default()
        };
        trunc_map.sanitize();
        let trunc_analysis = rytm_audio::waveform::TrackAnalysis {
            waveform: trunc_map,
            vocal_envelope: VocalEnvelope {
                hop_ms: 20,
                samples: Vec::new(),
            },
        };
        backend.commit_single_pass_analysis(truncated_id, &trunc_epoch, &cancel, trunc_analysis);

        let mut saw_trunc_broadcast = None;
        while let Ok(ev) = rx.try_recv() {
            if let WsEvent::WaveformUpdated(u) = ev
                && u.track_id == truncated_id
                && u.map.peaks == vec![80, 160, 120]
            {
                saw_trunc_broadcast = Some(u);
            }
        }
        let trunc_ws = saw_trunc_broadcast.expect("truncated analysis must still broadcast");
        assert!(!trunc_ws.map.is_complete);
        assert!(trunc_ws.map.revision > pre_trunc_live_rev);

        assert!(
            backend
                .inner
                .db
                .get_waveform(truncated_id)
                .expect("db get truncated")
                .is_none(),
            "incomplete analysis must NOT be cached to SQLite"
        );
        assert!(
            backend.inner.waveform.lock().complete_for_track.is_none(),
            "incomplete analysis must not mark complete_for_track"
        );

        // Live capture remains unlocked after an incomplete analysis broadcast.
        LiveBackend::handle_live_waveform_snapshot(
            &backend.inner,
            LiveWaveformSnapshot {
                track_id: Some(truncated_id.to_string()),
                capture_epoch: 2,
                revision: 4,
                map: TrackWaveformMap {
                    version: WAVEFORM_VERSION,
                    revision: 4,
                    duration_ms: 1_200_000,
                    covered_ms: 901_000,
                    bin_width_ms: 1_000,
                    is_complete: false,
                    peaks: vec![80, 160, 120, 200],
                    ..Default::default()
                },
            },
        );
        let post_live = backend
            .track_waveform(truncated_id.to_string())
            .await
            .expect("query post live")
            .expect("post live accepted");
        assert_eq!(post_live.map.peaks, vec![80, 160, 120, 200]);
        assert!(post_live.map.revision > trunc_ws.map.revision);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn palette_cache_evicts_single_entry_and_shared_resolver_blocks_localhost() {
        let mut cache = HashMap::new();
        for i in 0..MAX_PALETTE_CACHE {
            insert_palette_cache(&mut cache, format!("id-{i}"), AdaptivePalette::default());
        }
        assert_eq!(cache.len(), MAX_PALETTE_CACHE);

        insert_palette_cache(&mut cache, "id-0".to_string(), AdaptivePalette::default());
        assert_eq!(cache.len(), MAX_PALETTE_CACHE);
        assert!(cache.contains_key("id-0"));

        insert_palette_cache(
            &mut cache,
            "id-overflow".to_string(),
            AdaptivePalette::default(),
        );
        assert_eq!(cache.len(), MAX_PALETTE_CACHE);
        assert!(cache.contains_key("id-overflow"));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = build_palette_http().unwrap();
        let outcome = tokio::select! {
            res = client.get(format!("http://localhost:{port}/art")).send() => res,
            _ = listener.accept() => panic!("PublicPaletteResolver allowed connection to localhost"),
        };
        assert!(outcome.is_err());
    }

    #[test]
    #[cfg(feature = "rustyoutube")]
    fn handoff_falls_through_when_engine_stops_and_aborts_when_superseded_by_newer_pick() {
        let dir = std::env::temp_dir().join(format!("rytm-handoff-race-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("tone.wav");
        write_test_wav_seconds(&wav_path, 4);
        let wav_bytes = std::fs::read(&wav_path).unwrap();

        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .unwrap();
        backend.set_native_gpui_shell(true);
        backend.inner.audio.set_muted(true);
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        let mut rx = state.ws.subscribe();

        let media_id = "CnlMTBwsBHs";
        backend
            .inner
            .cache
            .read()
            .write_cached_bytes(media_id, "wav", "audio/wav", &wav_bytes)
            .unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        let wait_pick = |picks_before: u64| {
            let started = Instant::now();
            while backend.inner.picks.load(Ordering::Acquire) <= picks_before {
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(10));
        };

        {
            let mut player = backend.inner.player.write();
            player.play_track(Track {
                id: media_id.into(),
                title: "Race Track".into(),
                duration_ms: 4_000,
                ..Default::default()
            });
            player.set_status(PlaybackStatus::Playing);
        }
        backend
            .inner
            .audio
            .set_active_media_id(Some(media_id.into()));
        *backend.inner.audio_media_id.write() = Some(media_id.into());
        backend
            .inner
            .audio
            .play_source(AudioInput::File(wav_path), 4_000, "PCM".into())
            .unwrap();
        rt.block_on(wait_for_native_metrics(&backend, |m| {
            m.status == PlaybackStatus::Playing
        }));
        assert!(backend.inner.audio.is_carrying(media_id));

        let picks_before = backend.inner.picks.load(Ordering::Acquire);
        let hold_resume = backend.inner.resume_persistence.lock();
        let bg = backend.clone();
        let task = rt.spawn(async move {
            bg.handoff(AppAxis::YouTube, Some(media_id.to_string()), None)
                .await
        });
        wait_pick(picks_before);
        backend.inner.audio.stop();
        assert!(!backend.inner.audio.is_carrying(media_id));
        drop(hold_resume);

        let snap = rt.block_on(task).unwrap().unwrap();
        assert_eq!(snap.axis, AppAxis::YouTube);
        assert_eq!(snap.video_mode, Some(CinemaVideoMode::SyncedNative));
        assert!(backend.inner.audio.is_carrying(media_id));
        rt.block_on(wait_for_native_metrics(&backend, |m| {
            m.status == PlaybackStatus::Playing
        }));

        let music_snap = rt
            .block_on(backend.handoff(AppAxis::Music, Some(media_id.to_string()), None))
            .unwrap();
        assert_eq!(music_snap.axis, AppAxis::Music);
        assert!(backend.inner.audio.is_carrying(media_id));
        while rx.try_recv().is_ok() {}

        let picks_before = backend.inner.picks.load(Ordering::Acquire);
        let hold_resume = backend.inner.resume_persistence.lock();
        let bg = backend.clone();
        let task = rt.spawn(async move {
            bg.handoff(AppAxis::YouTube, Some(media_id.to_string()), None)
                .await
        });
        wait_pick(picks_before);
        let _newer = backend.begin_pick();
        drop(hold_resume);

        let snap = rt.block_on(task).unwrap().unwrap();
        assert_eq!(snap.axis, AppAxis::Music);
        while let Ok(ev) = rx.try_recv() {
            assert!(!matches!(ev, WsEvent::Handoff(_)));
        }

        backend.stop_playback();
        {
            let mut player = backend.inner.player.write();
            player.play_video(fallback_video("vid-only"));
            player.set_status(PlaybackStatus::Paused);
        }
        *backend.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
        while rx.try_recv().is_ok() {}

        let picks_before = backend.inner.picks.load(Ordering::Acquire);
        let hold_resume = backend.inner.resume_persistence.lock();
        let bg = backend.clone();
        let task = rt.spawn(async move {
            bg.handoff(AppAxis::Music, Some("vid-only".to_string()), None)
                .await
        });
        wait_pick(picks_before);
        let hold_gapless = backend.inner.gapless_state.lock();
        drop(hold_resume);
        std::thread::sleep(Duration::from_millis(10));
        let _newer = backend.begin_pick();
        drop(hold_gapless);

        let snap = rt.block_on(task).unwrap().unwrap();
        assert_eq!(snap.axis, AppAxis::YouTube);
        assert!(snap.current_track.is_none());
        while let Ok(ev) = rx.try_recv() {
            assert!(!matches!(ev, WsEvent::Handoff(_)));
        }

        backend.stop_playback();
        drop((rx, state, backend, rt));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[cfg(feature = "rustyoutube")]
    async fn ticker_skips_ws_broadcasts_without_listeners_while_preserving_smtc_and_config_reads() {
        let (dir, backend, _path) = start_muted_wav_queue().await;
        {
            let _save = backend.inner.config_save_lock.lock();
            assert!(backend.inner.config.try_read().is_some());
        }
        let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "tok"));
        backend.attach_server_state(&state);
        assert!(!backend.has_ws_listeners());

        wait_for_native_metrics(&backend, |m| m.status == PlaybackStatus::Playing).await;
        backend.ticker_step(2).await;
        backend.ticker_step(10).await;
        let smtc = backend.smtc_state();
        assert_eq!(smtc.status, PlaybackStatus::Playing);
        assert_eq!(smtc.media_id.as_deref(), Some("first"));

        let mut rx = state.ws.subscribe();
        assert!(backend.has_ws_listeners());
        backend.ticker_step(20).await;
        let mut saw_spectrum = false;
        let mut saw_loudness = false;
        let mut saw_signal_path = false;
        let mut saw_state = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                WsEvent::Spectrum { .. } => saw_spectrum = true,
                WsEvent::Loudness(_) => saw_loudness = true,
                WsEvent::SignalPath(_) => saw_signal_path = true,
                WsEvent::State(_) => saw_state = true,
                _ => {}
            }
        }
        assert!(saw_spectrum && saw_loudness && saw_signal_path && saw_state);

        backend.stop_playback();
        drop((rx, state, backend));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn next_track_prefetch_guards_playback_state_cache_local_and_deduplication() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-next-prefetch-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            false,
        )
        .unwrap();

        let mk_track = |id: &str, source: MediaSource| Track {
            id: id.to_string(),
            title: id.to_string(),
            artist: "Artist".to_string(),
            duration_ms: 180_000,
            source,
            ..Default::default()
        };

        let a = mk_track("track-a", MediaSource::YouTubeMusic);
        let b = mk_track("track-b", MediaSource::YouTubeMusic);
        let c = mk_track("track-c", MediaSource::YouTubeMusic);
        let local = mk_track("local:123", MediaSource::Local);
        let cached = mk_track("track-cached", MediaSource::YouTubeMusic);

        backend
            .store_cached_audio(
                "track-cached".to_string(),
                "audio/mp4".to_string(),
                b"cached-bytes".to_vec(),
            )
            .await
            .unwrap();

        {
            let mut player = backend.inner.player.write();
            player.snapshot.queue.items = vec![a.clone(), b.clone(), c.clone()];
            player.snapshot.queue.current_index = Some(0);
            player.snapshot.current_track = Some(a.clone());
            player.set_status(PlaybackStatus::Stopped);
        }
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "stopped never prefetches"
        );

        backend
            .inner
            .player
            .write()
            .set_status(PlaybackStatus::Paused);
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "paused never prefetches"
        );

        backend
            .inner
            .player
            .write()
            .set_status(PlaybackStatus::Playing);
        *backend.inner.video_mode.write() = Some(CinemaVideoMode::SyncedNative);
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "cinema video mode skips"
        );
        *backend.inner.video_mode.write() = None;

        backend.inner.config.write().audio_engine = "browser".to_string();
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "browser audio engine skips native resolver prefetch"
        );
        backend.inner.config.write().audio_engine = "native".to_string();

        assert_eq!(
            backend.claim_next_track_prefetch(),
            Some(("track-b".to_string(), "track-b".to_string()))
        );
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "identical peek_next track is prefetched at most once"
        );

        backend.clear_next_track_prefetch_if("other");
        assert_eq!(backend.claim_next_track_prefetch(), None);
        backend.clear_next_track_prefetch_if("track-b");
        assert_eq!(
            backend.claim_next_track_prefetch(),
            Some(("track-b".to_string(), "track-b".to_string())),
            "clearing on error allows retry"
        );

        {
            let mut player = backend.inner.player.write();
            player.snapshot.queue.current_index = Some(1);
            player.snapshot.current_track = Some(b.clone());
        }
        backend.clear_next_track_prefetch_if("track-b");
        assert_eq!(
            backend.claim_next_track_prefetch(),
            Some(("track-c".to_string(), "track-c".to_string())),
            "advancing to next track prefetches new peek_next"
        );

        {
            let mut player = backend.inner.player.write();
            player.snapshot.queue.items = vec![a.clone(), local];
            player.snapshot.queue.current_index = Some(0);
            player.snapshot.current_track = Some(a.clone());
        }
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "local track skips"
        );

        {
            let mut player = backend.inner.player.write();
            player.snapshot.queue.items = vec![a.clone(), cached];
            player.snapshot.queue.current_index = Some(0);
            player.snapshot.current_track = Some(a);
        }
        assert_eq!(
            backend.claim_next_track_prefetch(),
            None,
            "cached track skips"
        );

        backend.stop_playback();
        assert_eq!(*backend.inner.last_prefetched_next_id.lock(), None);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
    }
}
