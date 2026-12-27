use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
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
    navigation::History,
    views::{
        home::first_run::SoundCard,
        palette::{PaletteSearch, PlaylistSearchKeys},
    },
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
    Artist,
    Album,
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
pub(crate) enum YtSearchStatus {
    #[default]
    Ready,
    Loading,
    Failed,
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

/// Where a library page reads from. A choice made on one page holds for the others until the
/// app closes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LibrarySource {
    #[default]
    Device,
    YouTubeMusic,
}

impl LibraryTab {
    /// `None` for the pages that exist on this device only.
    pub fn source(self) -> Option<LibrarySource> {
        match self {
            Self::Liked | Self::Playlists | Self::History => Some(LibrarySource::Device),
            Self::CloudLiked | Self::CloudPlaylists | Self::CloudHistory => {
                Some(LibrarySource::YouTubeMusic)
            }
            Self::Stats | Self::Cache => None,
        }
    }

    /// The same page, read from `source`.
    pub fn from_source(self, source: LibrarySource) -> Self {
        let on_device = source == LibrarySource::Device;
        match self {
            Self::Liked | Self::CloudLiked if on_device => Self::Liked,
            Self::Liked | Self::CloudLiked => Self::CloudLiked,
            Self::Playlists | Self::CloudPlaylists if on_device => Self::Playlists,
            Self::Playlists | Self::CloudPlaylists => Self::CloudPlaylists,
            Self::History | Self::CloudHistory if on_device => Self::History,
            Self::History | Self::CloudHistory => Self::CloudHistory,
            Self::Stats | Self::Cache => self,
        }
    }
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
    Samples,
    Chat,
    Connection,
}

pub use rytm_core::{LyricsDisplayMode, VisualizerMode};

#[derive(Debug, Clone)]
pub struct AiUiMessage {
    pub role: String,
    pub text: String,
    pub step: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalUiStatus {
    Pending,
    Queuing,
    Queued,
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

impl ProposalUiState {
    pub fn editable(&self) -> bool {
        matches!(
            self.status,
            ProposalUiStatus::Pending | ProposalUiStatus::Error(_)
        )
    }

    pub fn remove_at(&mut self, index: usize, id: &str) {
        if self.editable()
            && self.proposal.queue_copy.is_none()
            && self.proposal.tracks.len() > 1
            && self
                .proposal
                .tracks
                .get(index)
                .is_some_and(|track| track.id == id)
        {
            self.proposal.tracks.remove(index);
            self.status = ProposalUiStatus::Pending;
        }
    }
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

const WAVEFORM_BUCKET_MS: u64 = 250;
const MAX_WAVEFORM_BUCKETS: usize = 65_536;
const LIVE_SPECTRUM_STALE_MS: u64 = 500;
const LIVE_BEAT_REFRACTORY_MS: u64 = 180;
const BEAT_PULSE_TAU_MS: f32 = 95.0;
const DROP_IMPACT_TAU_MS: f32 = 650.0;

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn is_climax_kind(kind: WaveformSectionKind) -> bool {
    matches!(
        kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )
}

#[inline]
fn drop_impact_for_section(section: &WaveformSection) -> Option<f32> {
    match section.kind {
        WaveformSectionKind::Drop => Some(1.0),
        WaveformSectionKind::Chorus => {
            Some((f32::from(section.intensity) / 255.0).clamp(0.45, 1.0))
        }
        _ => None,
    }
}

fn split_epoch_number(epoch: &str) -> Option<(&str, u64)> {
    let digit_start = epoch
        .bytes()
        .rposition(|b| !b.is_ascii_digit())
        .map_or(0, |idx| idx + 1);
    if digit_start >= epoch.len() {
        return None;
    }
    let num = epoch[digit_start..].parse::<u64>().ok()?;
    Some((&epoch[..digit_start], num))
}

fn epoch_is_older(candidate: &str, current: &str) -> bool {
    if candidate == current {
        return false;
    }
    if let (Some((cand_prefix, cand_num)), Some((cur_prefix, cur_num))) =
        (split_epoch_number(candidate), split_epoch_number(current))
        && cand_prefix == cur_prefix
    {
        return cand_num < cur_num;
    }
    false
}

fn mean_spectrum_band(bands: &[f32], start: usize, end: usize) -> f32 {
    let len = bands.len();
    let s = start.min(len);
    let e = end.min(len);
    if s >= e {
        return 0.0;
    }
    let sum: f32 = bands[s..e].iter().copied().map(sanitize_unit).sum();
    (sum / (e - s) as f32).clamp(0.0, 1.0)
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WaveformFrameSample {
    pub position_ms: u64,
    pub energy: f32,
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub vocal: f32,
    pub beat_pulse: f32,
    pub drop_impact: f32,
    pub beat_serial: u64,
    pub section_kind: Option<WaveformSectionKind>,
    pub is_climax: bool,
    pub next_drop_ms: Option<u64>,
    pub has_waveform: bool,
    pub fx_mode: WaveformFxMode,
}

static NEXT_WAVEFORM_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct IndexedWaveform {
    pub generation: u64,
    pub map: TrackWaveformMap,
    pub track_id: String,
    pub playback_epoch: Option<String>,
    pub beats: Vec<u32>,
    pub sections: Vec<WaveformSection>,
    fx_peak_starts: Vec<u64>,
    beat_bucket_offsets: Vec<u32>,
    section_bucket_ranges: Vec<(u16, u16)>,
}

impl IndexedWaveform {
    pub fn from_update(mut update: WaveformUpdate) -> Self {
        update.map.sanitize();

        let beats = update.map.beat_times_ms.clone();

        // Enforce strictly non-overlapping sorted sections.
        let mut sections: Vec<WaveformSection> = Vec::with_capacity(update.map.sections.len());
        let mut prev_end = 0_u64;
        for mut sec in update.map.sections.iter().cloned() {
            if sec.start_ms < prev_end {
                sec.start_ms = prev_end;
            }
            if sec.end_ms > sec.start_ms {
                prev_end = sec.end_ms;
                sections.push(sec);
            }
        }
        update.map.sections = sections.clone();

        let mut fx_peak_starts: Vec<u64> = sections
            .iter()
            .filter(|s| is_climax_kind(s.kind))
            .map(|s| s.start_ms)
            .collect();
        if let Some(ms) = update.map.peak_drop_ms {
            fx_peak_starts.push(ms);
        }
        if let Some(ms) = update.map.climax_ms {
            fx_peak_starts.push(ms);
        }
        fx_peak_starts.sort_unstable();
        fx_peak_starts.dedup();

        let max_ms = [
            update.map.duration_ms,
            update.map.covered_ms,
            beats.last().copied().map_or(0, u64::from),
            sections.last().map_or(0, |s| s.end_ms),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);

        let bucket_count = if max_ms == 0 && beats.is_empty() && sections.is_empty() {
            0
        } else {
            ((max_ms / WAVEFORM_BUCKET_MS).saturating_add(1) as usize).min(MAX_WAVEFORM_BUCKETS)
        };

        let mut beat_bucket_offsets = Vec::with_capacity(bucket_count + 1);
        let mut beat_cursor = 0_usize;
        for b in 0..=bucket_count {
            let edge_ms = (b as u64).saturating_mul(WAVEFORM_BUCKET_MS);
            while beat_cursor < beats.len() && u64::from(beats[beat_cursor]) < edge_ms {
                beat_cursor += 1;
            }
            beat_bucket_offsets.push(beat_cursor as u32);
        }

        let mut section_bucket_ranges = Vec::with_capacity(bucket_count);
        let mut sec_start = 0_usize;
        let mut sec_end = 0_usize;
        for b in 0..bucket_count {
            let lo_ms = (b as u64).saturating_mul(WAVEFORM_BUCKET_MS);
            let hi_ms = ((b + 1) as u64).saturating_mul(WAVEFORM_BUCKET_MS);
            while sec_start < sections.len() && sections[sec_start].end_ms <= lo_ms {
                sec_start += 1;
            }
            if sec_end < sec_start {
                sec_end = sec_start;
            }
            while sec_end < sections.len() && sections[sec_end].start_ms < hi_ms {
                sec_end += 1;
            }
            section_bucket_ranges.push((sec_start as u16, sec_end as u16));
        }

        Self {
            generation: NEXT_WAVEFORM_GENERATION.fetch_add(1, Ordering::Relaxed),
            map: update.map,
            track_id: update.track_id,
            playback_epoch: update.playback_epoch,
            beats,
            sections,
            fx_peak_starts,
            beat_bucket_offsets,
            section_bucket_ranges,
        }
    }

    pub fn sample_channels(&self, pos_ms: u64) -> Option<(f32, f32, f32, f32, f32)> {
        let n = self.map.peaks.len();
        if n == 0 || self.map.covered_ms == 0 || pos_ms > self.map.covered_ms {
            return None;
        }
        if n == 1 {
            return Some((
                f32::from(self.map.peaks[0]) / 255.0,
                f32::from(self.map.low[0]) / 255.0,
                f32::from(self.map.mid[0]) / 255.0,
                f32::from(self.map.high[0]) / 255.0,
                f32::from(self.map.vocal[0]) / 255.0,
            ));
        }

        let f_idx = if self.map.bin_width_ms > 0 {
            (pos_ms as f64 / self.map.bin_width_ms as f64).clamp(0.0, (n - 1) as f64)
        } else {
            let span = if self.map.duration_ms > 0 {
                self.map.duration_ms
            } else {
                self.map.covered_ms
            };
            ((pos_ms as f64 / span.max(1) as f64) * (n - 1) as f64).clamp(0.0, (n - 1) as f64)
        };

        let i0 = (f_idx.floor() as usize).min(n - 1);
        let i1 = (i0 + 1).min(n - 1);
        let frac = (f_idx - i0 as f64) as f32;
        let lerp_u8 = |bins: &[u8]| -> f32 {
            let a = f32::from(bins.get(i0).copied().unwrap_or(0));
            let b = f32::from(bins.get(i1).copied().unwrap_or(0));
            ((a + (b - a) * frac) / 255.0).clamp(0.0, 1.0)
        };

        Some((
            lerp_u8(&self.map.peaks),
            lerp_u8(&self.map.low),
            lerp_u8(&self.map.mid),
            lerp_u8(&self.map.high),
            lerp_u8(&self.map.vocal),
        ))
    }

    pub fn section_at(&self, pos_ms: u64) -> Option<&WaveformSection> {
        if self.sections.is_empty() {
            return None;
        }
        let bucket = (pos_ms / WAVEFORM_BUCKET_MS) as usize;
        if let Some(&(start, end)) = self.section_bucket_ranges.get(bucket) {
            return self.sections[start as usize..end as usize]
                .iter()
                .find(|s| s.start_ms <= pos_ms && pos_ms < s.end_ms);
        }
        let idx = self.sections.partition_point(|s| s.start_ms <= pos_ms);
        if idx > 0 {
            let sec = &self.sections[idx - 1];
            if pos_ms < sec.end_ms {
                return Some(sec);
            }
        }
        None
    }

    fn next_fx_peak_after(&self, pos_ms: u64) -> Option<u64> {
        let idx = self.fx_peak_starts.partition_point(|&ms| ms <= pos_ms);
        self.fx_peak_starts.get(idx).copied()
    }

    pub(crate) fn climax_jump_sections(
        &self,
        end_ms: u64,
    ) -> impl Iterator<Item = &WaveformSection> {
        let kind = if self
            .sections
            .iter()
            .any(|s| s.kind == WaveformSectionKind::Chorus && s.start_ms < end_ms)
        {
            WaveformSectionKind::Chorus
        } else {
            WaveformSectionKind::Drop
        };
        self.sections.iter().filter(move |s| {
            self.map.version == WAVEFORM_VERSION && s.kind == kind && s.start_ms < end_ms
        })
    }

    pub(crate) fn next_climax_jump(&self, pos_ms: u64, end_ms: u64) -> Option<&WaveformSection> {
        let mut sections = self.climax_jump_sections(end_ms);
        let first = sections.next()?;
        if first.start_ms > pos_ms {
            Some(first)
        } else {
            sections.find(|s| s.start_ms > pos_ms).or(Some(first))
        }
    }

    pub fn latest_beat_in_window(&self, prev_ms: u64, cur_ms: u64) -> Option<u32> {
        if cur_ms <= prev_ms || self.beats.is_empty() {
            return None;
        }
        let b1 = (cur_ms / WAVEFORM_BUCKET_MS) as usize;
        if b1 + 1 < self.beat_bucket_offsets.len() {
            let b0 = (prev_ms / WAVEFORM_BUCKET_MS) as usize;
            let start = self.beat_bucket_offsets[b0] as usize;
            let end = self.beat_bucket_offsets[b1 + 1] as usize;
            for &beat in self.beats[start..end].iter().rev() {
                let b_ms = u64::from(beat);
                if b_ms <= cur_ms && b_ms > prev_ms {
                    return Some(beat);
                }
                if b_ms <= prev_ms {
                    break;
                }
            }
            return None;
        }
        let idx = self.beats.partition_point(|&b| u64::from(b) <= cur_ms);
        if idx > 0 {
            let beat = self.beats[idx - 1];
            if u64::from(beat) > prev_ms {
                return Some(beat);
            }
        }
        None
    }

    pub fn sample_bar_channels(
        &self,
        bar_idx: usize,
        bar_count: usize,
        span_ms: u64,
    ) -> Option<(f32, f32, f32, f32)> {
        let map = &self.map;
        let bin_count = map.peaks.len();
        if bar_idx >= bar_count || span_ms == 0 || bin_count == 0 || map.covered_ms == 0 {
            return None;
        }

        let bin_width_ms = if map.bin_width_ms > 0 {
            map.bin_width_ms as f64
        } else {
            map.duration_ms.max(map.covered_ms) as f64 / bin_count as f64
        };
        let edge_ms = |index| index as f64 * span_ms as f64 / bar_count as f64;
        let start = edge_ms(bar_idx) / bin_width_ms;
        let end =
            (edge_ms(bar_idx + 1).min(map.covered_ms as f64) / bin_width_ms).min(bin_count as f64);
        if end <= start {
            return None;
        }

        let mut peak_power = 0.0;
        let mut low = 0.0;
        let mut mid = 0.0;
        let mut high = 0.0;
        for bin in (start.floor() as usize)..(end.ceil() as usize) {
            let overlap = end.min((bin + 1) as f64) - start.max(bin as f64);
            let peak = f64::from(map.peaks[bin]);
            peak_power += overlap * peak * peak;
            low += overlap * f64::from(map.low[bin]);
            mid += overlap * f64::from(map.mid[bin]);
            high += overlap * f64::from(map.high[bin]);
        }
        let covered = end - start;
        let normalized = |value: f64| (value / 255.0).clamp(0.0, 1.0) as f32;
        Some((
            normalized((peak_power / covered).sqrt()),
            normalized(low / covered),
            normalized(mid / covered),
            normalized(high / covered),
        ))
    }

    pub fn sparkline_peaks(&self, count: usize) -> Vec<f32> {
        let span_ms = self.map.duration_ms.max(self.map.covered_ms);
        (0..count)
            .map(|i| {
                self.sample_bar_channels(i, count, span_ms)
                    .map_or(0.0, |sample| sample.0)
            })
            .collect()
    }
}

#[derive(Debug, Default, Clone)]
struct WaveformRuntime {
    last_pos_ms: Option<u64>,
    last_track_id: Option<String>,
    last_section_start: Option<u64>,
    live_bass_baseline: f32,
    prev_live_bass: f32,
    last_live_beat_ms: Option<u64>,
    last_spectrum_at: Option<Instant>,
    last_map_revision: Option<u32>,
    beat_pulse: f32,
    drop_impact: f32,
    beat_serial: u64,
}

impl WaveformRuntime {
    fn reset_for_track(&mut self) {
        self.last_pos_ms = None;
        self.last_track_id = None;
        self.last_section_start = None;
        self.live_bass_baseline = 0.0;
        self.prev_live_bass = 0.0;
        self.last_live_beat_ms = None;
        self.last_map_revision = None;
        self.beat_pulse = 0.0;
        self.drop_impact = 0.0;
    }

    fn clear_transients(&mut self) {
        self.beat_pulse = 0.0;
        self.drop_impact = 0.0;
        self.last_live_beat_ms = None;
        self.live_bass_baseline = 0.0;
        self.prev_live_bass = 0.0;
        self.last_spectrum_at = None;
    }
}

#[derive(Default)]
pub(crate) struct RecommendationVisibility {
    hidden: HashSet<String>,
    pub(crate) refresh: bool,
}

impl RecommendationVisibility {
    fn change(&mut self, id: &str, hidden: bool, in_feed: bool) {
        if hidden {
            if in_feed {
                self.hidden.insert(id.to_owned());
            }
        } else {
            self.hidden.remove(id);
            self.refresh |= !in_feed;
        }
    }

    pub(crate) fn visible(&self, track: &Track) -> bool {
        self.hidden.is_empty() || !self.hidden.contains(&track.id)
    }

    pub(crate) fn tracks<'a>(
        &'a self,
        tracks: &'a [Track],
    ) -> impl Iterator<Item = &'a Track> + Clone {
        tracks.iter().filter(|track| self.visible(track))
    }

    pub(crate) fn count(&self, tracks: &[Track]) -> usize {
        if self.hidden.is_empty() {
            tracks.len()
        } else {
            self.tracks(tracks).count()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RemoteContext {
    account: u64,
    language: u64,
    locale: Locale,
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
    pub(crate) pages: History,
    /// Moves of the listener between music and video that the player has not confirmed yet.
    axis_moves: u32,
    /// The latest change of side this window knows of, see `PlaybackSnapshot::axis_revision`.
    axis_seen: u64,
    pub copilot_open: bool,
    pub palette_open: bool,
    pub settings_open: bool,
    pub shortcuts_open: bool,
    pub queue_open: bool,
    pub hardware_setup_open: bool,
    /// Counts openings of the setup form. A reply from an earlier opening never closes this one.
    pub hardware_setup_session: u64,
    /// One Apply runs at a time. The button stays off until the backend answers.
    pub hardware_setup_applying: bool,
    /// What Home says about the sound on a first start, until it is answered or closed.
    pub(crate) sound_card: Option<SoundCard>,
    pub talk_translate_open: bool,
    pub(crate) talk_translate_generation: u64,
    pub mini_mode: bool,
    pub fullscreen: bool,
    pub focus_mode: bool,
    pub locale: Locale,
    pub visualizer_mode: VisualizerMode,
    saving_stage: Option<rytm_core::StagePreferences>,
    saving_cinema: Option<rytm_core::CinemaPreferences>,
    pub playback: PlaybackSnapshot,
    pub config: AppConfig,
    pub account: AccountStatus,
    pub(crate) auth_generation: u64,
    language_generation: u64,
    pub audio_output: AudioOutputState,
    pub update_status: UpdateStatus,
    pub sleep_timer: SleepTimerStatus,
    pub spectrum: SpectrumFrame,
    pub waveform: Option<Arc<IndexedWaveform>>,
    pub waveform_frame: WaveformFrameSample,
    waveform_runtime: WaveformRuntime,
    pub lyrics: Option<LyricsBundle>,
    pub lyrics_offset: LyricsOffsetState,
    pub lyrics_font_scale: f32,
    pub lyrics_display_mode: LyricsDisplayMode,
    pub focus_lyrics_display_mode: LyricsDisplayMode,
    /// Track id, focus scope (`focus_mode || fullscreen`), and hand-picked display mode.
    pub manual_lyrics_mode_override: Option<(String, bool, LyricsDisplayMode)>,
    /// Only ever the current track's chart. `Ready` without a chart means none is stored.
    pub chord_chart: Option<ChordChartUpdate>,
    pub chord_chart_loading_for: Option<String>,
    chord_chart_transcribe_for: Option<String>,
    chord_chart_generation: u64,
    pub sheetsage_status: Option<SheetSageStatus>,
    pub(crate) sheetsage_probed: bool,
    pub hardware_diagnosis: Option<HardwareDiagnosis>,
    pub hardware_diagnosis_loading: bool,
    pub hardware_diagnosis_error: Option<String>,
    /// Counts loaded diagnoses. The setup form seeds once for each opening, not for each diagnosis.
    pub hardware_diagnosis_revision: u64,
    hardware_diagnosis_generation: u64,
    pub stage_queue_open: bool,
    pub spectrum_peaks: [f32; 64],
    pub spectrum_smooth: [f32; 64],
    pub library_tab: LibraryTab,
    pub library_source: LibrarySource,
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
    /// Shelves from this listener's own history, shown above the feed.
    pub(crate) home_personal: Vec<MusicHomeSection>,
    /// The latest such shelves, until Home can take them in without moving what is on screen.
    pub(crate) home_personal_next: Option<Vec<MusicHomeSection>>,
    pub(crate) recommendation_generation: u64,
    pub(crate) home_visibility: RecommendationVisibility,
    pub(crate) discover_visibility: RecommendationVisibility,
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
    pub(crate) playlist_search_keys: PlaylistSearchKeys,
    pub selected_playlist_id: Option<String>,
    pub selected_playlist: Option<Playlist>,
    pub confirm_delete_playlist_id: Option<String>,
    pub history: Vec<Track>,
    pub stats: Option<ListeningStats>,
    pub cache_summary: Option<CacheSummary>,
    pub cloud_liked: Vec<Track>,
    pub cloud_playlists: Vec<MusicShelfPlaylist>,
    /// The YouTube Music playlist open in the library.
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
    pub(crate) cinema_caption_generation: u64,
    pub cinema_caption_lang: Option<String>,
    pub cinema_prefs: rytm_core::CinemaPreferences,
    pub cinema_caption_vtt: Option<String>,
    pub cinema_quality: String,
    pub cinema_search_query: String,
    pub(crate) cinema_search_status: YtSearchStatus,
    cinema_search_generation: u64,
    pub(crate) cinema_search_context: Option<RemoteContext>,
    pub ai_messages: Vec<AiUiMessage>,
    pub ai_reply_context: Option<String>,
    pub ai_message_seq: u64,
    pub ai_proposals: HashMap<String, ProposalUiState>,
    pub ai_busy: bool,
    pub ai_run_id: Option<String>,
    pub ai_local_busy: bool,
    pub ai_eq_busy: bool,
    pub ai_listening: Option<(String, rytm_core::copilot::EqStatus)>,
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
    pub(crate) yt_home_generation: u64,
    pub(crate) yt_home_reload_pending: bool,
    pub(crate) yt_watch_generation: u64,
    pub yt_home_loading: bool,
    pub yt_watch_loading: bool,
    pub lyrics_loading_for: Option<String>,
    pub lyrics_generation: u64,
    pub last_watch_video_id: Option<String>,
    pub palette_query: String,
    pub(crate) palette_search: PaletteSearch,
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
            pages: History::starting_at(cfg.initial_axis),
            axis_moves: 0,
            axis_seen: 0,
            copilot_open: false,
            palette_open: false,
            settings_open: false,
            shortcuts_open: false,
            queue_open: false,
            hardware_setup_open: false,
            hardware_setup_session: 0,
            hardware_setup_applying: false,
            sound_card: None,
            talk_translate_open: false,
            talk_translate_generation: 0,
            mini_mode: cfg.initial_mini,
            fullscreen: false,
            focus_mode: false,
            locale: Locale::resolve(&config.locale),
            visualizer_mode: config.stage.visualizer,
            saving_stage: None,
            saving_cinema: None,
            playback: PlaybackSnapshot {
                axis: cfg.initial_axis,
                ..Default::default()
            },
            config: config.clone(),
            account: AccountStatus::default(),
            auth_generation: 0,
            language_generation: 0,
            audio_output: AudioOutputState::default(),
            update_status: UpdateStatus::default(),
            sleep_timer: SleepTimerStatus::default(),
            spectrum: SpectrumFrame {
                bands: Vec::new(),
                peak: 0.0,
                position_ms: 0,
            },
            waveform: None,
            waveform_frame: WaveformFrameSample {
                fx_mode: config.waveform_fx_mode,
                ..Default::default()
            },
            waveform_runtime: WaveformRuntime::default(),
            lyrics: None,
            lyrics_offset: LyricsOffsetState::default(),
            lyrics_font_scale: config.stage.font_scale,
            lyrics_display_mode: config.stage.lyrics,
            focus_lyrics_display_mode: config.stage.focus_lyrics,
            manual_lyrics_mode_override: None,
            chord_chart: None,
            chord_chart_loading_for: None,
            chord_chart_transcribe_for: None,
            chord_chart_generation: 0,
            sheetsage_status: None,
            sheetsage_probed: false,
            hardware_diagnosis: None,
            hardware_diagnosis_loading: false,
            hardware_diagnosis_error: None,
            hardware_diagnosis_revision: 0,
            hardware_diagnosis_generation: 0,
            stage_queue_open: true,
            spectrum_peaks: [0.0; 64],
            spectrum_smooth: [0.0; 64],
            library_tab: LibraryTab::Liked,
            library_source: LibrarySource::Device,
            settings_tab: SettingsTab::General,
            copilot_tab: CopilotTab::Samples,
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
            home_personal: Vec::new(),
            home_personal_next: None,
            recommendation_generation: 0,
            home_visibility: Default::default(),
            discover_visibility: Default::default(),
            charts: None,
            discover: None,
            mixes: Vec::new(),
            explore_country: "JP".to_string(),
            explore_genre: None,
            explore_genre_params: None,
            discover_mode: "unheard_radar".to_string(),
            discover_mood: None,
            discover_new_artists: false,
            discover_reroll: 0,
            liked: Vec::new(),
            playlists: Vec::new(),
            playlist_search_keys: PlaylistSearchKeys::default(),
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
            cinema_caption_generation: 0,
            cinema_caption_lang: None,
            cinema_prefs: config.cinema,
            cinema_caption_vtt: None,
            cinema_quality: config.video_preferred_quality.clone(),
            cinema_search_query: String::new(),
            cinema_search_status: YtSearchStatus::Ready,
            cinema_search_generation: 0,
            cinema_search_context: None,
            ai_messages: Vec::new(),
            ai_reply_context: None,
            ai_message_seq: 0,
            ai_proposals: HashMap::new(),
            ai_busy: false,
            ai_run_id: None,
            ai_local_busy: false,
            ai_eq_busy: false,
            ai_listening: None,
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
            yt_home_generation: 0,
            yt_home_reload_pending: false,
            yt_watch_generation: 0,
            yt_home_loading: false,
            yt_watch_loading: false,
            lyrics_loading_for: None,
            lyrics_generation: 0,
            last_watch_video_id: None,
            palette_query: String::new(),
            palette_search: PaletteSearch::default(),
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

    pub(crate) fn begin_video_search(&mut self, query: &str) -> u64 {
        self.cinema_search_generation = self.cinema_search_generation.wrapping_add(1);
        self.cinema_search_context = Some(self.remote_context());
        self.cinema_search_query = query.to_owned();
        self.yt_search_results.clear();
        self.cinema_search_status = if query.is_empty() {
            YtSearchStatus::Ready
        } else {
            YtSearchStatus::Loading
        };
        self.cinema_search_generation
    }

    pub(crate) fn finish_video_search(
        &mut self,
        generation: u64,
        results: Option<Vec<VideoItem>>,
    ) -> bool {
        if self.cinema_search_generation != generation
            || self.cinema_search_context != Some(self.remote_context())
            || self.cinema_search_status != YtSearchStatus::Loading
        {
            return false;
        }
        self.cinema_search_status = if let Some(results) = results {
            self.yt_search_results = results;
            YtSearchStatus::Ready
        } else {
            YtSearchStatus::Failed
        };
        true
    }

    pub fn is_loading_any(&self) -> bool {
        matches!(self.playback.status, PlaybackStatus::Loading)
            || self.home_loading
            || self.explore_loading
            || self.discover_loading
            || self.library_loading
            || self.yt_home_loading
            || self.yt_watch_loading
            || self.cinema_search_status == YtSearchStatus::Loading
            || self.lyrics_loading_for.is_some()
            || self.ai_busy
    }

    /// Records a like on every copy of the song that is on a page, so all its hearts agree.
    pub(crate) fn mark_liked(&mut self, id: &str, liked: bool) {
        let mark = |tracks: &mut [Track]| {
            for track in tracks.iter_mut().filter(|track| track.id == id) {
                track.is_liked = liked;
            }
        };
        mark(self.playback.current_track.as_mut_slice());
        for list in [
            &mut self.playback.queue.items,
            &mut self.liked,
            &mut self.history,
            &mut self.cloud_liked,
            &mut self.cloud_history,
        ] {
            mark(list);
        }
        for playlist in self.playlists.iter_mut().chain(&mut self.selected_playlist) {
            mark(&mut playlist.tracks);
        }
        if let Some(home) = &mut self.home {
            mark(&mut home.quick_picks);
        }
        let feed = self.home.iter_mut().flat_map(|home| &mut home.sections);
        let personal = self
            .home_personal
            .iter_mut()
            .chain(self.home_personal_next.iter_mut().flatten());
        for shelf in feed.chain(personal) {
            mark(&mut shelf.items);
        }
        for pick in self.discover.iter_mut().flat_map(|feed| &mut feed.tracks) {
            mark(std::slice::from_mut(&mut pick.track));
        }
        if let Some(charts) = &mut self.charts {
            mark(&mut charts.top_tracks);
        }
        self.palette_search.mark_liked(id, liked);
        self.pages.mark_liked(id, liked);
    }

    /// Shows a library page. The other pages then open with the same source.
    pub(crate) fn show_library_tab(&mut self, tab: LibraryTab) {
        self.library_source = tab.source().unwrap_or(self.library_source);
        self.library_tab = tab;
        self.music_view = MusicView::Library;
    }

    pub fn close_popovers(&mut self) {
        self.theme_popover_open = false;
        self.account_popover_open = false;
        self.speed_popover_open = false;
        self.sleep_popover_open = false;
    }

    pub(crate) fn loading_indicator_visible(&self) -> bool {
        if matches!(self.playback.status, PlaybackStatus::Loading)
            || (self.hardware_setup_open && self.hardware_diagnosis_loading)
        {
            return true;
        }
        if self.mini_mode {
            return false;
        }
        if self.ai_busy && self.copilot_open {
            return true;
        }
        match self.axis {
            AppAxis::Music => match self.music_view {
                MusicView::Home => {
                    self.home_loading
                        && self.home.is_none()
                        && self.playback.current_track.is_none()
                }
                MusicView::Explore => self.explore_loading,
                MusicView::Discover => self.discover_loading,
                MusicView::Library => self.library_loading,
                MusicView::Stage => self.lyrics_loading_for.is_some(),
                MusicView::Artist | MusicView::Album => self.pages.page_loading(),
                MusicView::Eq | MusicView::Search => false,
            },
            AppAxis::YouTube => match self.yt_view {
                YtView::Home => self.yt_home_loading,
                YtView::Cinema => self.yt_watch_loading,
                YtView::Search => self.cinema_search_status == YtSearchStatus::Loading,
                YtView::WatchLater | YtView::Subscriptions => false,
            },
        }
    }

    pub(crate) fn recent_spectrum(&self) -> Option<&[f32]> {
        (!self.spectrum.bands.is_empty()
            && self
                .waveform_runtime
                .last_spectrum_at
                .is_some_and(|ts| ts.elapsed() <= Duration::from_millis(LIVE_SPECTRUM_STALE_MS)))
        .then_some(&self.spectrum.bands)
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

    pub fn effective_waveform_fx(&self, reduce_motion: bool) -> WaveformFxMode {
        if reduce_motion {
            WaveformFxMode::Off
        } else {
            self.config.waveform_fx_mode
        }
    }

    pub fn clear_waveform_transients(&mut self) {
        self.waveform_runtime.clear_transients();
        self.waveform_frame.beat_pulse = 0.0;
        self.waveform_frame.drop_impact = 0.0;
        self.waveform_frame.energy = 0.0;
        self.waveform_frame.bass = 0.0;
        self.waveform_frame.mid = 0.0;
        self.waveform_frame.high = 0.0;
        self.waveform_frame.vocal = 0.0;
    }

    pub(crate) fn seed_waveform_seek(&mut self, pos_ms: u64) {
        self.waveform_runtime.beat_pulse = 0.0;
        self.waveform_runtime.drop_impact = 0.0;
        self.waveform_runtime.last_live_beat_ms = None;
        self.waveform_runtime.last_pos_ms = Some(pos_ms);
        let section = self.waveform.as_ref().and_then(|wf| wf.section_at(pos_ms));
        self.waveform_runtime.last_section_start = section.map(|s| s.start_ms);
        self.waveform_frame.position_ms = pos_ms;
        self.waveform_frame.beat_pulse = 0.0;
        self.waveform_frame.drop_impact = 0.0;
        self.waveform_frame.section_kind = section.map(|s| s.kind);
        self.waveform_frame.is_climax = section.is_some_and(|s| is_climax_kind(s.kind));
        self.waveform_frame.next_drop_ms = self
            .waveform
            .as_ref()
            .and_then(|wf| wf.next_fx_peak_after(pos_ms))
            .map(|target| target.saturating_sub(pos_ms));
    }

    pub(crate) fn climax_seek_end_ms(&self) -> u64 {
        let duration = match self.playback.duration_ms {
            0 => u64::MAX,
            duration => duration,
        };
        self.playback.ab_loop.map_or(duration, |(start, end)| {
            if end > start {
                duration.min(end)
            } else {
                duration
            }
        })
    }

    pub(crate) fn next_climax_jump(&self) -> Option<&WaveformSection> {
        let track = self.playback.current_track.as_ref()?;
        let wf = self.waveform.as_ref()?;
        if self.playback.axis != AppAxis::Music || wf.track_id != track.id {
            return None;
        }
        wf.next_climax_jump(self.playback_position_ms(), self.climax_seek_end_ms())
    }

    pub fn apply_waveform_update(&mut self, mut update: WaveformUpdate) -> bool {
        if !is_valid_waveform_track_id(&update.track_id) {
            return false;
        }
        update.map.sanitize();

        if self.playback.axis != AppAxis::Music
            || self
                .playback
                .current_track
                .as_ref()
                .is_none_or(|t| t.id != update.track_id)
        {
            return false;
        }

        if let Some(existing) = self.waveform.as_ref()
            && existing.track_id == update.track_id
            && existing.map.version == WAVEFORM_VERSION
            && update.map.version != WAVEFORM_VERSION
        {
            return false;
        }

        if let Some(existing) = self.waveform.as_ref()
            && existing.track_id == update.track_id
            && (existing.map.version == WAVEFORM_VERSION || update.map.version != WAVEFORM_VERSION)
        {
            match (
                existing.playback_epoch.as_deref(),
                update.playback_epoch.as_deref(),
            ) {
                (Some(cur_epoch), Some(new_epoch)) => {
                    if epoch_is_older(new_epoch, cur_epoch) {
                        return false;
                    }
                    if cur_epoch == new_epoch {
                        if existing.map.is_complete {
                            if !update.map.is_complete
                                || update.map.revision < existing.map.revision
                                || (update.map.revision == existing.map.revision
                                    && existing.map == update.map)
                            {
                                return false;
                            }
                        } else if !update.map.is_complete
                            && (update.map.revision < existing.map.revision
                                || (update.map.revision == existing.map.revision
                                    && update.map.covered_ms <= existing.map.covered_ms
                                    && existing.map == update.map))
                        {
                            return false;
                        }
                    }
                }
                (Some(_), None) => {
                    if existing.map.is_complete
                        || (!update.map.is_complete
                            && (update.map.revision < existing.map.revision
                                || update.map.covered_ms <= existing.map.covered_ms))
                    {
                        return false;
                    }
                }
                (None, None) => {
                    if existing.map.is_complete {
                        if !update.map.is_complete
                            || update.map.revision < existing.map.revision
                            || (update.map.revision == existing.map.revision
                                && existing.map == update.map)
                        {
                            return false;
                        }
                    } else if !update.map.is_complete
                        && (update.map.revision < existing.map.revision
                            || (update.map.revision == existing.map.revision
                                && update.map.covered_ms <= existing.map.covered_ms
                                && existing.map == update.map))
                    {
                        return false;
                    }
                }
                (None, Some(_)) => {
                    if existing.map.is_complete
                        && !update.map.is_complete
                        && update.map.revision <= existing.map.revision
                    {
                        return false;
                    }
                }
            }
        }

        let indexed = Arc::new(IndexedWaveform::from_update(update));
        let pos_ms = self.playback_position_ms();
        let section = indexed.section_at(pos_ms);

        // Seed runtime anchors so installing a late map never triggers a false beat or drop burst.
        self.waveform_runtime.last_pos_ms = Some(pos_ms);
        self.waveform_runtime.last_track_id = Some(indexed.track_id.clone());
        self.waveform_runtime.last_section_start = section.map(|s| s.start_ms);
        self.waveform_runtime.last_map_revision = Some(indexed.map.revision);

        self.waveform_frame.position_ms = pos_ms;
        self.waveform_frame.has_waveform = true;
        self.waveform_frame.section_kind = section.map(|s| s.kind);
        self.waveform_frame.is_climax = section.is_some_and(|s| is_climax_kind(s.kind));
        self.waveform_frame.next_drop_ms = indexed
            .next_fx_peak_after(pos_ms)
            .map(|target| target.saturating_sub(pos_ms));
        self.waveform = Some(indexed);
        true
    }

    pub fn step_waveform_frame(&mut self, dt_secs: f32, reduce_motion: bool) {
        let dt_secs = if dt_secs.is_finite() {
            dt_secs.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let dt_ms = dt_secs * 1_000.0;
        let fx_mode = self.effective_waveform_fx(reduce_motion);
        let playing = self.playback.status == PlaybackStatus::Playing;
        let pos_ms = self.playback_position_ms();
        let active_track_id = self.playback.current_track.as_ref().map(|t| t.id.as_str());

        let waveform = self
            .waveform
            .as_ref()
            .filter(|wf| active_track_id.is_none_or(|id| wf.track_id == id))
            .cloned();
        let has_waveform = waveform.is_some();

        let section = waveform.as_deref().and_then(|wf| wf.section_at(pos_ms));
        let section_kind = section.map(|s| s.kind);
        let is_climax = section.is_some_and(|s| is_climax_kind(s.kind));
        let next_drop_ms = waveform
            .as_deref()
            .and_then(|wf| wf.next_fx_peak_after(pos_ms))
            .map(|target| target.saturating_sub(pos_ms));

        let cur_track_key =
            active_track_id.or_else(|| waveform.as_deref().map(|w| w.track_id.as_str()));
        let track_changed = cur_track_key != self.waveform_runtime.last_track_id.as_deref();
        let prev_pos_ms = self.waveform_runtime.last_pos_ms;
        let large_seek =
            prev_pos_ms.is_none_or(|prev| pos_ms < prev || pos_ms.saturating_sub(prev) > 500);
        let discontinuity = track_changed || large_seek;

        let live_fft = if playing && self.recent_spectrum().is_some() {
            let bass = mean_spectrum_band(&self.spectrum.bands, 0, 20);
            let mid = mean_spectrum_band(&self.spectrum.bands, 20, 46);
            let high = mean_spectrum_band(&self.spectrum.bands, 46, 64);
            let vocal = mean_spectrum_band(&self.spectrum.bands, 27, 46);
            let energy = sanitize_unit(self.spectrum.peak)
                .max((bass * 0.45 + mid * 0.35 + high * 0.20).clamp(0.0, 1.0));
            Some((energy, bass, mid, high, vocal))
        } else {
            None
        };

        let map_sample = waveform
            .as_deref()
            .and_then(|wf| wf.sample_channels(pos_ms));

        let (energy, bass, mid, high, vocal) = match (map_sample, live_fft) {
            (Some((mp, ml, mm, mh, mv)), Some((lp, ll, lm, lh, lv))) => (
                sanitize_unit(0.75 * mp + 0.25 * lp),
                sanitize_unit(0.75 * ml + 0.25 * ll),
                sanitize_unit(0.75 * mm + 0.25 * lm),
                sanitize_unit(0.75 * mh + 0.25 * lh),
                sanitize_unit(0.75 * mv + 0.25 * lv),
            ),
            (Some((mp, ml, mm, mh, mv)), None) => (
                sanitize_unit(mp),
                sanitize_unit(ml),
                sanitize_unit(mm),
                sanitize_unit(mh),
                sanitize_unit(mv),
            ),
            (None, Some(live)) => live,
            (None, None) => (0.0, 0.0, 0.0, 0.0, 0.0),
        };

        if discontinuity {
            let next_track_id = track_changed.then(|| cur_track_key.map(str::to_string));
            self.waveform_runtime.beat_pulse = 0.0;
            self.waveform_runtime.drop_impact = 0.0;
            self.waveform_runtime.last_live_beat_ms = None;
            if let Some(next_track_id) = next_track_id {
                self.waveform_runtime.live_bass_baseline = 0.0;
                self.waveform_runtime.prev_live_bass = 0.0;
                self.waveform_runtime.last_map_revision = waveform.as_ref().map(|w| w.map.revision);
                self.waveform_runtime.last_track_id = next_track_id;
            }
            self.waveform_runtime.last_pos_ms = Some(pos_ms);
            self.waveform_runtime.last_section_start = section.map(|s| s.start_ms);
        } else if !playing || fx_mode == WaveformFxMode::Off {
            self.waveform_runtime.beat_pulse = 0.0;
            self.waveform_runtime.drop_impact = 0.0;
            self.waveform_runtime.last_pos_ms = Some(pos_ms);
            self.waveform_runtime.last_section_start = section.map(|s| s.start_ms);
        } else {
            let prev_ms = prev_pos_ms.unwrap_or(pos_ms);

            if dt_ms > 0.0 {
                self.waveform_runtime.beat_pulse *= (-dt_ms / BEAT_PULSE_TAU_MS).exp();
                if self.waveform_runtime.beat_pulse < 0.001 {
                    self.waveform_runtime.beat_pulse = 0.0;
                }
                self.waveform_runtime.drop_impact *= (-dt_ms / DROP_IMPACT_TAU_MS).exp();
                if self.waveform_runtime.drop_impact < 0.001 {
                    self.waveform_runtime.drop_impact = 0.0;
                }
            }

            // Beat acceptance priority: mapped beat_times_ms -> BPM phase grid -> live bass onset.
            let mapped_beats = waveform.as_deref().is_some_and(|wf| !wf.beats.is_empty());
            let mapped_bpm = waveform
                .as_deref()
                .and_then(|wf| wf.map.bpm.filter(|b| b.is_finite() && *b >= 30.0));

            if mapped_beats {
                if let Some(wf) = waveform.as_deref()
                    && let Some(beat_ms) = wf.latest_beat_in_window(prev_ms, pos_ms)
                {
                    let age_ms = pos_ms.saturating_sub(u64::from(beat_ms)) as f32;
                    let env = (-age_ms / BEAT_PULSE_TAU_MS).exp().clamp(0.0, 1.0);
                    self.waveform_runtime.beat_serial =
                        self.waveform_runtime.beat_serial.saturating_add(1);
                    self.waveform_runtime.beat_pulse = self.waveform_runtime.beat_pulse.max(env);
                }
            } else if let Some(bpm) = mapped_bpm {
                if pos_ms > prev_ms
                    && let Some(wf) = waveform.as_deref()
                {
                    let period_ms = 60_000.0 / f64::from(bpm);
                    let offset_ms = f64::from(wf.map.beat_offset_ms);
                    if (pos_ms as f64) >= offset_ms {
                        let k_cur = ((pos_ms as f64 - offset_ms) / period_ms).floor() as i64;
                        let k_prev = if (prev_ms as f64) < offset_ms {
                            -1
                        } else {
                            ((prev_ms as f64 - offset_ms) / period_ms).floor() as i64
                        };
                        if k_cur > k_prev && k_cur >= 0 {
                            let beat_ms = offset_ms + (k_cur as f64) * period_ms;
                            let age_ms = (pos_ms as f64 - beat_ms).max(0.0) as f32;
                            let env = (-age_ms / BEAT_PULSE_TAU_MS).exp().clamp(0.0, 1.0);
                            self.waveform_runtime.beat_serial =
                                self.waveform_runtime.beat_serial.saturating_add(1);
                            self.waveform_runtime.beat_pulse =
                                self.waveform_runtime.beat_pulse.max(env);
                        }
                    }
                }
            } else if let Some((_, live_bass, _, _, _)) = live_fft {
                let rise = live_bass - self.waveform_runtime.prev_live_bass;
                let above_base = live_bass - self.waveform_runtime.live_bass_baseline;
                let refractory_ok = self
                    .waveform_runtime
                    .last_live_beat_ms
                    .is_none_or(|last| pos_ms.saturating_sub(last) >= LIVE_BEAT_REFRACTORY_MS);
                if rise > 0.06 && above_base > 0.10 && refractory_ok {
                    self.waveform_runtime.beat_serial =
                        self.waveform_runtime.beat_serial.saturating_add(1);
                    self.waveform_runtime.beat_pulse = 1.0;
                    self.waveform_runtime.last_live_beat_ms = Some(pos_ms);
                }
            }

            if let Some((_, live_bass, _, _, _)) = live_fft {
                let alpha = (dt_secs * 2.5).clamp(0.02, 0.25);
                self.waveform_runtime.live_bass_baseline +=
                    (live_bass - self.waveform_runtime.live_bass_baseline) * alpha;
                self.waveform_runtime.prev_live_bass = live_bass;
            }

            let cur_section_start = section.map(|s| s.start_ms);
            if let Some(sec) = section
                && cur_section_start != self.waveform_runtime.last_section_start
                && prev_ms < sec.start_ms
                && pos_ms >= sec.start_ms
                && fx_mode == WaveformFxMode::Dynamic
                && let Some(impact) = drop_impact_for_section(sec)
            {
                self.waveform_runtime.drop_impact = self.waveform_runtime.drop_impact.max(impact);
            }

            self.waveform_runtime.last_section_start = cur_section_start;
            self.waveform_runtime.last_pos_ms = Some(pos_ms);
        }

        let (beat_pulse, drop_impact) = if !playing || fx_mode == WaveformFxMode::Off {
            (0.0, 0.0)
        } else if fx_mode == WaveformFxMode::Subtle {
            (
                (self.waveform_runtime.beat_pulse * 0.35).clamp(0.0, 1.0),
                0.0,
            )
        } else {
            (
                self.waveform_runtime.beat_pulse.clamp(0.0, 1.0),
                self.waveform_runtime.drop_impact.clamp(0.0, 1.0),
            )
        };

        self.waveform_frame = WaveformFrameSample {
            position_ms: pos_ms,
            energy,
            bass,
            mid,
            high,
            vocal,
            beat_pulse,
            drop_impact,
            beat_serial: self.waveform_runtime.beat_serial,
            section_kind,
            is_climax,
            next_drop_ms,
            has_waveform,
            fx_mode,
        };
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

    pub(crate) fn remote_context(&self) -> RemoteContext {
        RemoteContext {
            account: self.auth_generation,
            language: self.language_generation,
            locale: self.locale,
        }
    }

    /// The listener goes to `axis`. Until the player confirms it, its messages are about the
    /// side they came from.
    pub(crate) fn begin_axis_move(&mut self, axis: AppAxis) {
        self.axis = axis;
        self.axis_moves += 1;
    }

    /// The player answered the move: with the count it gave it, or not at all.
    pub(crate) fn finish_axis_move(&mut self, revision: Option<u64>) {
        self.axis_moves = self.axis_moves.saturating_sub(1);
        self.axis_seen = self.axis_seen.max(revision.unwrap_or_default());
    }

    pub(crate) fn cloud_playlist(&self) -> Option<&Playlist> {
        self.pages
            .cloud_selection()?
            .playlist(self.remote_context())
    }

    pub(crate) fn reset_yt_home(&mut self, hide_shorts: bool) {
        self.cinema_hide_shorts = hide_shorts;
        self.yt_home_generation = self.yt_home_generation.wrapping_add(1);
        self.yt_home_reload_pending = true;
        self.yt_home_loading = false;
        self.yt_home = None;
    }

    pub(crate) fn begin_watch_visit(&mut self) {
        self.yt_watch_generation = self.yt_watch_generation.wrapping_add(1);
        self.last_watch_video_id = None;
        self.yt_watch_loading = false;
    }

    pub fn set_config(&mut self, config: AppConfig) {
        if self.config.hide_shorts != config.hide_shorts {
            self.reset_yt_home(config.hide_shorts);
        }
        let old = &self.config.talk_translate;
        let new = &config.talk_translate;
        if old.endpoint != new.endpoint
            || old.target_lang != new.target_lang
            || old.easy_japanese != new.easy_japanese
        {
            self.talk_translate_generation = self.talk_translate_generation.wrapping_add(1);
        }
        let locale = Locale::resolve(&config.locale);
        if self.locale != locale {
            self.language_generation = self.language_generation.wrapping_add(1);
            self.locale = locale;
            self.recommendation_generation = self.recommendation_generation.wrapping_add(1);
            self.charts = None;
            self.mixes.clear();
            self.explore_loading = false;
            self.discover = None;
            self.discover_loading = false;
        }
        if config.waveform_fx_mode == WaveformFxMode::Off {
            self.clear_waveform_transients();
        }
        self.waveform_frame.fx_mode = config.waveform_fx_mode;
        self.config = config;
        if self.saving_stage.is_none() {
            self.restore_stage();
        }
        if self.saving_cinema.is_none() {
            self.cinema_prefs = self.config.cinema;
        }
    }

    pub(crate) fn apply_auth_change(&mut self, account: AccountStatus) {
        self.auth_generation = self.auth_generation.wrapping_add(1);
        self.recommendation_generation = self.recommendation_generation.wrapping_add(1);
        self.home = None;
        self.discover = None;
        self.charts = None;
        self.mixes.clear();
        self.explore_loading = false;
        self.discover_loading = false;
        self.home_visibility = Default::default();
        self.discover_visibility = Default::default();
        self.account = account;
        self.cloud_liked.clear();
        self.cloud_playlists.clear();
        self.cloud_history.clear();
        self.yt_subs.clear();
        self.yt_watch_later.clear();
    }

    pub fn set_playback(&mut self, snapshot: PlaybackSnapshot) {
        let was_playing = self.playback.status == PlaybackStatus::Playing;
        let current_predicted = self.playback_position_ms();
        let prev_track_id = self
            .playback
            .current_track
            .as_ref()
            .map(|track| track.id.as_str());
        let next_track_id = snapshot
            .current_track
            .as_ref()
            .map(|track| track.id.as_str());
        let track_changed = prev_track_id != next_track_id;
        let video_changed = self.playback.current_video.as_ref().map(|video| &video.id)
            != snapshot.current_video.as_ref().map(|video| &video.id);
        let media_changed = self.playback.audio_media_id != snapshot.audio_media_id
            || track_changed
            || video_changed;
        if track_changed
            || self
                .waveform
                .as_ref()
                .is_some_and(|wf| next_track_id.is_some_and(|id| wf.track_id != id))
        {
            self.waveform = None;
            self.waveform_runtime.reset_for_track();
            self.waveform_frame = WaveformFrameSample {
                position_ms: snapshot.position_ms,
                beat_serial: self.waveform_runtime.beat_serial,
                fx_mode: self.config.waveform_fx_mode,
                ..Default::default()
            };
        }
        if track_changed || video_changed {
            // Letting go would move the new song to a place that was meant in the old one.
            self.scrub_dragging = false;
        }
        if media_changed {
            self.cinema_caption_generation = self.cinema_caption_generation.wrapping_add(1);
            self.begin_watch_visit();
            self.lyrics = None;
            self.lyrics_generation = self.lyrics_generation.wrapping_add(1);
            self.lyrics_loading_for = None;
            self.lyrics_offset.reset_for_track();
            if track_changed {
                self.manual_lyrics_mode_override = None;
                self.chord_chart = None;
                self.chord_chart_loading_for = None;
                self.chord_chart_transcribe_for = None;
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
        let large_seek = !track_changed
            && (snapshot.position_ms < current_predicted
                || snapshot.position_ms.saturating_sub(current_predicted) > 500);
        let seek_or_reset = media_changed
            || snapshot.status != PlaybackStatus::Playing
            || !was_playing
            || snapshot.position_ms.abs_diff(current_predicted) > 200;
        if seek_or_reset {
            self.clock_anchor_ms = snapshot.position_ms;
            self.clock_anchor_at = now;
        }
        if !track_changed && large_seek {
            self.seed_waveform_seek(snapshot.position_ms);
        }
        if was_playing && snapshot.status != PlaybackStatus::Playing {
            self.clear_waveform_transients();
        }
        // Something else moved the player: the `ryt` command, Copilot, a song started from here.
        if self.axis_moves == 0 && snapshot.axis_revision > self.axis_seen {
            self.axis_seen = snapshot.axis_revision;
            self.axis = snapshot.axis;
            if snapshot.axis == AppAxis::YouTube && snapshot.current_video.is_some() {
                self.yt_view = YtView::Cinema;
            }
        }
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

    fn restore_stage(&mut self) {
        let stage = self.config.stage;
        self.visualizer_mode = stage.visualizer;
        self.lyrics_display_mode = stage.lyrics;
        self.focus_lyrics_display_mode = stage.focus_lyrics;
        self.lyrics_font_scale = stage.font_scale;
    }

    fn stage_preferences(&self) -> rytm_core::StagePreferences {
        rytm_core::StagePreferences {
            visualizer: self.visualizer_mode,
            lyrics: self.lyrics_display_mode,
            focus_lyrics: self.focus_lyrics_display_mode,
            font_scale: self.lyrics_font_scale,
        }
    }

    pub(crate) fn begin_stage_write(&mut self) -> Option<rytm_core::StagePreferences> {
        let desired = self.stage_preferences();
        if self.saving_stage.is_some() || desired == self.config.stage {
            return None;
        }
        self.saving_stage = Some(desired);
        Some(desired)
    }

    pub(crate) fn finish_stage_write(&mut self, saved: Option<rytm_core::StagePreferences>) {
        let submitted = self.saving_stage.take();
        if let Some(saved) = saved {
            self.config.stage = saved;
        }
        if submitted == Some(self.stage_preferences()) {
            self.restore_stage();
        }
    }

    /// The Cinema preferences to save, when they differ from the saved ones and no save is out.
    pub(crate) fn begin_cinema_write(&mut self) -> Option<rytm_core::CinemaPreferences> {
        let desired = self.cinema_prefs;
        if self.saving_cinema.is_some() || desired == self.config.cinema {
            return None;
        }
        self.saving_cinema = Some(desired);
        Some(desired)
    }

    /// `saved` is what the backend stored, or `None` when the save failed. A choice made while
    /// the save was out is kept for the next save.
    pub(crate) fn finish_cinema_write(&mut self, saved: Option<rytm_core::CinemaPreferences>) {
        let submitted = self.saving_cinema.take();
        if let Some(saved) = saved {
            self.config.cinema = saved;
        }
        if submitted == Some(self.cinema_prefs) {
            self.cinema_prefs = self.config.cinema;
        }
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

    pub fn effective_lyrics_display_mode(
        &self,
        has_timed_lyrics: bool,
        lyrics_missing_or_inst: bool,
    ) -> LyricsDisplayMode {
        let kinetic_or_calm = |mode| match mode {
            LyricsDisplayMode::Kinetic if !has_timed_lyrics => LyricsDisplayMode::Calm,
            mode => mode,
        };
        let in_focus = self.focus_mode || self.fullscreen;
        if let Some((id, override_focus, mode)) = &self.manual_lyrics_mode_override
            && *override_focus == in_focus
            && self
                .playback
                .current_track
                .as_ref()
                .is_some_and(|track| &track.id == id)
        {
            return kinetic_or_calm(*mode);
        }
        let chart_stands_in = (self.config.sheetsage.enabled
            && self.config.sheetsage.auto_switch_no_lyrics)
            || self
                .chord_chart
                .as_ref()
                .is_some_and(|update| update.chart.is_some());
        if lyrics_missing_or_inst && chart_stands_in {
            return LyricsDisplayMode::ChordChart;
        }
        kinetic_or_calm(self.active_lyrics_display_mode())
    }

    /// Whether to ask the backend for the current track's chart. An answer of "none stored" is
    /// asked about once more when a transcription becomes wanted.
    pub(crate) fn chord_chart_request_needed(&self, track_id: &str, transcribe: bool) -> bool {
        if self.chord_chart_loading_for.as_deref() == Some(track_id) {
            return false;
        }
        match self
            .chord_chart
            .as_ref()
            .filter(|update| update.track_id == track_id)
        {
            None => true,
            Some(update) => {
                transcribe
                    && update.stage == ChordChartJobStage::Ready
                    && update.chart.is_none()
                    && self.chord_chart_transcribe_for.as_deref() != Some(track_id)
            }
        }
    }

    pub(crate) fn begin_chord_chart_request(&mut self, track_id: &str, transcribe: bool) -> u64 {
        self.chord_chart_generation = self.chord_chart_generation.wrapping_add(1);
        self.chord_chart_loading_for = Some(track_id.to_owned());
        if transcribe && self.config.sheetsage.enabled {
            self.chord_chart_transcribe_for = Some(track_id.to_owned());
        }
        self.chord_chart_generation
    }

    /// Stores the answer to `begin_chord_chart_request`. An answer that a newer request or a
    /// `ChordChartUpdated` event has overtaken is kept only when it carries a finished chart,
    /// and no answer replaces a finished chart with less.
    pub(crate) fn finish_chord_chart_request(
        &mut self,
        track_id: &str,
        generation: u64,
        answer: Result<Option<ChordChartUpdate>, String>,
    ) {
        let latest = generation == self.chord_chart_generation;
        if latest {
            self.chord_chart_loading_for = None;
        }
        if self
            .playback
            .current_track
            .as_ref()
            .is_none_or(|track| track.id != track_id)
        {
            return;
        }
        let stored = self
            .chord_chart
            .as_ref()
            .filter(|update| update.track_id == track_id);
        let has_chart = stored.is_some_and(|update| update.chart.is_some());
        let without_chart = |stage, message| ChordChartUpdate {
            track_id: track_id.to_owned(),
            stage,
            message,
            chart: None,
        };
        let next = match answer {
            Ok(Some(update)) if update.track_id == track_id => {
                if update.chart.is_none() && (!latest || has_chart) {
                    return;
                }
                update
            }
            Ok(_) if latest && stored.is_none() => without_chart(ChordChartJobStage::Ready, None),
            Err(error) if latest && !has_chart => {
                without_chart(ChordChartJobStage::Failed, Some(error))
            }
            _ => return,
        };
        self.chord_chart = Some(next);
    }

    pub(crate) fn begin_hardware_diagnosis(&mut self) -> u64 {
        self.hardware_diagnosis_generation = self.hardware_diagnosis_generation.wrapping_add(1);
        self.hardware_diagnosis_loading = true;
        self.hardware_diagnosis_error = None;
        self.hardware_diagnosis_generation
    }

    /// Stores the answer to `begin_hardware_diagnosis`. A newer request overtakes an older
    /// answer, which is dropped. A failure keeps the last good diagnosis on screen.
    pub(crate) fn finish_hardware_diagnosis(
        &mut self,
        generation: u64,
        answer: Result<HardwareDiagnosis, String>,
    ) -> bool {
        if generation != self.hardware_diagnosis_generation {
            return false;
        }
        self.hardware_diagnosis_loading = false;
        match answer {
            Ok(diagnosis) => {
                self.hardware_diagnosis = Some(diagnosis);
                self.hardware_diagnosis_error = None;
                self.hardware_diagnosis_revision = self.hardware_diagnosis_revision.wrapping_add(1);
            }
            Err(error) => self.hardware_diagnosis_error = Some(error),
        }
        true
    }

    /// Starts an Apply and names the opening of the form it belongs to. It is `None` while
    /// another Apply is still running.
    pub(crate) fn begin_hardware_setup_apply(&mut self) -> Option<u64> {
        if self.hardware_setup_applying {
            return None;
        }
        self.hardware_setup_applying = true;
        Some(self.hardware_setup_session)
    }

    /// Ends an Apply. It returns whether the form is still the opening the Apply began in, so
    /// an earlier Apply never closes a form that was opened again.
    pub(crate) fn finish_hardware_setup_apply(&mut self, session: u64) -> bool {
        self.hardware_setup_applying = false;
        self.hardware_setup_session == session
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

    pub(crate) fn push_ai(&mut self, message: AiUiMessage) {
        self.ai_message_seq = self.ai_message_seq.wrapping_add(1);
        if self.ai_messages.len() >= 256 {
            let oldest = self.ai_messages.remove(0);
            if let Some(step) = oldest.step
                && let Some(id) = step["proposal"]["proposal_id"].as_str()
            {
                self.ai_proposals.remove(id);
            }
        }
        self.ai_messages.push(message);
    }

    pub(crate) fn update_eq_card(&mut self, id: &str, status: Value) {
        use rytm_core::copilot::EqStatus;
        let Ok(next) = serde_json::from_value::<EqStatus>(status.clone()) else {
            return;
        };
        if let Some(step) = self
            .ai_messages
            .iter_mut()
            .rev()
            .filter_map(|m| m.step.as_mut())
            .find(|step| step["kind"] == "eq_offer" && step["eq"]["id"] == id)
        {
            match (step["status"].as_str(), next) {
                (Some("saved"), EqStatus::Expired) => {
                    step["undo_expired"] = true.into();
                    return;
                }
                (Some("saved"), EqStatus::Undone) => {}
                (Some("expired" | "undone" | "saved"), _) => return,
                _ => {}
            }
            step["status"] = status;
        }
        if matches!(next, EqStatus::Preview | EqStatus::Track) {
            self.ai_listening = Some((id.into(), next));
        } else if self
            .ai_listening
            .as_ref()
            .is_some_and(|(active, _)| active == id)
        {
            self.ai_listening = None;
        }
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
                self.waveform_runtime.last_spectrum_at = Some(Instant::now());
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
            WsEvent::Auth(account) => self.apply_auth_change(account),
            WsEvent::RecommendationsInvalidated => {
                self.recommendation_generation = self.recommendation_generation.wrapping_add(1);
                self.home_visibility.refresh = true;
                self.discover_visibility.refresh = true;
            }
            WsEvent::RecommendationChanged { track, hidden } => {
                self.recommendation_generation = self.recommendation_generation.wrapping_add(1);
                if let Some(home) = &self.home {
                    let personal = self
                        .home_personal
                        .iter()
                        .chain(self.home_personal_next.iter().flatten());
                    let available = home
                        .quick_picks
                        .iter()
                        .chain(
                            home.sections
                                .iter()
                                .chain(personal)
                                .flat_map(|section| &section.items),
                        )
                        .any(|t| t.id == track.id);
                    self.home_visibility.change(&track.id, hidden, available);
                }
                if let Some(feed) = &self.discover {
                    let available = feed.tracks.iter().any(|item| item.track.id == track.id);
                    self.discover_visibility
                        .change(&track.id, hidden, available);
                }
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
                    self.lyrics_generation = self.lyrics_generation.wrapping_add(1);
                    self.lyrics_loading_for = None;
                    self.lyrics = Some(bundle);
                }
            }
            WsEvent::WaveformUpdated(update) => {
                self.apply_waveform_update(update);
            }
            WsEvent::ChordChartUpdated(update) => {
                if self
                    .playback
                    .current_track
                    .as_ref()
                    .is_some_and(|track| track.id == update.track_id)
                {
                    self.chord_chart_generation = self.chord_chart_generation.wrapping_add(1);
                    self.chord_chart_loading_for = None;
                    self.chord_chart = Some(update);
                }
            }
            WsEvent::UiCommand { request_id, action } => return Some((request_id, action)),
            WsEvent::AiStep(step) => {
                let incoming = step["run_id"].as_str();
                let own_run = self.ai_run_id.is_none() || self.ai_run_id.as_deref() == incoming;
                match step.get("kind").and_then(Value::as_str) {
                    Some("eq_status") => {
                        if let Some(id) = step["id"].as_str() {
                            self.update_eq_card(id, step["status"].clone());
                        }
                        return None;
                    }
                    _ if incoming.is_some() && !own_run => return None,
                    Some("tool_start" | "tool_result" | "final" | "cancelled" | "error")
                        if incoming.is_some()
                            && self
                                .ai_messages
                                .iter()
                                .rev()
                                .filter_map(|msg| msg.step.as_ref())
                                .any(|previous| {
                                    previous["full_reply"] == true
                                        && previous["run_id"] == step["run_id"]
                                }) =>
                    {
                        return None;
                    }
                    Some("tool_start" | "tool_result") if own_run => {
                        self.ai_busy = true;
                        self.ai_run_id = incoming.map(str::to_owned);
                    }
                    Some("playlist_proposal") => {
                        if let Some(raw_proposal) = step.get("proposal")
                            && let Ok(proposal) =
                                serde_json::from_value::<PlaylistProposal>(raw_proposal.clone())
                        {
                            if self.ai_proposals.contains_key(&proposal.proposal_id) {
                                return None;
                            }
                            self.ai_proposals.insert(
                                proposal.proposal_id.clone(),
                                ProposalUiState {
                                    proposal,
                                    status: ProposalUiStatus::Pending,
                                },
                            );
                        }
                    }
                    Some("final" | "cancelled" | "error") if own_run => {
                        self.ai_busy = false;
                        self.ai_run_id = None;
                        self.pending_ai_confirm = None;
                    }
                    _ => {}
                }
                self.push_ai(AiUiMessage {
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
    JumpQueue(usize, u64),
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
            Self::JumpQueue(index, revision) => {
                backend.play_queue_index_at(index, Some(revision)).await
            }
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
pub(crate) mod tests {
    use super::{AiUiMessage, AppStore, MusicView, YtSearchStatus, YtView};
    use crate::GpuiDesktopConfig;
    use rytm_core::{AppAxis, AppConfig, PlaybackSnapshot, PlaybackStatus, WsEvent};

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

    #[test]
    fn video_search_survives_axis_changes_and_rejects_previous_requests() {
        let (_rt, mut store) = test_store();
        store.axis = AppAxis::YouTube;
        store.yt_view = YtView::Search;
        let first = store.begin_video_search("first");
        assert!(store.loading_indicator_visible());
        store.axis = AppAxis::Music;
        assert!(!store.loading_indicator_visible());
        store.axis = AppAxis::YouTube;
        assert!(store.loading_indicator_visible());
        let second = store.begin_video_search("second");
        assert!(!store.finish_video_search(first, Some(Vec::new())));
        assert!(store.finish_video_search(second, None));
        assert_eq!(store.cinema_search_status, YtSearchStatus::Failed);
        let retry = store.begin_video_search("second");
        assert!(!store.finish_video_search(second, None));
        assert!(store.finish_video_search(retry, Some(Vec::new())));
        assert_eq!(store.cinema_search_status, YtSearchStatus::Ready);
        let cleared = store.begin_video_search("third");
        store.begin_video_search("");
        assert!(!store.finish_video_search(cleared, None));
        assert!(!store.loading_indicator_visible());
    }

    #[test]
    fn loading_in_the_background_does_not_animate_the_current_page() {
        let (_rt, mut store) = test_store();
        store.lyrics_loading_for = Some("track".into());
        store.yt_home_loading = true;
        store.ai_busy = true;
        assert!(store.is_loading_any());
        assert!(!store.loading_indicator_visible());
        store.copilot_open = true;
        assert!(store.loading_indicator_visible());
        store.copilot_open = false;
        store.music_view = MusicView::Stage;
        assert!(store.loading_indicator_visible());
        store.axis = AppAxis::YouTube;
        store.yt_view = YtView::Home;
        assert!(store.loading_indicator_visible());
        store.yt_view = YtView::Cinema;
        assert!(!store.loading_indicator_visible());
        store.yt_watch_loading = true;
        assert!(store.loading_indicator_visible());
        store.mini_mode = true;
        assert!(!store.loading_indicator_visible());
    }

    #[test]
    fn hidden_recommendations_leave_playback_alone_and_invalidate_outstanding_requests() {
        use rytm_core::{DiscoveryFeed, MusicHomeData, Track};

        let (_rt, mut store) = test_store();
        let t = Track {
            id: "a".into(),
            ..Default::default()
        };
        let other = Track {
            id: "b".into(),
            ..Default::default()
        };
        store.playback.current_track = Some(t.clone());
        store.home = Some(MusicHomeData {
            quick_picks: vec![t.clone(), other.clone(), t.clone()],
            sections: vec![rytm_core::MusicHomeSection {
                title: "shelf".into(),
                items: vec![t.clone()],
            }],
            ..Default::default()
        });
        store.discover = Some(DiscoveryFeed {
            tracks: vec![rytm_core::DiscoveryTrack {
                track: t.clone(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let track = rytm_core::HiddenRecommendation {
            id: t.id.clone(),
            title: "Title".into(),
            artist: "Artist".into(),
        };
        let before = store.recommendation_generation;
        store.apply_ws_event(WsEvent::RecommendationChanged {
            track: track.clone(),
            hidden: true,
        });
        assert_ne!(store.recommendation_generation, before);
        let home = store.home.as_ref().unwrap();
        assert!(store.home_visibility.tracks(&home.quick_picks).eq([&other]));
        assert_eq!(store.home_visibility.count(&home.sections[0].items), 0);
        assert!(
            !store
                .discover_visibility
                .visible(&store.discover.as_ref().unwrap().tracks[0].track)
        );
        let after = store.recommendation_generation;
        store.apply_ws_event(WsEvent::RecommendationChanged {
            track,
            hidden: false,
        });
        assert_ne!(store.recommendation_generation, after);
        let home = store.home.as_ref().unwrap();
        assert!(
            store
                .home_visibility
                .tracks(&home.quick_picks)
                .eq([&t, &other, &t])
        );
        assert_eq!(store.home_visibility.count(&home.sections[0].items), 1);
        assert!(
            store
                .discover_visibility
                .visible(&store.discover.as_ref().unwrap().tracks[0].track)
        );
        assert!(!store.home_visibility.refresh && !store.discover_visibility.refresh);
        let generation = store.recommendation_generation;
        store.apply_ws_event(WsEvent::RecommendationsInvalidated);
        assert_ne!(generation, store.recommendation_generation);
        assert!(store.home_visibility.refresh && store.discover_visibility.refresh);
        assert!(store.home.is_some() && store.discover.is_some());
        assert_eq!(store.playback.current_track.as_ref(), Some(&t));
    }

    #[test]
    fn a_like_reaches_every_copy_of_the_song_on_any_page_and_no_other_song() {
        use rytm_core::{
            DiscoveryFeed, DiscoveryTrack, MusicHomeData, MusicHomeSection, Playlist, Track,
        };

        let (_rt, mut store) = test_store();
        let songs = || {
            ["a", "b"].map(|id| Track {
                id: id.into(),
                ..Default::default()
            })
        };
        let shelf = || MusicHomeSection {
            title: String::new(),
            items: songs().into(),
        };
        let playlist = || Playlist {
            id: "p".into(),
            name: "P".into(),
            description: None,
            cover_url: None,
            tracks: songs().into(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        store.playback.current_track = Some(songs()[0].clone());
        store.playback.queue.items = songs().into();
        store.history = songs().into();
        store.cloud_history = songs().into();
        store.playlists = vec![playlist()];
        store.selected_playlist = Some(playlist());
        store.home = Some(MusicHomeData {
            quick_picks: songs().into(),
            sections: vec![shelf()],
            ..Default::default()
        });
        store.home_personal = vec![shelf()];
        store.discover = Some(DiscoveryFeed {
            tracks: songs()
                .map(|track| DiscoveryTrack {
                    track,
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        });

        let hearts = |store: &AppStore| -> Vec<Vec<bool>> {
            let home = store.home.as_ref().unwrap();
            let picks = &store.discover.as_ref().unwrap().tracks;
            let picks: Vec<Track> = picks.iter().map(|pick| pick.track.clone()).collect();
            [
                &store.playback.queue.items,
                &store.history,
                &store.cloud_history,
                &store.playlists[0].tracks,
                &store.selected_playlist.as_ref().unwrap().tracks,
                &home.quick_picks,
                &home.sections[0].items,
                &store.home_personal[0].items,
                &picks,
            ]
            .into_iter()
            .map(|list| list.iter().map(|track| track.is_liked).collect())
            .collect()
        };
        store.mark_liked("a", true);
        assert!(hearts(&store).iter().all(|list| list == &[true, false]));
        assert!(store.playback.current_track.as_ref().unwrap().is_liked);
        store.mark_liked("a", false);
        assert!(hearts(&store).iter().all(|list| list == &[false, false]));
    }

    pub(crate) fn test_store() -> (tokio::runtime::Runtime, AppStore) {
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

    pub(crate) fn sample_diagnosis(
        os: &str,
        arch: &str,
        gpus: Vec<rytm_core::DetectedGpu>,
        devices: Vec<rytm_core::AudioDeviceInfo>,
    ) -> rytm_core::HardwareDiagnosis {
        rytm_core::build_hardware_diagnosis(
            os.into(),
            arch.into(),
            None,
            16,
            32_768,
            Some(204_800),
            gpus,
            devices,
            None,
            rytm_core::SheetSageStatus {
                installed: false,
                running: false,
                busy: false,
                managed_by_app: false,
                endpoint: rytm_core::DEFAULT_SHEETSAGE_ENDPOINT.into(),
                device: None,
                model_name: None,
                engine_label: String::new(),
                license: String::new(),
                install_hint: String::new(),
                error: None,
            },
        )
    }

    #[test]
    fn hardware_diagnosis_drops_stale_replies_and_keeps_the_last_good_one_on_failure() {
        let (_rt, mut store) = test_store();
        let first = store.begin_hardware_diagnosis();
        let second = store.begin_hardware_diagnosis();
        let linux = sample_diagnosis("linux", "x86_64", Vec::new(), Vec::new());
        assert!(!store.finish_hardware_diagnosis(first, Ok(linux)));
        assert!(store.hardware_diagnosis_loading && store.hardware_diagnosis.is_none());
        assert_eq!(store.hardware_diagnosis_revision, 0);

        let windows = sample_diagnosis("windows", "x86_64", Vec::new(), Vec::new());
        assert!(store.finish_hardware_diagnosis(second, Ok(windows)));
        assert!(!store.hardware_diagnosis_loading);
        assert_eq!(store.hardware_diagnosis_revision, 1);
        assert_eq!(
            store.hardware_diagnosis.as_ref().map(|d| d.os.as_str()),
            Some("windows")
        );

        let retry = store.begin_hardware_diagnosis();
        assert_eq!(store.hardware_diagnosis_error, None);
        assert!(store.finish_hardware_diagnosis(retry, Err("probe failed".into())));
        assert_eq!(
            store.hardware_diagnosis_error.as_deref(),
            Some("probe failed")
        );
        assert!(store.hardware_diagnosis.is_some());
        assert_eq!(store.hardware_diagnosis_revision, 1);

        let again = store.begin_hardware_diagnosis();
        let mac = sample_diagnosis("macos", "aarch64", Vec::new(), Vec::new());
        assert!(store.finish_hardware_diagnosis(again, Ok(mac)));
        assert_eq!(store.hardware_diagnosis_error, None);
        assert_eq!(store.hardware_diagnosis_revision, 2);
    }

    #[test]
    fn one_apply_runs_at_a_time_and_a_late_one_never_closes_a_reopened_setup() {
        let (_rt, mut store) = test_store();
        store.hardware_setup_session = 1;
        let first = store.begin_hardware_setup_apply();
        assert_eq!(first, Some(1));
        assert!(store.hardware_setup_applying);
        assert_eq!(store.begin_hardware_setup_apply(), None);

        store.hardware_setup_session = 2;
        assert!(!store.finish_hardware_setup_apply(1));
        assert!(!store.hardware_setup_applying);

        assert_eq!(store.begin_hardware_setup_apply(), Some(2));
        assert!(store.finish_hardware_setup_apply(2));
        assert!(!store.hardware_setup_applying);
    }

    #[test]
    fn the_loading_animation_runs_while_the_open_setup_probes_the_pc() {
        let (_rt, mut store) = test_store();
        store.begin_hardware_diagnosis();
        assert!(!store.loading_indicator_visible());
        store.hardware_setup_open = true;
        assert!(store.loading_indicator_visible());
        store.hardware_diagnosis_loading = false;
        assert!(!store.loading_indicator_visible());
    }

    #[test]
    fn copilot_stream_keeps_other_runs_and_preview_receipts_out_of_active_chat() {
        let (_rt, mut store) = test_store();
        let step = |data| WsEvent::AiStep(data);
        let tool = |id: &str| serde_json::json!({"run_id":id,"kind":"tool_start","tool_name":"copilot_action"});
        store.apply_ws_event(step(tool("current")));
        store.apply_ws_event(step(
            serde_json::json!({"run_id":"other","kind":"final","summary":"Other client"}),
        ));
        assert_eq!(store.ai_run_id.as_deref(), Some("current"));
        assert_eq!(store.ai_messages.len(), 1);
        store.apply_ws_event(step(tool("other")));
        assert_eq!(store.ai_messages.len(), 1);
        assert!(store.ai_busy);
        store.apply_ws_event(step(
            serde_json::json!({"kind":"eq_offer","eq":{"id":"one"}}),
        ));
        store.apply_ws_event(step(
            serde_json::json!({"kind":"eq_offer","eq":{"id":"two"}}),
        ));
        let count = store.ai_messages.len();
        for status in ["preview", "track", "restored", "saved", "undone"] {
            store.apply_ws_event(step(
                serde_json::json!({"kind":"eq_status","id":"one","status":status}),
            ));
            assert_eq!(
                store.ai_messages[count - 2].step.as_ref().unwrap()["status"],
                status
            );
            assert!(store.ai_messages[count - 1].step.as_ref().unwrap()["status"].is_null());
            assert_eq!(store.ai_messages.len(), count);
        }
        store.apply_ws_event(step(
            serde_json::json!({"run_id":"current","kind":"final","summary":"Done"}),
        ));
        assert!(!store.ai_busy);
        assert!(store.ai_run_id.is_none());
    }

    #[test]
    fn copilot_eq_expiry_closes_undo_without_erasing_a_saved_or_undone_receipt() {
        let (_rt, mut store) = test_store();
        for (index, status) in ["saved", "undone", "preview"].into_iter().enumerate() {
            let id = format!("offer-{index}");
            store.apply_ws_event(WsEvent::AiStep(serde_json::json!({
                "kind":"eq_offer","eq":{"id":id}
            })));
            store.update_eq_card(&id, status.into());
            store.update_eq_card(&id, "expired".into());
            store.update_eq_card(&id, "preview".into());
            let step = store.ai_messages[index].step.as_ref().unwrap();
            assert_eq!(
                step["status"],
                if status == "preview" {
                    "expired"
                } else {
                    status
                }
            );
            assert_eq!(step["undo_expired"] == true, status == "saved");
            assert!(store.ai_listening.is_none());
        }
    }

    #[test]
    fn copilot_delayed_summary_does_not_overwrite_full_reply() {
        let (_rt, mut store) = test_store();
        store.push_ai(AiUiMessage {
            role: "assistant".into(),
            text: "Unabridged".into(),
            step: Some(serde_json::json!({"run_id":"r","kind":"final","full_reply":true})),
        });
        store.apply_ws_event(WsEvent::AiStep(
            serde_json::json!({"run_id":"r","kind":"final","summary":"Unab…"}),
        ));
        assert_eq!(store.ai_messages.len(), 1);
        assert_eq!(store.ai_messages[0].text, "Unabridged");
        store.apply_ws_event(WsEvent::AiStep(
            serde_json::json!({"run_id":"r","kind":"tool_start"}),
        ));
        assert!(!store.ai_busy);
        assert_eq!(store.ai_messages.len(), 1);
    }

    #[test]
    fn copilot_removal_changes_only_the_selected_occurrence_and_updates_duration() {
        let (_rt, mut store) = test_store();
        let track = |id: &str, duration_ms| rytm_core::Track {
            id: id.into(),
            duration_ms,
            ..Default::default()
        };
        let proposal = serde_json::json!({"kind":"playlist_proposal","proposal":{
            "proposal_id":"mix","name":"Set","created_at_ms":1,"tracks":[track("a",1_000),track("b",19_000),track("a",60_000)]
        }});
        store.apply_ws_event(WsEvent::AiStep(proposal.clone()));
        let entry = store.ai_proposals.get_mut("mix").unwrap();
        entry.remove_at(2, "a");
        store.apply_ws_event(WsEvent::AiStep(proposal));
        assert_eq!(store.ai_messages.len(), 1);
        let entry = store.ai_proposals.get_mut("mix").unwrap();
        assert_eq!(
            rytm_core::copilot::mix_duration(&entry.proposal.tracks).as_deref(),
            Some("0:20")
        );
        entry.remove_at(0, "wrong");
        entry.status = super::ProposalUiStatus::Queuing;
        entry.remove_at(0, "a");
        assert_eq!(entry.proposal.tracks.len(), 2);
        entry.status = super::ProposalUiStatus::Pending;
        entry.remove_at(0, "a");
        entry.remove_at(0, "b");
        assert_eq!(entry.proposal.tracks, [track("b", 19_000)]);
    }

    #[test]
    fn copilot_previous_eq_restoration_does_not_hide_new_audition() {
        let (_rt, mut store) = test_store();
        let ack = |id: &str, status: &str| {
            WsEvent::AiStep(serde_json::json!({"kind":"eq_status","id":id,"status":status}))
        };
        store.apply_ws_event(ack("a", "preview"));
        store.apply_ws_event(ack("b", "track"));
        store.apply_ws_event(ack("a", "restored"));
        assert_eq!(
            store.ai_listening,
            Some(("b".into(), rytm_core::copilot::EqStatus::Track))
        );
        store.apply_ws_event(ack("b", "restored"));
        assert_eq!(store.ai_listening, None);
        assert!(store.ai_messages.is_empty());
    }

    #[test]
    fn copilot_releases_old_proposals_with_bounded_history() {
        let (_rt, mut store) = test_store();
        for i in 0..270 {
            store.apply_ws_event(WsEvent::AiStep(serde_json::json!({
                "kind":"playlist_proposal","proposal":{"proposal_id":i.to_string(),"name":"test","created_at_ms":i}
            })));
        }
        assert_eq!(store.ai_messages.len(), 256);
        assert_eq!(store.ai_proposals.len(), 256);
        assert!(!store.ai_proposals.contains_key("0"));
        assert!(store.ai_proposals.contains_key("269"));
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
            artists: Vec::new(),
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
    fn late_audio_updates_do_not_pull_the_viewer_out_of_browse() {
        let (_rt, mut store) = test_store();
        let mut snapshot = video_snapshot();
        snapshot.axis_revision = 1;
        store.set_playback(snapshot.clone());
        assert_eq!(store.yt_view, YtView::Cinema);
        store.yt_view = YtView::Home;
        snapshot.audio_media_id = Some("v1".into());
        store.set_playback(snapshot.clone());
        assert_eq!(store.yt_view, YtView::Home);
        snapshot.audio_media_id = None;
        snapshot.status = PlaybackStatus::Stopped;
        store.set_playback(snapshot.clone());
        assert_eq!(store.yt_view, YtView::Home);
        snapshot.current_video.as_mut().unwrap().id = "v2".into();
        snapshot.axis_revision = 2;
        store.set_playback(snapshot);
        assert_eq!(store.yt_view, YtView::Cinema);
    }

    pub(crate) fn video_snapshot() -> PlaybackSnapshot {
        PlaybackSnapshot {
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
        }
    }

    #[test]
    fn translation_responses_are_scoped_to_each_visit_and_language_change() {
        let (_rt, mut store) = test_store();
        let first = video_snapshot();
        store.set_playback(first.clone());
        store.last_watch_video_id = Some("v1".into());
        let generation = store.cinema_caption_generation;
        let mut changed = first.clone();
        changed.position_ms += 500;
        store.set_playback(changed.clone());
        assert_eq!(store.cinema_caption_generation, generation);
        assert_eq!(store.last_watch_video_id.as_deref(), Some("v1"));
        changed.current_video.as_mut().unwrap().id = "v2".into();
        store.set_playback(changed);
        store.set_playback(first);
        assert_eq!(store.cinema_caption_generation, generation + 2);
        assert!(store.last_watch_video_id.is_none());
        let original = store.config.clone();
        let mut next = original.clone();
        let before = store.talk_translate_generation;
        next.talk_translate.enabled = !next.talk_translate.enabled;
        store.set_config(next.clone());
        assert_eq!(store.talk_translate_generation, before);
        next.talk_translate.target_lang = "de".into();
        store.set_config(next.clone());
        next.talk_translate.easy_japanese = !next.talk_translate.easy_japanese;
        store.set_config(next.clone());
        next.talk_translate.endpoint.push_str("/other");
        store.set_config(next);
        store.set_config(original);
        assert_eq!(store.talk_translate_generation, before + 4);
    }

    #[test]
    fn sign_out_and_auth_events_clear_personal_shelves_and_invalidate_pending_requests() {
        let (_rt, mut store) = test_store();
        for through_ws in [false, true] {
            store.cloud_liked.push(mk_test_track("liked", 1000));
            store
                .yt_watch_later
                .push(video_snapshot().current_video.unwrap());
            store.yt_subs.push(rytm_core::ChannelSubscription {
                channel_id: "channel".into(),
                name: "name".into(),
                avatar_url: None,
                subscribed_at: String::new(),
            });
            let old = store.auth_generation;
            if through_ws {
                store.apply_ws_event(WsEvent::Auth(Default::default()));
            } else {
                store.apply_auth_change(Default::default());
            }
            assert_eq!(store.auth_generation, old + 1);
            assert!(store.cloud_liked.is_empty());
            assert!(store.yt_subs.is_empty());
            assert!(store.yt_watch_later.is_empty());
        }
    }

    #[test]
    fn video_sync_rejects_stale_media_epoch_and_seq() {
        let (_rt, mut store) = test_store();
        store.set_playback(video_snapshot());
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
    fn stage_preferences_coalesce_while_config_events_arrive() {
        use super::{LyricsDisplayMode, VisualizerMode};

        let (_rt, mut store) = test_store();
        assert!(store.begin_stage_write().is_none());
        store.lyrics_font_scale = 1.125;
        let first = store.begin_stage_write().unwrap();
        store.visualizer_mode = VisualizerMode::Prism;
        store.lyrics_font_scale = 1.25;
        store.set_active_lyrics_display_mode(LyricsDisplayMode::Kinetic);
        assert!(store.begin_stage_write().is_none());
        let mut unrelated = store.config.clone();
        unrelated.theme = "crimson-studio".into();
        store.set_config(unrelated);
        assert_eq!(store.lyrics_font_scale, 1.25);

        store.finish_stage_write(Some(first));
        let last = store.begin_stage_write().unwrap();
        assert_eq!(last.font_scale, 1.25);
        assert_eq!(last.lyrics, LyricsDisplayMode::Kinetic);
        assert_eq!(last.visualizer, VisualizerMode::Prism);
        store.finish_stage_write(Some(last));
        assert!(store.begin_stage_write().is_none());
        assert_eq!(store.config.theme, "crimson-studio");
        let (_rt2, mut restored) = test_store();
        restored.set_config(store.config.clone());
        assert_eq!(restored.stage_preferences(), last);
        restored.lyrics_font_scale = 1.5;
        assert!(restored.begin_stage_write().is_some());
        restored.finish_stage_write(None);
        assert_eq!(restored.stage_preferences(), last);
        assert!(restored.begin_stage_write().is_none());
    }

    #[test]
    fn cinema_preferences_default_on_coalesce_and_come_back_after_a_restart() {
        use rytm_core::CinemaPreferences;

        let (_rt, mut store) = test_store();
        assert_eq!(
            store.cinema_prefs,
            CinemaPreferences {
                autoplay: true,
                caption_size_percent: 100,
                ambient_mode: true,
            }
        );
        assert!(store.begin_cinema_write().is_none());

        store.cinema_prefs.autoplay = false;
        let first = store.begin_cinema_write().unwrap();
        assert!(!first.autoplay);
        store.cinema_prefs.caption_size_percent = 200;
        store.cinema_prefs.ambient_mode = false;
        assert!(store.begin_cinema_write().is_none());
        let mut unrelated = store.config.clone();
        unrelated.theme = "crimson-studio".into();
        store.set_config(unrelated);
        assert_eq!(store.cinema_prefs.caption_size_percent, 200);

        store.finish_cinema_write(Some(first));
        let last = store.begin_cinema_write().unwrap();
        assert_eq!(
            last,
            CinemaPreferences {
                autoplay: false,
                caption_size_percent: 200,
                ambient_mode: false,
            }
        );
        store.finish_cinema_write(Some(last));
        assert!(store.begin_cinema_write().is_none());
        assert_eq!(store.config.theme, "crimson-studio");

        let (_rt2, mut restarted) = test_store();
        restarted.set_config(store.config.clone());
        assert_eq!(restarted.cinema_prefs, last);
        restarted.cinema_prefs.autoplay = true;
        assert!(restarted.begin_cinema_write().is_some());
        restarted.finish_cinema_write(None);
        assert_eq!(restarted.cinema_prefs, last);
        assert!(restarted.begin_cinema_write().is_none());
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

    pub(crate) fn play(store: &mut AppStore, id: &str) {
        store.set_playback(rytm_core::PlaybackSnapshot {
            current_track: Some(mk_test_track(id, 180_000)),
            ..Default::default()
        });
    }

    fn chart_update(
        track_id: &str,
        stage: rytm_core::ChordChartJobStage,
        chart: Option<rytm_core::TrackChordChart>,
    ) -> rytm_core::ChordChartUpdate {
        rytm_core::ChordChartUpdate {
            track_id: track_id.into(),
            stage,
            message: None,
            chart,
        }
    }

    #[test]
    fn effective_mode_prefers_the_hand_pick_then_the_chart_for_tracks_without_lyrics() {
        use super::LyricsDisplayMode::{Calm, ChordChart, Kinetic};
        let (_rt, mut store) = test_store();
        play(&mut store, "a");

        assert_eq!(store.effective_lyrics_display_mode(true, false), Calm);
        store.set_active_lyrics_display_mode(Kinetic);
        assert_eq!(store.effective_lyrics_display_mode(true, false), Kinetic);
        assert_eq!(store.effective_lyrics_display_mode(false, false), Calm);
        assert_eq!(
            store.effective_lyrics_display_mode(false, true),
            Calm,
            "SheetSage2 is off and nothing is cached"
        );

        store.config.sheetsage.enabled = true;
        assert_eq!(store.effective_lyrics_display_mode(false, true), ChordChart);
        assert_eq!(store.effective_lyrics_display_mode(true, false), Kinetic);
        store.config.sheetsage.auto_switch_no_lyrics = false;
        assert_eq!(store.effective_lyrics_display_mode(false, true), Calm);

        store.config.sheetsage.enabled = false;
        store.chord_chart = Some(chart_update(
            "a",
            rytm_core::ChordChartJobStage::Ready,
            Some(rytm_core::TrackChordChart::default()),
        ));
        assert_eq!(store.effective_lyrics_display_mode(false, true), ChordChart);
        assert_eq!(store.effective_lyrics_display_mode(true, false), Kinetic);

        store.manual_lyrics_mode_override = Some(("a".into(), false, Calm));
        assert_eq!(store.effective_lyrics_display_mode(false, true), Calm);
        store.focus_mode = true;
        store.focus_lyrics_display_mode = Kinetic;
        assert_eq!(
            store.effective_lyrics_display_mode(true, false),
            Kinetic,
            "normal Stage override must not suppress Focus default"
        );
        store.manual_lyrics_mode_override = Some(("a".into(), true, Calm));
        assert_eq!(store.effective_lyrics_display_mode(true, false), Calm);
        store.focus_mode = false;
        store.manual_lyrics_mode_override = Some(("a".into(), false, Kinetic));
        assert_eq!(store.effective_lyrics_display_mode(false, true), Calm);
        assert_eq!(store.effective_lyrics_display_mode(true, false), Kinetic);
        store.manual_lyrics_mode_override = Some(("a".into(), false, ChordChart));
        assert_eq!(store.effective_lyrics_display_mode(true, false), ChordChart);

        store.manual_lyrics_mode_override = Some(("other".into(), false, Calm));
        store.set_active_lyrics_display_mode(ChordChart);
        assert_eq!(store.effective_lyrics_display_mode(true, false), ChordChart);
    }

    #[test]
    fn a_drag_of_the_position_ends_with_its_song() {
        let (_rt, mut store) = test_store();
        let playing = |id: &str| PlaybackSnapshot {
            current_track: Some(rytm_core::Track {
                id: id.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        store.set_playback(playing("one"));
        store.scrub_dragging = true;
        store.set_playback(playing("one"));
        assert!(store.scrub_dragging);
        store.set_playback(playing("two"));
        assert!(
            !store.scrub_dragging,
            "the place was one in the song before"
        );
    }

    #[test]
    fn a_track_change_drops_the_chart_and_the_hand_picked_mode() {
        let (_rt, mut store) = test_store();
        play(&mut store, "a");
        store.manual_lyrics_mode_override =
            Some(("a".into(), false, super::LyricsDisplayMode::Calm));
        store.apply_ws_event(rytm_core::WsEvent::ChordChartUpdated(chart_update(
            "other",
            rytm_core::ChordChartJobStage::Queued,
            None,
        )));
        assert_eq!(store.chord_chart, None, "another track's event is ignored");
        store.begin_chord_chart_request("a", false);
        store.apply_ws_event(rytm_core::WsEvent::ChordChartUpdated(chart_update(
            "a",
            rytm_core::ChordChartJobStage::Queued,
            None,
        )));
        assert!(store.chord_chart.is_some());

        play(&mut store, "a");
        assert!(store.chord_chart.is_some() && store.manual_lyrics_mode_override.is_some());
        play(&mut store, "b");
        assert_eq!(store.chord_chart, None);
        assert_eq!(store.chord_chart_loading_for, None);
        assert_eq!(store.manual_lyrics_mode_override, None);
    }

    #[test]
    fn a_late_chart_answer_never_hides_a_newer_event_or_a_finished_chart() {
        use rytm_core::ChordChartJobStage::{Failed, Queued, Ready, Transcribing};
        let (_rt, mut store) = test_store();
        play(&mut store, "a");
        let stage = |store: &AppStore| store.chord_chart.as_ref().map(|update| update.stage);

        let request = store.begin_chord_chart_request("a", true);
        store.apply_ws_event(rytm_core::WsEvent::ChordChartUpdated(chart_update(
            "a",
            Transcribing,
            None,
        )));
        store.finish_chord_chart_request("a", request, Ok(Some(chart_update("a", Queued, None))));
        assert_eq!(stage(&store), Some(Transcribing));
        store.finish_chord_chart_request("a", request, Err("late".into()));
        assert_eq!(stage(&store), Some(Transcribing));

        let chart = rytm_core::TrackChordChart::default();
        store.finish_chord_chart_request(
            "a",
            request,
            Ok(Some(chart_update("a", Ready, Some(chart.clone())))),
        );
        assert_eq!(stage(&store), Some(Ready));

        let retry = store.begin_chord_chart_request("a", true);
        store.finish_chord_chart_request("a", retry, Ok(Some(chart_update("a", Queued, None))));
        assert_eq!(
            store.chord_chart.as_ref().and_then(|u| u.chart.as_ref()),
            Some(&chart)
        );
        assert_eq!(store.chord_chart_loading_for, None);

        play(&mut store, "b");
        let request = store.begin_chord_chart_request("b", false);
        store.finish_chord_chart_request("b", request, Err("boom".into()));
        assert_eq!(stage(&store), Some(Failed));
        assert_eq!(
            store
                .chord_chart
                .as_ref()
                .and_then(|u| u.message.as_deref()),
            Some("boom")
        );
        store.finish_chord_chart_request("a", request, Ok(Some(chart_update("a", Ready, None))));
        assert_eq!(
            stage(&store),
            Some(Failed),
            "answers for another track are dropped"
        );
    }

    #[test]
    fn an_empty_chart_answer_is_asked_about_again_only_once_a_transcription_is_wanted() {
        let (_rt, mut store) = test_store();
        play(&mut store, "a");
        assert!(store.chord_chart_request_needed("a", false));
        let request = store.begin_chord_chart_request("a", false);
        assert!(!store.chord_chart_request_needed("a", false), "in flight");
        store.finish_chord_chart_request("a", request, Ok(None));
        assert_eq!(
            store
                .chord_chart
                .as_ref()
                .map(|u| (u.stage, u.chart.is_none())),
            Some((rytm_core::ChordChartJobStage::Ready, true))
        );
        assert!(!store.chord_chart_request_needed("a", false));
        assert!(store.chord_chart_request_needed("a", true));

        let request = store.begin_chord_chart_request("a", true);
        store.finish_chord_chart_request("a", request, Ok(None));
        assert!(
            store.chord_chart_request_needed("a", true),
            "a request made while SheetSage2 was off does not count as asked"
        );
        store.config.sheetsage.enabled = true;
        let request = store.begin_chord_chart_request("a", true);
        store.finish_chord_chart_request("a", request, Ok(None));
        assert!(
            !store.chord_chart_request_needed("a", true),
            "no retry loop"
        );

        store.chord_chart = Some(chart_update(
            "a",
            rytm_core::ChordChartJobStage::Failed,
            None,
        ));
        play(&mut store, "a");
        assert!(
            !store.chord_chart_request_needed("a", true),
            "failures wait for Retry"
        );
    }

    fn mk_test_track(id: &str, duration_ms: u64) -> rytm_core::Track {
        rytm_core::Track {
            id: id.into(),
            title: id.into(),
            artist: "Artist".into(),
            artist_id: None,
            artists: Vec::new(),
            album: None,
            album_id: None,
            duration_ms,
            thumbnail_url: String::new(),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: rytm_core::MediaSource::YouTubeMusic,
            local_path: None,
        }
    }

    fn mk_test_waveform_update(track_id: &str) -> rytm_core::WaveformUpdate {
        rytm_core::WaveformUpdate {
            track_id: track_id.into(),
            playback_epoch: Some("epoch-1".into()),
            map: rytm_core::TrackWaveformMap {
                version: rytm_core::WAVEFORM_VERSION,
                revision: 2,
                duration_ms: 10_000,
                covered_ms: 10_000,
                bin_width_ms: 1_000,
                is_complete: true,
                peaks: vec![0, 51, 102, 153, 204, 255, 204, 153, 102, 51, 0],
                low: vec![255, 200, 150, 100, 50, 255, 200, 150, 100, 50, 0],
                mid: vec![128; 11],
                high: vec![64; 11],
                vocal: vec![192; 11],
                bpm: Some(120.0),
                beat_offset_ms: 0,
                beat_times_ms: vec![250, 500, 1_000, 2_000, 4_000],
                sections: vec![
                    rytm_core::WaveformSection {
                        start_ms: 0,
                        end_ms: 120,
                        kind: rytm_core::WaveformSectionKind::Intro,
                        intensity: 70,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 120,
                        end_ms: 250,
                        kind: rytm_core::WaveformSectionKind::Verse,
                        intensity: 130,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 250,
                        end_ms: 2_000,
                        kind: rytm_core::WaveformSectionKind::Verse,
                        intensity: 140,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 2_000,
                        end_ms: 4_000,
                        kind: rytm_core::WaveformSectionKind::Chorus,
                        intensity: 200,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 4_000,
                        end_ms: 6_000,
                        kind: rytm_core::WaveformSectionKind::Drop,
                        intensity: 245,
                    },
                ],
                peak_drop_ms: Some(4_000),
                climax_ms: Some(4_500),
                dynamic_range_db: Some(8.5),
            },
        }
    }

    #[test]
    fn indexed_waveform_exact_250ms_bucket_boundaries_and_shared_bucket_sections() {
        let wf = super::IndexedWaveform::from_update(mk_test_waveform_update("track-1"));

        // Two distinct sections live inside bucket 0 ([0, 250)): [0, 120) Intro and [120, 250) Verse.
        assert_eq!(
            wf.section_at(0).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Intro)
        );
        assert_eq!(
            wf.section_at(119).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Intro)
        );
        assert_eq!(
            wf.section_at(120).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Verse)
        );
        assert_eq!(
            wf.section_at(249).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Verse)
        );
        // Exact 250ms bucket boundary crosses cleanly into the next section [250, 2000).
        assert_eq!(wf.section_at(250).map(|s| s.start_ms), Some(250));
        assert_eq!(
            wf.section_at(2_000).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Chorus)
        );
        assert_eq!(
            wf.section_at(4_000).map(|s| s.kind),
            Some(rytm_core::WaveformSectionKind::Drop)
        );
        assert_eq!(wf.section_at(6_000), None);

        // Exact 250ms and 500ms beat bucket boundary queries over half-open (prev_ms, cur_ms].
        assert_eq!(wf.latest_beat_in_window(249, 250), Some(250));
        assert_eq!(wf.latest_beat_in_window(250, 250), None);
        assert_eq!(wf.latest_beat_in_window(250, 251), None);
        assert_eq!(wf.latest_beat_in_window(250, 500), Some(500));
        assert_eq!(wf.latest_beat_in_window(0, 500), Some(500));
        assert_eq!(wf.latest_beat_in_window(500, 999), None);

        assert_eq!(wf.next_fx_peak_after(0), Some(2_000));
        assert_eq!(wf.next_fx_peak_after(2_000), Some(4_000));
        assert_eq!(wf.next_fx_peak_after(4_000), Some(4_500));
        assert_eq!(wf.next_fx_peak_after(4_500), None);

        // Channel interpolation and sparkline resampling.
        let (peak, _, _, _, _) = wf.sample_channels(500).expect("covered midpoint");
        assert!((peak - 0.1).abs() < 0.01);
        assert_eq!(wf.sample_channels(10_001), None);
        let spark = wf.sparkline_peaks(16);
        assert_eq!(spark.len(), 16);
        assert!(
            spark
                .iter()
                .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
        );
    }

    fn waveform_for_bar_sampling(
        peaks: Vec<u8>,
        bin_width_ms: u64,
        covered_ms: u64,
        duration_ms: u64,
    ) -> super::IndexedWaveform {
        super::IndexedWaveform::from_update(rytm_core::WaveformUpdate {
            track_id: "bar-sampling".into(),
            playback_epoch: None,
            map: rytm_core::TrackWaveformMap {
                low: peaks.clone(),
                peaks,
                bin_width_ms,
                covered_ms,
                duration_ms,
                ..Default::default()
            },
        })
    }

    #[test]
    fn waveform_bars_and_sparkline_keep_energy_differences_with_equal_maxima() {
        let wf = waveform_for_bar_sampling(vec![240, 0, 240, 240], 100, 400, 400);
        let quiet = wf.sample_bar_channels(0, 2, 400).unwrap();
        let loud = wf.sample_bar_channels(1, 2, 400).unwrap();
        assert!((quiet.0 - loud.0 / 2.0_f32.sqrt()).abs() < 1e-6);
        assert!((loud.0 - 240.0 / 255.0).abs() < 1e-6);
        assert!((quiet.1 - loud.1 / 2.0).abs() < 1e-6);
        assert_eq!(wf.sparkline_peaks(2), vec![quiet.0, loud.0]);
        let single_bar = wf.sparkline_peaks(1)[0];
        assert!(quiet.0 < single_bar && single_bar < loud.0);
        assert!(wf.sparkline_peaks(0).is_empty());
    }

    #[test]
    fn waveform_bars_weight_fractional_overlap_and_keep_exact_boundaries() {
        let wf = waveform_for_bar_sampling(vec![0, 255], 100, 200, 200);
        assert_eq!(
            wf.sample_bar_channels(0, 2, 200),
            Some((0.0, 0.0, 0.0, 0.0))
        );
        assert_eq!(
            wf.sample_bar_channels(1, 2, 200),
            Some((1.0, 1.0, 0.0, 0.0))
        );

        let mostly_silent = wf.sample_bar_channels(0, 1, 101).unwrap();
        assert!((mostly_silent.0 - (1.0_f32 / 101.0).sqrt()).abs() < 1e-6);
        assert!((mostly_silent.1 - 1.0 / 101.0).abs() < 1e-6);

        assert_eq!(wf.sample_bar_channels(999, 2000, 200).unwrap().0, 0.0);
        assert_eq!(wf.sample_bar_channels(1000, 2000, 200).unwrap().0, 1.0);
        assert!(wf.sample_bar_channels(2000, 2000, 200).is_none());
    }

    #[test]
    fn waveform_bars_leave_unmeasured_tail_empty() {
        let partial = waveform_for_bar_sampling(vec![0, 200], 100, 110, 400);
        let edge = partial.sample_bar_channels(0, 3, 400).unwrap();
        assert!((edge.0 - (200.0 / 255.0) * (10.0_f32 / 110.0).sqrt()).abs() < 1e-6);
        assert!(partial.sample_bar_channels(1, 3, 400).is_none());
        assert_eq!(
            partial.sparkline_peaks(4),
            vec![0.0, 200.0 / 255.0, 0.0, 0.0]
        );

        let inferred_width = waveform_for_bar_sampling(vec![100, 200], 0, 100, 400);
        assert_eq!(
            inferred_width.sparkline_peaks(4),
            vec![100.0 / 255.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn beat_serial_increments_once_per_beat_and_zero_burst_on_seek_track_change_or_late_install() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 4_100,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-1", 10_000)),
            ..Default::default()
        });

        // Late install while already inside Drop [4000, 6000) must NOT fire beat_pulse or drop_impact.
        assert!(store.apply_waveform_update(mk_test_waveform_update("track-1")));
        store.reset_clock(4_116);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_serial, 0);
        assert_eq!(store.waveform_frame.beat_pulse, 0.0);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        assert_eq!(
            store.waveform_frame.section_kind,
            Some(rytm_core::WaveformSectionKind::Drop)
        );

        // Large seek back to 980ms must NOT fire a beat or drop burst.
        store.reset_clock(980);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_serial, 0);
        assert_eq!(store.waveform_frame.beat_pulse, 0.0);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);

        // Crossing beat at 1000ms increments beat_serial exactly once.
        store.reset_clock(1_010);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_serial, 1);
        assert!(store.waveform_frame.beat_pulse > 0.85);

        // Subsequent frames without crossing another beat do NOT increment beat_serial.
        store.reset_clock(1_026);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_serial, 1);
        let decayed = store.waveform_frame.beat_pulse;
        store.reset_clock(1_042);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_serial, 1);
        assert!(store.waveform_frame.beat_pulse < decayed);

        // Seeking forward directly into Drop (4000ms) must NOT trigger drop_impact.
        store.reset_clock(4_020);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        assert_eq!(store.waveform_frame.beat_serial, 1);

        // Normal forward crossing into Drop (3985ms -> 4005ms) triggers drop_impact and beat once.
        store.reset_clock(3_985);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        store.reset_clock(4_005);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.drop_impact, 1.0);
        assert_eq!(store.waveform_frame.beat_serial, 2);

        // Track switch clears stale waveform and produces zero burst.
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 0,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-2", 10_000)),
            ..Default::default()
        });
        assert!(store.waveform.is_none());
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.beat_pulse, 0.0);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        assert_eq!(store.waveform_frame.beat_serial, 2);
    }

    #[test]
    fn reduce_motion_subtle_and_off_waveform_fx_modes_behave_as_specified() {
        let (_rt, mut store) = test_store();
        store.config.waveform_fx_mode = rytm_core::WaveformFxMode::Dynamic;
        assert_eq!(
            store.effective_waveform_fx(true),
            rytm_core::WaveformFxMode::Off
        );
        assert_eq!(
            store.effective_waveform_fx(false),
            rytm_core::WaveformFxMode::Dynamic
        );

        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 3_980,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-1", 10_000)),
            ..Default::default()
        });
        assert!(store.apply_waveform_update(mk_test_waveform_update("track-1")));

        // Subtle: scales beat_pulse by 0.35 and suppresses drop_impact.
        store.config.waveform_fx_mode = rytm_core::WaveformFxMode::Subtle;
        store.reset_clock(3_985);
        store.step_waveform_frame(0.016, false);
        store.reset_clock(4_000);
        store.step_waveform_frame(0.016, false);
        assert_eq!(
            store.waveform_frame.fx_mode,
            rytm_core::WaveformFxMode::Subtle
        );
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        assert!(
            (store.waveform_frame.beat_pulse - 0.35).abs() < 0.02,
            "expected subtle beat_pulse ~0.35, got {}",
            store.waveform_frame.beat_pulse
        );
        assert_eq!(
            store.waveform_frame.section_kind,
            Some(rytm_core::WaveformSectionKind::Drop)
        );
        assert_eq!(store.waveform_frame.next_drop_ms, Some(500));

        // reduce_motion == true forces Off, zeroes beat_pulse & drop_impact, keeps functional state.
        store.config.waveform_fx_mode = rytm_core::WaveformFxMode::Dynamic;
        store.reset_clock(4_016);
        store.step_waveform_frame(0.016, true);
        assert_eq!(store.waveform_frame.fx_mode, rytm_core::WaveformFxMode::Off);
        assert_eq!(store.waveform_frame.beat_pulse, 0.0);
        assert_eq!(store.waveform_frame.drop_impact, 0.0);
        assert_eq!(
            store.waveform_frame.section_kind,
            Some(rytm_core::WaveformSectionKind::Drop)
        );
        assert!(store.waveform_frame.is_climax);
        assert_eq!(store.waveform_frame.next_drop_ms, Some(484));
        assert!(store.waveform_frame.has_waveform);
    }

    #[test]
    fn chorus_beyond_the_seek_limit_does_not_hide_an_earlier_drop() {
        use rytm_core::WaveformSectionKind::{Chorus, Drop};

        let mut update = mk_test_waveform_update("track-1");
        for section in &mut update.map.sections {
            section.kind = match section.kind {
                Chorus => Drop,
                Drop => Chorus,
                other => other,
            };
        }
        let wf = super::IndexedWaveform::from_update(update);
        for (end, expected) in [
            (2_000, None),
            (3_999, Some((2_000, Drop))),
            (4_000, Some((2_000, Drop))),
            (4_001, Some((4_000, Chorus))),
        ] {
            assert_eq!(
                wf.next_climax_jump(0, end).map(|s| (s.start_ms, s.kind)),
                expected
            );
        }
    }

    #[test]
    fn climax_jump_prefers_chorus_then_wraps_and_ignores_unseekable_starts() {
        use rytm_core::WaveformSectionKind::{Chorus, Drop};

        let (_rt, mut store) = test_store();
        let mut update = mk_test_waveform_update("track-1");
        update.map.sections.push(rytm_core::WaveformSection {
            start_ms: 8_000,
            end_ms: 9_000,
            kind: Chorus,
            intensity: 220,
        });
        assert!(!store.apply_waveform_update(update.clone()));
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            current_track: Some(mk_test_track("track-1", 10_000)),
            duration_ms: 10_000,
            ..Default::default()
        });

        let mut outdated = update.clone();
        outdated.map.version = if rytm_core::WAVEFORM_VERSION > 1 {
            rytm_core::WAVEFORM_VERSION - 1
        } else {
            rytm_core::WAVEFORM_VERSION + 1
        };
        outdated.map.revision += 1;
        assert!(store.apply_waveform_update(outdated.clone()));
        assert!(store.next_climax_jump().is_none());
        assert!(store.apply_waveform_update(update));
        assert!(!store.apply_waveform_update(outdated));

        let target = |store: &AppStore| store.next_climax_jump().map(|s| (s.start_ms, s.kind));
        store.reset_clock(2_100);
        assert_eq!(target(&store), Some((8_000, Chorus)));
        store.reset_clock(8_100);
        assert_eq!(target(&store), Some((2_000, Chorus)));
        store.playback.ab_loop = Some((0, 2_000));
        assert_eq!(target(&store), None);
        store.playback.ab_loop = None;
        store.playback.duration_ms = 8_000;
        assert_eq!(target(&store), Some((2_000, Chorus)));

        let mut drop_only = mk_test_waveform_update("track-1");
        drop_only.map.sections.retain(|s| s.kind != Chorus);
        drop_only.map.peak_drop_ms = Some(5_000);
        assert!(store.apply_waveform_update(drop_only));
        assert_eq!(target(&store), Some((4_000, Drop)));

        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::YouTube,
            ..Default::default()
        });
        assert!(!store.apply_waveform_update(mk_test_waveform_update("track-1")));
        assert_eq!(target(&store), None);
    }

    #[test]
    fn apply_waveform_update_rejects_stale_track_revision_and_epoch() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 0,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-1", 10_000)),
            ..Default::default()
        });

        // Different track_id is ignored.
        assert!(!store.apply_waveform_update(mk_test_waveform_update("track-other")));
        assert!(store.waveform.is_none());

        // Valid update installs and returns true.
        let mut up = mk_test_waveform_update("track-1");
        up.playback_epoch = Some("epoch-5".into());
        up.map.revision = 4;
        assert!(store.apply_waveform_update(up.clone()));

        // Identical duplicate returns false (no redundant notify).
        assert!(!store.apply_waveform_update(up.clone()));

        // Lower revision for same epoch when complete is rejected.
        let mut lower_rev = up.clone();
        lower_rev.map.revision = 3;
        assert!(!store.apply_waveform_update(lower_rev));

        // Older epoch is rejected.
        let mut older_epoch = up.clone();
        older_epoch.playback_epoch = Some("epoch-4".into());
        older_epoch.map.revision = 9;
        assert!(!store.apply_waveform_update(older_epoch));

        // Newer epoch is accepted.
        let mut newer_epoch = up;
        newer_epoch.playback_epoch = Some("epoch-6".into());
        newer_epoch.map.revision = 1;
        assert!(store.apply_waveform_update(newer_epoch));
    }

    #[test]
    fn chorus_transition_always_pays_off_scaled_drop_impact_and_decays_at_200ms_wall_speed() {
        let (_rt, mut store) = test_store();
        store.config.waveform_fx_mode = rytm_core::WaveformFxMode::Dynamic;
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 1_900,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-chorus", 10_000)),
            ..Default::default()
        });
        let mut up = mk_test_waveform_update("track-chorus");
        // Medium-intensity Chorus (< 160) still preceded by next_drop_ms anticipation.
        up.map.sections[3].intensity = 100;
        assert!(store.apply_waveform_update(up));
        // The song goes on while the test runs, by some milliseconds on a busy machine.
        let ahead = store.waveform_frame.next_drop_ms;
        assert!(
            ahead.is_some_and(|ms| (50..=100).contains(&ms)),
            "{ahead:?}"
        );

        // Cross into medium-intensity Chorus -> pays off with clamped minimum 0.45 impact.
        store.reset_clock(2_010);
        store.step_waveform_frame(0.016, false);
        assert!(
            (store.waveform_frame.drop_impact - 0.45).abs() < 1e-4,
            "expected floor 0.45 drop_impact for soft chorus, got {}",
            store.waveform_frame.drop_impact
        );

        // 200ms step decays at full 200ms wall-clock rate (not clamped to 100ms).
        let before = store.waveform_frame.drop_impact;
        store.reset_clock(2_210);
        store.step_waveform_frame(0.20, false);
        let expected = before * (-200.0_f32 / 650.0_f32).exp();
        assert!(
            (store.waveform_frame.drop_impact - expected).abs() < 1e-3,
            "expected ~{expected}, got {}",
            store.waveform_frame.drop_impact
        );

        // High-intensity Drop still fires full 1.0 impact.
        store.reset_clock(3_980);
        store.step_waveform_frame(0.016, false);
        store.reset_clock(4_005);
        store.step_waveform_frame(0.016, false);
        assert_eq!(store.waveform_frame.drop_impact, 1.0);
    }

    #[test]
    fn step_waveform_frame_reuses_track_id_allocation_across_steady_and_seek_frames() {
        let (_rt, mut store) = test_store();
        store.set_playback(PlaybackSnapshot {
            axis: AppAxis::Music,
            status: PlaybackStatus::Playing,
            position_ms: 0,
            duration_ms: 10_000,
            playback_rate: 1.0,
            current_track: Some(mk_test_track("track-steady", 10_000)),
            ..Default::default()
        });
        assert!(store.apply_waveform_update(mk_test_waveform_update("track-steady")));
        let initial_ptr = store
            .waveform_runtime
            .last_track_id
            .as_deref()
            .unwrap()
            .as_ptr();

        for tick in 1..=60 {
            store.reset_clock(tick * 16);
            store.step_waveform_frame(0.016, false);
            assert_eq!(
                store
                    .waveform_runtime
                    .last_track_id
                    .as_deref()
                    .map(str::as_ptr),
                Some(initial_ptr)
            );
        }

        store.reset_clock(5_000);
        store.step_waveform_frame(0.016, false);
        assert_eq!(
            store
                .waveform_runtime
                .last_track_id
                .as_deref()
                .map(str::as_ptr),
            Some(initial_ptr)
        );

        store.step_waveform_frame(0.016, true);
        assert_eq!(
            store
                .waveform_runtime
                .last_track_id
                .as_deref()
                .map(str::as_ptr),
            Some(initial_ptr)
        );

        store.playback.current_track = Some(mk_test_track("track-next", 10_000));
        store.step_waveform_frame(0.016, false);
        assert_eq!(
            store.waveform_runtime.last_track_id.as_deref(),
            Some("track-next")
        );
    }
}
