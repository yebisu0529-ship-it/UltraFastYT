use serde::{Deserialize, Serialize};

use crate::types::{Track, VideoItem};

/// A single processing stage along the active audio signal path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SignalStage {
    pub name: String,
    pub detail: String,
    /// Quality tier identifier: `"lossless" | "enhanced" | "high" | "source"`.
    pub quality_tier: String,
}

/// PCM delivered to an open native endpoint. Wireless transport and codec
/// negotiation happen downstream, in the OS.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct OutputFormat {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub bluetooth: bool,
    pub voice: bool,
    pub exclusive: bool,
    pub stereo_preferred: bool,
    pub bluetooth_headroom: bool,
}

/// Full end-to-end audio signal path description for the UI/inspector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SignalPath {
    pub overall_tier: String,
    pub source_summary: String,
    pub output_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputFormat>,
    pub stages: Vec<SignalStage>,
}

/// Real-time post-DSP loudness and true-peak metering snapshot (ITU-R BS.1770-4).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub struct LoudnessMeterSnapshot {
    pub momentary_lufs: f32,
    pub short_term_lufs: f32,
    pub true_peak_dbtp: f32,
    pub headroom_db: f32,
    pub track_lkfs: Option<f32>,
}

/// Enumerated audio output device metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub supported_rates: Vec<u32>,
    pub supports_exclusive: bool,
    #[serde(default)]
    pub device_kind: String,
    #[serde(default)]
    pub interface_kind: String,
    #[serde(default)]
    pub mix_rate_hz: u32,
    #[serde(default)]
    pub mix_channels: u16,
}

/// Video or muxed stream format entry from InnerTube player metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct VideoFormatInfo {
    pub itag: u32,
    pub height: u32,
    pub width: u32,
    pub fps: u32,
    pub bitrate: u64,
    pub mime_type: String,
    pub codec: String,
    pub is_muxed: bool,
    pub content_length: Option<u64>,
}

/// Closed-caption / subtitle track metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CaptionTrack {
    pub lang_code: String,
    pub name: String,
    pub is_asr: bool,
    pub base_url: String,
}

/// Available video formats and captions for a YouTube video.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct VideoStreamCatalog {
    pub video_id: String,
    pub formats: Vec<VideoFormatInfo>,
    pub best_audio_itag: Option<u32>,
    pub captions: Vec<CaptionTrack>,
    pub expires_in_secs: u64,
}

/// A titled shelf section on the YouTube Home feed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct YouTubeSection {
    pub title: String,
    pub items: Vec<VideoItem>,
}

/// YouTube Home feed payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct YouTubeHomeData {
    pub sections: Vec<YouTubeSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
}

/// Audio/video ownership mode for the Cinema player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CinemaVideoMode {
    #[default]
    SyncedNative,
    MuxedBrowser,
    AudioOnly,
}

/// Periodic clock anchor emitted by the native audio engine for Cinema video sync.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VideoSyncFrame {
    pub media_id: String,
    pub sync_epoch: u64,
    pub seq: u64,
    pub media_pts_ms: u64,
    pub rate: f32,
    pub running: bool,
}

/// Recommended discovery track with reason metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiscoveryTrack {
    pub track: Track,
    pub reason: String,
    pub is_new_artist: bool,
    #[serde(default)]
    pub seed_label: Option<String>,
}

/// Curated or mood-based playlist/mix entry for discovery.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PopularMix {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: String,
    pub mood: String,
    #[serde(default)]
    pub track_count_hint: Option<u32>,
    #[serde(default)]
    pub unheard_ratio: Option<f32>,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

/// Aggregated music discovery feed (tracks and mixes).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DiscoveryFeed {
    pub mode: String,
    #[serde(default)]
    pub mood: Option<String>,
    #[serde(default)]
    pub excluded_known_count: usize,
    #[serde(default)]
    pub tracks: Vec<DiscoveryTrack>,
    #[serde(default)]
    pub mixes: Vec<PopularMix>,
}

/// Parsed YouTube video comment entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct YouTubeComment {
    pub id: String,
    pub author: String,
    #[serde(default)]
    pub author_channel_id: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub text: String,
    #[serde(default)]
    pub like_count_text: String,
    #[serde(default)]
    pub published_text: String,
    #[serde(default)]
    pub reply_count_text: Option<String>,
    #[serde(default)]
    pub is_creator: bool,
    #[serde(default)]
    pub is_verified: bool,
}

/// Channel uploads page for YouTube Cinema.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ChannelVideosPage {
    pub channel_id: String,
    pub channel_name: String,
    #[serde(default)]
    pub items: Vec<VideoItem>,
}

/// Resume-playback progress entry for a YouTube video.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct VideoProgressItem {
    pub video_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at: String,
}

/// Active sleep-timer countdown status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SleepTimerStatus {
    pub active: bool,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    pub remaining_ms: u64,
    pub fading: bool,
    /// True on the one report that follows the timer going off by itself. A timer that someone
    /// switched off or replaced reports without it, and so does every later status.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fired: bool,
}
