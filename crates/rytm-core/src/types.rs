use serde::{Deserialize, Serialize};

use crate::signal::{
    CaptionTrack, CinemaVideoMode, LoudnessMeterSnapshot, SignalPath, SleepTimerStatus,
    VideoSyncFrame,
};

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
    /// Optional local file path for `MediaSource::Local` tracks (persists cleanly
    /// across queue serialization so reload/restore can replay the file directly).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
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

fn default_video_quality() -> String {
    "1080p".to_string()
}

fn default_ui_density() -> String {
    "standard".to_string()
}

fn default_wallpaper_alpha() -> f32 {
    0.48
}

fn default_wallpaper_blur_px() -> f32 {
    0.0
}

fn default_wallpaper_fit() -> String {
    "cover".to_string()
}

fn default_surface_alpha() -> f32 {
    0.84
}

pub const CANONICAL_THEMES: &[&str] = &[
    "studio-noir",
    "kyoto-washi",
    "oled-ink",
    "braun-atelier",
    "mcintosh-blue",
    "nord-frost",
    "tokyo-rain",
    "sakura-dusk",
    "matcha-zen",
    "amber-tape",
    "swiss-gallery",
    "catppuccin-mocha",
    "cyber-neon",
    "sunset-lofi",
    "emerald-vinyl",
    "aurora-glass",
    "crimson-studio",
    "pastel-cream",
    "ocean-abyss",
    "monochrome-zen",
];

/// Map legacy or canonical theme IDs to one of [`CANONICAL_THEMES`].
/// Unknown values fall back to `"studio-noir"`.
pub fn normalize_theme_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "obsidian-vinyl" | "studio-noir" => "studio-noir",
        "kyoto-paper" | "kyoto-washi" => "kyoto-washi",
        "oled-pure" | "oled-ink" => "oled-ink",
        "phosphor-studio" | "amber-tape" => "amber-tape",
        "braun-atelier" => "braun-atelier",
        "mcintosh-blue" => "mcintosh-blue",
        "nord-frost" => "nord-frost",
        "tokyo-rain" => "tokyo-rain",
        "sakura-dusk" => "sakura-dusk",
        "matcha-zen" => "matcha-zen",
        "swiss-gallery" => "swiss-gallery",
        "catppuccin-mocha" => "catppuccin-mocha",
        "cyber-neon" => "cyber-neon",
        "sunset-lofi" => "sunset-lofi",
        "emerald-vinyl" => "emerald-vinyl",
        "aurora-glass" => "aurora-glass",
        "crimson-studio" => "crimson-studio",
        "pastel-cream" => "pastel-cream",
        "ocean-abyss" => "ocean-abyss",
        "monochrome-zen" => "monochrome-zen",
        _ => "studio-noir",
    }
}

/// Filter YouTube Shorts out of a video list when `hide_shorts` is enabled.
pub fn filter_shorts(items: Vec<VideoItem>, hide_shorts: bool) -> Vec<VideoItem> {
    if hide_shorts {
        items.into_iter().filter(|item| !item.is_short).collect()
    } else {
        items
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_track_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_track_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_queue_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_queue_index: Option<usize>,
    #[serde(default)]
    pub signal_path: Option<SignalPath>,
    #[serde(default)]
    pub loudness: Option<LoudnessMeterSnapshot>,
    #[serde(default)]
    pub video_mode: Option<CinemaVideoMode>,
    #[serde(default)]
    pub sync_epoch: u64,
    #[serde(default)]
    pub audio_media_id: Option<String>,
    #[serde(default)]
    pub output_device: Option<String>,
    #[serde(default)]
    pub wasapi_exclusive_active: bool,
}

impl PlaybackSnapshot {
    pub fn sync_browser_position(
        &mut self,
        position_ms: u64,
        duration_ms: Option<u64>,
        buffered_ms: Option<u64>,
        is_playing: Option<bool>,
    ) -> bool {
        let Some(track) = self.current_track.as_mut() else {
            return false;
        };
        if self.axis != AppAxis::Music
            || matches!(
                self.status,
                PlaybackStatus::Stopped | PlaybackStatus::Error(_)
            )
        {
            return false;
        }
        let previous = (
            self.position_ms,
            self.duration_ms,
            self.buffered_ms,
            self.status.clone(),
        );
        if let Some(duration) = duration_ms.filter(|duration| *duration > 0) {
            self.duration_ms = duration;
            track.duration_ms = duration;
            if let Some(queued) = self
                .queue
                .current_index
                .and_then(|i| self.queue.items.get_mut(i))
                && queued.id == track.id
            {
                queued.duration_ms = duration;
            }
        }
        let limit = if self.duration_ms > 0 {
            self.duration_ms
        } else {
            u64::MAX
        };
        self.position_ms = position_ms.min(limit);
        self.buffered_ms = buffered_ms.unwrap_or(self.buffered_ms).min(limit);
        if let Some(playing) = is_playing {
            self.status = if playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            };
        }
        previous
            != (
                self.position_ms,
                self.duration_ms,
                self.buffered_ms,
                self.status.clone(),
            )
    }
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
            next_track_id: None,
            prev_track_id: None,
            prev_queue_index: None,
            next_queue_index: None,
            signal_path: None,
            loudness: None,
            video_mode: None,
            sync_epoch: 0,
            audio_media_id: None,
            output_device: None,
            wasapi_exclusive_active: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricWord {
    pub start_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub end_ms: Option<u64>,
    pub text: String,
    pub translation: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
    /// Optional 17-point (`0/16 ..= 16/16`) vocal-mapped progress curve as
    /// millisecond offsets from `time_ms`, derived from center-vocal audio
    /// frequencies (`350-2800 Hz`). Empty when unavailable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vocal_curve_ms: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsBundle {
    pub track_id: String,
    pub synced: bool,
    pub source: String,
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
}

const MAX_LYRIC_LINES: usize = 1_000;
const MAX_LYRIC_LINE_CHARS: usize = 500;
const MAX_LYRIC_LINE_WORDS: usize = 100;
const MAX_LYRIC_TOTAL_TEXT_BYTES: usize = 128 * 1024;

enum TagScan {
    End(usize),
    Unterminated,
    NoMoreGt,
}

fn find_html_tag_end(s: &str, start: usize) -> TagScan {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut saw_gt = false;
    for (idx, &b) in bytes.iter().enumerate().skip(start + 1) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            } else if b == b'>' {
                saw_gt = true;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return TagScan::End(idx + 1);
        } else if b == b'<' {
            // An unquoted `<` starts another candidate, so stop scanning here
            // instead of re-walking the suffix for every unterminated `<`.
            return TagScan::Unterminated;
        }
    }
    if saw_gt {
        TagScan::Unterminated
    } else {
        TagScan::NoMoreGt
    }
}

fn find_closing_tag_end(lower: &str, from: usize, tag_name: &str) -> Option<(usize, usize)> {
    let close_prefix = format!("</{tag_name}");
    let mut search = from;
    while search < lower.len() {
        let rel = lower[search..].find(&close_prefix)?;
        let close_start = search + rel;
        let after_idx = close_start + close_prefix.len();
        let tail = &lower.as_bytes()[after_idx..];
        let ws_len = tail.iter().take_while(|b| b.is_ascii_whitespace()).count();
        if tail.get(ws_len) == Some(&b'>') {
            return Some((close_start, after_idx + ws_len + 1));
        }
        search = after_idx;
    }
    None
}

fn strip_html_markup(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut no_more_comment_close = false;
    let mut no_more_gt = false;
    let mut i = 0usize;
    while i < raw.len() {
        if bytes[i] == b'<' {
            if raw[i..].starts_with("<!--") {
                if !no_more_comment_close {
                    if let Some(rel) = raw[i + 4..].find("-->") {
                        i = i + 4 + rel + 3;
                        continue;
                    }
                    no_more_comment_close = true;
                }
            } else if !no_more_gt
                && bytes
                    .get(i + 1)
                    .is_some_and(|b| *b == b'/' || *b == b'!' || b.is_ascii_alphabetic())
            {
                match find_html_tag_end(raw, i) {
                    TagScan::End(tag_end) => {
                        let tag_name = lower[i + 1..tag_end]
                            .split(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                            .next()
                            .unwrap_or("");
                        if (tag_name == "script" || tag_name == "style")
                            && !raw[i..tag_end].trim_end().ends_with("/>")
                        {
                            if let Some((_, close_end)) =
                                find_closing_tag_end(&lower, tag_end, tag_name)
                            {
                                i = close_end;
                                continue;
                            }
                            break;
                        }
                        i = tag_end;
                        continue;
                    }
                    TagScan::NoMoreGt => {
                        no_more_gt = true;
                    }
                    TagScan::Unterminated => {}
                }
            }
        }
        let ch = raw[i..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn clean_lyric_text(raw: &str, allow_newlines: bool, max_chars: usize) -> String {
    let stripped = strip_html_markup(raw);
    let mut out = String::with_capacity(stripped.len().min(max_chars * 4));
    let mut count = 0usize;
    for ch in stripped.chars() {
        if ch.is_control() && !(allow_newlines && ch == '\n') {
            continue;
        }
        if count >= max_chars {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

impl LyricsBundle {
    /// Enforce strict structural and byte budgets on untrusted lyric payloads:
    /// at most 1,000 lines, 500 characters per line, 100 words per line, and
    /// 128 KiB total text, stripping control characters and keeping timestamps
    /// monotonically non-decreasing.
    pub fn sanitize(&mut self) {
        self.lines.truncate(MAX_LYRIC_LINES);

        let mut remaining_bytes = MAX_LYRIC_TOTAL_TEXT_BYTES;
        let mut prev_line_ms = 0u64;
        let mut kept = Vec::with_capacity(self.lines.len());

        for mut line in std::mem::take(&mut self.lines) {
            line.time_ms = line.time_ms.max(prev_line_ms);
            prev_line_ms = line.time_ms;
            if let Some(end) = line.end_ms {
                line.end_ms = Some(end.max(line.time_ms));
            }

            line.text = clean_lyric_text(line.text.trim(), false, MAX_LYRIC_LINE_CHARS);
            if line.text.len() > remaining_bytes {
                break;
            }
            remaining_bytes -= line.text.len();

            if let Some(tr) = line.translation.take() {
                let cleaned = clean_lyric_text(tr.trim(), false, MAX_LYRIC_LINE_CHARS);
                if !cleaned.is_empty() && cleaned.len() <= remaining_bytes {
                    remaining_bytes -= cleaned.len();
                    line.translation = Some(cleaned);
                }
            }

            line.words.truncate(MAX_LYRIC_LINE_WORDS);
            let mut prev_word_ms = line.time_ms;
            let mut kept_words = Vec::with_capacity(line.words.len());
            for mut word in std::mem::take(&mut line.words) {
                word.start_ms = word.start_ms.max(prev_word_ms);
                prev_word_ms = word.start_ms;
                if let Some(end) = word.end_ms {
                    word.end_ms = Some(end.max(word.start_ms));
                }
                word.text = clean_lyric_text(&word.text, false, MAX_LYRIC_LINE_CHARS);
                if !word.text.is_empty() && word.text.len() <= remaining_bytes {
                    remaining_bytes -= word.text.len();
                    kept_words.push(word);
                }
            }
            line.words = kept_words;
            if !line.vocal_curve_ms.is_empty() {
                line.vocal_curve_ms.truncate(33);
                let mut prev = 0u32;
                for v in &mut line.vocal_curve_ms {
                    *v = (*v).clamp(prev, 60_000);
                    prev = *v;
                }
                if line.vocal_curve_ms.len() < 2 {
                    line.vocal_curve_ms.clear();
                }
            }
            kept.push(line);
        }
        self.lines = kept;

        if let Some(plain) = self.plain.take() {
            let max_plain_chars = remaining_bytes.min(MAX_LYRIC_TOTAL_TEXT_BYTES);
            let mut cleaned = clean_lyric_text(&plain.replace("\r\n", "\n"), true, max_plain_chars);
            while cleaned.len() > remaining_bytes {
                cleaned.pop();
            }
            let trimmed = cleaned.trim().to_string();
            if !trimmed.is_empty() {
                self.plain = Some(trimmed);
            }
        }

        if self.lines.is_empty() {
            self.synced = false;
        }
    }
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

/// User-defined Custom Theme Extension: an original wallpaper plus optional
/// accent / surface / canvas color overrides and raw CSS, layered on top of
/// the active canonical theme. Every field degrades gracefully — unset values
/// keep the stock theme's rendering.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CustomThemeConfig {
    /// Master switch — `false` keeps the stock theme rendering untouched.
    #[serde(default)]
    pub enabled: bool,
    /// Original wallpaper source: `"local"` (app-shipped), an `https://...`
    /// URL, or an inline `data:...` URI. `None` disables the wallpaper layer.
    #[serde(default)]
    pub wallpaper_source: Option<String>,
    /// Opacity of the wallpaper behind the app surface (`0.0`–`1.0`).
    #[serde(default = "default_wallpaper_alpha")]
    pub wallpaper_alpha: f32,
    /// Background blur radius applied to the wallpaper, in CSS pixels.
    #[serde(default = "default_wallpaper_blur_px")]
    pub wallpaper_blur_px: f32,
    /// CSS `background-size` fit for the wallpaper (`"cover"`, `"contain"`, ...).
    #[serde(default = "default_wallpaper_fit")]
    pub wallpaper_fit: String,
    /// Opacity of the translucent app surface floating above the wallpaper.
    #[serde(default = "default_surface_alpha")]
    pub surface_alpha: f32,
    /// Primary accent color override as `#rrggbb`.
    #[serde(default)]
    pub accent_hex: Option<String>,
    /// Secondary accent color override as `#rrggbb`.
    #[serde(default)]
    pub accent_secondary_hex: Option<String>,
    /// Canvas / base color override as `#rrggbb`.
    #[serde(default)]
    pub canvas_hex: Option<String>,
    /// Raw CSS injected after the theme stylesheets.
    #[serde(default)]
    pub custom_css: Option<String>,
}

impl Default for CustomThemeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            wallpaper_source: None,
            wallpaper_alpha: 0.48,
            wallpaper_blur_px: 0.0,
            wallpaper_fit: "cover".to_string(),
            surface_alpha: 0.84,
            accent_hex: None,
            accent_secondary_hex: None,
            canvas_hex: None,
            custom_css: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WindowPlacementConfig {
    #[serde(default)]
    pub x: Option<f32>,
    #[serde(default)]
    pub y: Option<f32>,
    #[serde(default)]
    pub width: Option<f32>,
    #[serde(default)]
    pub height: Option<f32>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub mini_x: Option<f32>,
    #[serde(default)]
    pub mini_y: Option<f32>,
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
    #[serde(default = "default_true")]
    pub hide_shorts: bool,
    #[serde(default)]
    pub album_art_adaptive_tint: bool,
    #[serde(default)]
    pub audio_output_device: Option<String>,
    #[serde(default)]
    pub wasapi_exclusive: bool,
    #[serde(default = "default_video_quality")]
    pub video_preferred_quality: String,
    #[serde(default = "default_true")]
    pub video_sync_native_audio: bool,
    #[serde(default = "default_ui_density")]
    pub ui_density: String,
    #[serde(default)]
    pub custom_theme: CustomThemeConfig,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_true")]
    pub update_include_prereleases: bool,
    #[serde(default)]
    pub window_placement: WindowPlacementConfig,
    #[serde(default)]
    pub talk_translate: TalkTranslateConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            locale: "auto".to_string(),
            theme: "studio-noir".to_string(),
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
            album_art_adaptive_tint: false,
            audio_output_device: None,
            wasapi_exclusive: false,
            video_preferred_quality: default_video_quality(),
            video_sync_native_audio: true,
            ui_density: default_ui_density(),
            custom_theme: CustomThemeConfig::default(),
            auto_check_updates: true,
            update_include_prereleases: true,
            window_placement: WindowPlacementConfig::default(),
            talk_translate: TalkTranslateConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current_version: String,
    pub edition: String,
    pub platform: String,
    pub state: String,
    pub available: bool,
    pub latest_version: Option<String>,
    pub release_name: Option<String>,
    pub release_url: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub prerelease: bool,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub checked_at: Option<String>,
    pub can_self_update: bool,
    pub cannot_self_update_reason: Option<String>,
    pub message: Option<String>,
    pub error: Option<String>,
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
    Loudness(LoudnessMeterSnapshot),
    SignalPath(SignalPath),
    VideoSync(VideoSyncFrame),
    SleepTimer(SleepTimerStatus),
    UiCommand {
        request_id: String,
        action: serde_json::Value,
    },
    AiStep(serde_json::Value),
    LyricsUpdated(LyricsBundle),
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
pub struct MusicGenreChip {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MusicChartsData {
    pub country: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    pub top_tracks: Vec<Track>,
    pub trending_videos: Vec<Track>,
    pub genres: Vec<String>,
    #[serde(default)]
    pub genre_items: Vec<MusicGenreChip>,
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
    #[serde(default)]
    pub captions: Vec<CaptionTrack>,
    #[serde(default)]
    pub like_count_text: Option<String>,
    #[serde(default)]
    pub subscriber_count_text: Option<String>,
    #[serde(default)]
    pub is_live: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheSummary {
    pub entry_count: usize,
    pub total_bytes: u64,
    pub max_bytes: u64,
    pub cache_dir: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistProposalTarget {
    #[default]
    Local,
    YoutubeCloud,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistProposal {
    pub proposal_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub target: PlaylistProposalTarget,
    #[serde(default = "default_private_privacy")]
    pub privacy: String,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub unresolved_queries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    #[serde(default)]
    pub created_at_ms: u64,
}

fn default_private_privacy() -> String {
    "private".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProposePlaylistRequest {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub target: PlaylistProposalTarget,
    #[serde(default)]
    pub privacy: Option<String>,
    #[serde(default)]
    pub video_ids: Vec<String>,
    #[serde(default)]
    pub queries: Vec<String>,
    #[serde(default)]
    pub rationale: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovePlaylistProposalRequest {
    #[serde(default)]
    pub proposal_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub target: PlaylistProposalTarget,
    #[serde(default)]
    pub privacy: Option<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub start_playback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApprovePlaylistProposalResponse {
    pub ok: bool,
    pub target: PlaylistProposalTarget,
    pub playlist_id: String,
    pub playlist_name: String,
    pub track_count: usize,
    pub started_playback: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<PlaybackSnapshot>,
}

fn default_talk_translate_endpoint() -> String {
    "http://127.0.0.1:17860".to_string()
}

fn default_talk_translate_lang() -> String {
    "Japanese".to_string()
}

fn default_talk_translate_theme() -> String {
    "light".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TalkTranslateConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_talk_translate_endpoint")]
    pub endpoint: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub easy_japanese: bool,
    #[serde(default = "default_talk_translate_lang")]
    pub target_lang: String,
    #[serde(default = "default_talk_translate_theme")]
    pub theme: String,
}

impl Default for TalkTranslateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: default_talk_translate_endpoint(),
            auto_start: false,
            easy_japanese: false,
            target_lang: default_talk_translate_lang(),
            theme: default_talk_translate_theme(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TalkTranslateStatus {
    pub installed: bool,
    pub running: bool,
    pub managed_by_app: bool,
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    pub engine_label: String,
    pub credit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TalkTranslateRequest {
    pub text: String,
    #[serde(default)]
    pub source_lang: Option<String>,
    #[serde(default)]
    pub target_lang: Option<String>,
    #[serde(default)]
    pub easy_japanese: bool,
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TalkTranslateResponse {
    pub ok: bool,
    pub translated: String,
    pub bubbles: Vec<String>,
    pub source_text: String,
    pub engine: String,
    pub credit: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_settings_default_to_enabled_and_preserve_opt_out() {
        let mut old_config = toml::Value::try_from(AppConfig::default()).unwrap();
        let table = old_config.as_table_mut().unwrap();
        table.remove("auto_check_updates");
        table.remove("update_include_prereleases");
        let loaded: AppConfig = toml::from_str(&toml::to_string(&old_config).unwrap()).unwrap();
        assert!(loaded.auto_check_updates);
        assert!(loaded.update_include_prereleases);

        let opted_out = AppConfig {
            auto_check_updates: false,
            update_include_prereleases: false,
            ..loaded
        };
        let loaded: AppConfig = toml::from_str(&toml::to_string(&opted_out).unwrap()).unwrap();
        assert!(!loaded.auto_check_updates);
        assert!(!loaded.update_include_prereleases);
        assert_eq!(loaded.window_placement, WindowPlacementConfig::default());
    }
    use crate::signal::{
        CinemaVideoMode, LoudnessMeterSnapshot, SignalPath, SignalStage, VideoSyncFrame,
    };

    fn sample_video(id: &str, is_short: bool) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            title: format!("Video {id}"),
            channel: "Channel".to_string(),
            channel_id: None,
            channel_avatar: None,
            duration_ms: 60_000,
            view_count_text: None,
            published_text: None,
            thumbnail_url: String::new(),
            description: None,
            is_short,
            chapters: Vec::new(),
        }
    }

    #[test]
    fn next_track_id_is_optional_in_playback_snapshot_json() {
        let mut snapshot = PlaybackSnapshot::default();
        let original = serde_json::to_value(&snapshot).unwrap();
        assert!(original.get("next_track_id").is_none());
        assert!(original.get("prev_track_id").is_none());
        assert_eq!(
            serde_json::from_value::<PlaybackSnapshot>(original).unwrap(),
            snapshot
        );
        snapshot.next_track_id = Some("next".to_string());
        snapshot.prev_track_id = Some("prev".to_string());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["next_track_id"], "next");
        assert_eq!(json["prev_track_id"], "prev");
        assert_eq!(
            serde_json::from_value::<PlaybackSnapshot>(json).unwrap(),
            snapshot
        );
    }

    #[test]
    fn filter_shorts_respects_flag() {
        let items = vec![sample_video("v1", false), sample_video("s1", true)];
        let filtered = filter_shorts(items.clone(), true);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "v1");

        let kept = filter_shorts(items, false);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn cinema_video_mode_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&CinemaVideoMode::SyncedNative).unwrap(),
            "\"synced_native\""
        );
        assert_eq!(
            serde_json::to_string(&CinemaVideoMode::MuxedBrowser).unwrap(),
            "\"muxed_browser\""
        );
        assert_eq!(
            serde_json::to_string(&CinemaVideoMode::AudioOnly).unwrap(),
            "\"audio_only\""
        );
    }

    #[test]
    fn ws_event_new_variants_roundtrip() {
        let events = [
            WsEvent::Loudness(LoudnessMeterSnapshot {
                momentary_lufs: -14.2,
                short_term_lufs: -15.0,
                true_peak_dbtp: -1.1,
                headroom_db: 1.1,
                track_lkfs: Some(-14.0),
            }),
            WsEvent::SignalPath(SignalPath {
                overall_tier: "enhanced".to_string(),
                source_summary: "Opus 251".to_string(),
                output_summary: "WASAPI Shared 48 kHz".to_string(),
                stages: vec![SignalStage {
                    name: "Decoder".to_string(),
                    detail: "Symphonia Opus".to_string(),
                    quality_tier: "source".to_string(),
                }],
            }),
            WsEvent::VideoSync(VideoSyncFrame {
                media_id: "vid1".to_string(),
                sync_epoch: 3,
                seq: 42,
                media_pts_ms: 12_500,
                rate: 1.0,
                running: true,
            }),
        ];
        for event in events {
            let json = serde_json::to_string(&event).unwrap();
            let decoded: WsEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, event);
        }
    }

    #[test]
    fn video_details_and_snapshot_deserialize_without_new_fields() {
        let legacy_details = serde_json::json!({
            "video": sample_video("v1", false),
            "related": [],
            "has_music_counterpart": true
        });
        let details: VideoDetails = serde_json::from_value(legacy_details).unwrap();
        assert!(details.captions.is_empty());
        assert_eq!(details.like_count_text, None);
        assert_eq!(details.subscriber_count_text, None);
        assert!(!details.is_live);

        let snap = PlaybackSnapshot::default();
        let mut snap_val = serde_json::to_value(&snap).unwrap();
        let obj = snap_val.as_object_mut().unwrap();
        for key in [
            "signal_path",
            "loudness",
            "video_mode",
            "sync_epoch",
            "audio_media_id",
            "output_device",
            "wasapi_exclusive_active",
        ] {
            obj.remove(key);
        }
        let decoded_snap: PlaybackSnapshot = serde_json::from_value(snap_val).unwrap();
        assert_eq!(decoded_snap, snap);
    }

    #[test]
    fn wave_b_signal_types_deserialize_with_optional_defaults() {
        use crate::signal::{
            ChannelVideosPage, DiscoveryFeed, DiscoveryTrack, PopularMix, SleepTimerStatus,
            VideoProgressItem, YouTubeComment,
        };

        let dt: DiscoveryTrack = serde_json::from_value(serde_json::json!({
            "track": Track::default(),
            "reason": "New artist",
            "is_new_artist": true
        }))
        .unwrap();
        assert_eq!(dt.seed_label, None);

        let mix: PopularMix = serde_json::from_value(serde_json::json!({
            "id": "VLRDCLAK5uy_123",
            "title": "Night Drive",
            "subtitle": "Synth",
            "thumbnail_url": "https://img",
            "mood": "chill"
        }))
        .unwrap();
        assert_eq!(mix.track_count_hint, None);
        assert_eq!(mix.unheard_ratio, None);
        assert!(mix.tracks.is_empty());

        let feed: DiscoveryFeed = serde_json::from_value(serde_json::json!({
            "mode": "unheard"
        }))
        .unwrap();
        assert_eq!(feed.mood, None);
        assert_eq!(feed.excluded_known_count, 0);
        assert!(feed.tracks.is_empty());
        assert!(feed.mixes.is_empty());

        let comment: YouTubeComment = serde_json::from_value(serde_json::json!({
            "id": "c1",
            "author": "Listener",
            "text": "Great mix"
        }))
        .unwrap();
        assert!(!comment.is_creator);
        assert!(!comment.is_verified);

        let page: ChannelVideosPage = serde_json::from_value(serde_json::json!({
            "channel_id": "UC1",
            "channel_name": "Creator"
        }))
        .unwrap();
        assert!(page.items.is_empty());

        let prog = VideoProgressItem {
            video_id: "vid1".to_string(),
            position_ms: 42_000,
            duration_ms: 180_000,
            updated_at: "2026-12-04T00:00:00Z".to_string(),
        };
        let sleep = SleepTimerStatus {
            active: true,
            mode: "countdown".to_string(),
            remaining_ms: 60_000,
            fading: false,
        };
        let prog_dec: VideoProgressItem =
            serde_json::from_str(&serde_json::to_string(&prog).unwrap()).unwrap();
        let sleep_dec: SleepTimerStatus =
            serde_json::from_str(&serde_json::to_string(&sleep).unwrap()).unwrap();
        assert_eq!(prog_dec, prog);
        assert_eq!(sleep_dec, sleep);
    }

    #[test]
    fn ws_event_ui_command_and_ai_step_roundtrip() {
        let events = [
            WsEvent::UiCommand {
                request_id: "req-1".to_string(),
                action: serde_json::json!({ "type": "navigate", "view": "home" }),
            },
            WsEvent::AiStep(serde_json::json!({
                "step_id": "s1",
                "tool": "ui_snapshot",
                "status": "ok"
            })),
        ];
        for event in events {
            let json = serde_json::to_string(&event).unwrap();
            let decoded: WsEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, event);
        }
    }

    #[test]
    fn lyrics_sanitize_strips_html_markup_but_preserves_math_and_hearts() {
        let mut bundle = LyricsBundle {
            track_id: "t-html".to_string(),
            synced: true,
            source: "lrclib".to_string(),
            lines: vec![
                LyricLine {
                    time_ms: 1000,
                    end_ms: None,
                    text: "<b>Hello</b> <script>alert(1)</script>world & 1 < 2".to_string(),
                    translation: Some("<i>訳</i><style>body{}</style >!".to_string()),
                    words: vec![],
                    vocal_curve_ms: vec![],
                },
                LyricLine {
                    time_ms: 2000,
                    end_ms: None,
                    text: "<span title=\"a > b\" data-x='1 > 0'>Quoted</span><script>x()</script \n>After".to_string(),
                    translation: Some("<!-- c > d -->İstanbul".to_string()),
                    words: vec![],
                    vocal_curve_ms: vec![],
                },
                LyricLine {
                    time_ms: 3000,
                    end_ms: None,
                    text: "Before<!-- <script> -->After".to_string(),
                    translation: Some("<span title=\"<style>\">Chorus</span>".to_string()),
                    words: vec![],
                    vocal_curve_ms: vec![],
                },
            ],
            plain: Some("Line 1<br>Line 2 <3 <img src=x onerror=alert(1)>".to_string()),
        };
        bundle.sanitize();
        assert_eq!(bundle.lines[0].text, "Hello world & 1 < 2");
        assert_eq!(bundle.lines[0].translation.as_deref(), Some("訳!"));
        assert_eq!(bundle.lines[1].text, "QuotedAfter");
        assert_eq!(bundle.lines[1].translation.as_deref(), Some("İstanbul"));
        assert_eq!(bundle.lines[2].text, "BeforeAfter");
        assert_eq!(bundle.lines[2].translation.as_deref(), Some("Chorus"));
        assert_eq!(bundle.plain.as_deref(), Some("Line 1Line 2 <3"));
    }

    #[test]
    fn lyrics_sanitize_handles_adversarial_unterminated_tags_linearly() {
        let start = std::time::Instant::now();

        let unterminated_tags = "<a".repeat(50_000);
        assert_eq!(strip_html_markup(&unterminated_tags), unterminated_tags);

        let unterminated_comments = "<!--".repeat(50_000);
        assert_eq!(
            strip_html_markup(&unterminated_comments),
            unterminated_comments
        );

        let unterminated_then_gt = format!("{}\">", "<a ".repeat(50_000));
        assert_eq!(strip_html_markup(&unterminated_then_gt), unterminated_then_gt);

        let nested_quotes = format!("{}>", "<a \"<b '".repeat(15_000));
        assert!(strip_html_markup(&nested_quotes).len() < nested_quotes.len());

        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "strip_html_markup took too long on adversarial inputs: {:?}",
            start.elapsed()
        );
    }
}
