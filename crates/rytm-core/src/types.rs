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
    /// Every credited artist, in order, when the source names them one by one.
    /// `artist` is the same credit as one line of text; splitting that text is wrong
    /// for names like "Tyler, The Creator".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<ArtistRef>,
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

/// A row of a [`Playlist`] in the version that was on screen. It tells copies of one song
/// apart, and says nothing about any other version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistPlace {
    /// Counted from the top, starting at 0.
    pub index: usize,
    /// [`Playlist::updated_at`] of that version.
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
    /// Changes on structural edits. Older saved queues start at zero.
    #[serde(default)]
    pub revision: u64,
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub autoplay_radio: bool,
    /// Where the radio tail starts: items from here on were added by the app, not the
    /// listener. `None` while everything in the queue was chosen by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_from: Option<usize>,
    /// The playing order of a shuffled queue, as positions in `items`. Only a saved queue has
    /// it: without it, songs already heard would come back after a restart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<usize>,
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
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub preset: String,
    pub bands_db: [f32; 10],
    pub loudness_norm: bool,
    pub crossfade_secs: f32,
    pub bass_boost: f32,
    pub pure_direct: bool,
    pub true_peak_limiter: bool,
    pub auto_headroom: bool,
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
    /// Counts up when the player goes over to music or to video, and when a video starts. A
    /// window follows only a higher count, so a message that comes late cannot take it back.
    #[serde(default)]
    pub axis_revision: u64,
    #[serde(default)]
    pub audio_media_id: Option<String>,
    #[serde(default)]
    pub output_device: Option<String>,
    #[serde(default)]
    pub output_revision: u64,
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
            axis_revision: 0,
            audio_media_id: None,
            output_device: None,
            output_revision: 0,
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
    #[serde(default)]
    pub instrumental: bool,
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

fn is_instrumental_placeholder(raw: &str) -> bool {
    let mut s = raw.trim();
    while s.starts_with('[')
        && let Some(end) = s.find(']')
    {
        let tag = &s[1..end];
        let is_ts = tag.len() >= 4
            && tag.contains(':')
            && tag
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b':' || b == b'.');
        if is_ts {
            s = s[end + 1..].trim_start();
        } else {
            break;
        }
    }
    matches!(
        s.to_ascii_lowercase().as_str(),
        "[instrumental]" | "(instrumental)" | "instrumental" | "インストゥルメンタル" | "インスト"
    )
}

impl LyricsBundle {
    pub fn empty(track_id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            synced: false,
            instrumental: false,
            source: source.into(),
            lines: Vec::new(),
            plain: None,
        }
    }

    pub fn instrumental(track_id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            synced: false,
            instrumental: true,
            source: source.into(),
            lines: Vec::new(),
            plain: None,
        }
    }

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
            let mut word_bytes = 0;
            line.words.retain_mut(|word| {
                word.start_ms = word.start_ms.max(prev_word_ms);
                prev_word_ms = word.start_ms;
                if let Some(end) = word.end_ms {
                    word.end_ms = Some(end.max(word.start_ms));
                }
                word.text = clean_lyric_text(&word.text, false, MAX_LYRIC_LINE_CHARS);
                word_bytes += word.text.len();
                !word.text.is_empty()
            });
            if word_bytes > remaining_bytes || line.words.iter().all(|w| w.text.trim().is_empty()) {
                line.words.clear();
            } else {
                remaining_bytes -= word_bytes;
            }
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

        if !self.instrumental {
            let line_texts: Vec<&str> = self
                .lines
                .iter()
                .map(|line| line.text.trim())
                .filter(|text| !text.is_empty())
                .collect();
            let plain_lines: Vec<&str> = self
                .plain
                .as_deref()
                .map(|plain| {
                    plain
                        .lines()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let lines_are_placeholder = !line_texts.is_empty()
                && line_texts
                    .iter()
                    .all(|text| is_instrumental_placeholder(text));
            let plain_is_placeholder = !plain_lines.is_empty()
                && plain_lines
                    .iter()
                    .all(|text| is_instrumental_placeholder(text));
            if (lines_are_placeholder && (plain_lines.is_empty() || plain_is_placeholder))
                || (line_texts.is_empty() && plain_is_placeholder)
            {
                self.instrumental = true;
            }
        }

        if self.instrumental {
            self.synced = false;
            self.lines.clear();
            self.plain = None;
            return;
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

pub const WAVEFORM_VERSION: u8 = 2;
pub const MAX_WAVEFORM_BINS: usize = 240;
pub const MAX_WAVEFORM_BEATS: usize = 512;
pub const MAX_WAVEFORM_SECTIONS: usize = 24;
pub const MAX_WAVEFORM_TRACK_ID_BYTES: usize = 128;
pub const MAX_WAVEFORM_WIRE_BYTES: usize = 14 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveformSectionKind {
    Intro,
    Verse,
    Chorus,
    Drop,
    Bridge,
    Outro,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveformFxMode {
    Subtle,
    Off,
    #[default]
    #[serde(other)]
    Dynamic,
}

impl WaveformFxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dynamic => "dynamic",
            Self::Subtle => "subtle",
            Self::Off => "off",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "subtle" => Self::Subtle,
            "off" => Self::Off,
            _ => Self::Dynamic,
        }
    }

    pub fn cycle_next(self) -> Self {
        match self {
            Self::Dynamic => Self::Subtle,
            Self::Subtle => Self::Off,
            Self::Off => Self::Dynamic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveformSection {
    pub start_ms: u64,
    pub end_ms: u64,
    pub kind: WaveformSectionKind,
    pub intensity: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackWaveformMap {
    pub version: u8,
    pub revision: u32,
    pub duration_ms: u64,
    pub covered_ms: u64,
    pub bin_width_ms: u64,
    pub is_complete: bool,
    pub peaks: Vec<u8>,
    pub low: Vec<u8>,
    pub mid: Vec<u8>,
    pub high: Vec<u8>,
    pub vocal: Vec<u8>,
    pub bpm: Option<f32>,
    pub beat_offset_ms: u32,
    pub beat_times_ms: Vec<u32>,
    pub sections: Vec<WaveformSection>,
    pub peak_drop_ms: Option<u64>,
    pub climax_ms: Option<u64>,
    pub dynamic_range_db: Option<f32>,
}

impl Default for TrackWaveformMap {
    fn default() -> Self {
        Self {
            version: WAVEFORM_VERSION,
            revision: 0,
            duration_ms: 0,
            covered_ms: 0,
            bin_width_ms: 0,
            is_complete: false,
            peaks: Vec::new(),
            low: Vec::new(),
            mid: Vec::new(),
            high: Vec::new(),
            vocal: Vec::new(),
            bpm: None,
            beat_offset_ms: 0,
            beat_times_ms: Vec::new(),
            sections: Vec::new(),
            peak_drop_ms: None,
            climax_ms: None,
            dynamic_range_db: None,
        }
    }
}

impl TrackWaveformMap {
    /// Normalize version, array lengths, finite scalar bounds, beat timestamps,
    /// and section ranges for untrusted or incremental waveform maps.
    pub fn sanitize(&mut self) {
        if self.version == 0 {
            self.version = WAVEFORM_VERSION;
        }

        let target_len = [
            self.peaks.len(),
            self.low.len(),
            self.mid.len(),
            self.high.len(),
            self.vocal.len(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
        .min(MAX_WAVEFORM_BINS);

        for bins in [
            &mut self.peaks,
            &mut self.low,
            &mut self.mid,
            &mut self.high,
            &mut self.vocal,
        ] {
            bins.resize(target_len, 0);
        }

        self.bpm = self
            .bpm
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(30.0, 300.0));
        self.dynamic_range_db = self
            .dynamic_range_db
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 60.0));

        if self.duration_ms > 0 {
            let dur = self.duration_ms;
            self.covered_ms = self.covered_ms.min(dur);
            self.peak_drop_ms = self.peak_drop_ms.map(|ms| ms.min(dur));
            self.climax_ms = self.climax_ms.map(|ms| ms.min(dur));
        }

        self.beat_times_ms.sort_unstable();
        self.beat_times_ms.dedup();
        if self.duration_ms > 0 {
            let dur = self.duration_ms;
            self.beat_times_ms.retain(|&ms| u64::from(ms) <= dur);
        }
        if self.beat_times_ms.len() > MAX_WAVEFORM_BEATS {
            // Thin by power-of-two halving so beat spacing stays a steady musical subdivision.
            let mut stride = 1usize;
            while self.beat_times_ms.len().div_ceil(stride) > MAX_WAVEFORM_BEATS {
                stride = stride.saturating_mul(2);
            }
            self.beat_times_ms = self.beat_times_ms.iter().step_by(stride).copied().collect();
        }

        for section in &mut self.sections {
            if self.duration_ms > 0 {
                section.start_ms = section.start_ms.min(self.duration_ms);
                section.end_ms = section.end_ms.min(self.duration_ms);
            }
            if section.end_ms < section.start_ms {
                section.end_ms = section.start_ms;
            }
        }
        self.sections.retain(|s| s.end_ms > s.start_ms);
        self.sections.sort_by_key(|s| (s.start_ms, s.end_ms));
        self.sections.truncate(MAX_WAVEFORM_SECTIONS);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaveformUpdate {
    pub track_id: String,
    pub playback_epoch: Option<String>,
    pub map: TrackWaveformMap,
}

/// Returns `true` when `id` is a safe waveform track identifier (non-empty ASCII
/// without whitespace, control characters, path separators, or `..`).
pub fn is_valid_waveform_track_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_WAVEFORM_TRACK_ID_BYTES
        && id.bytes().all(|b| {
            b.is_ascii()
                && !b.is_ascii_control()
                && !b.is_ascii_whitespace()
                && b != b'/'
                && b != b'\\'
        })
        && !id.contains("..")
}

fn truncate_utf8(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    s.truncate(idx);
}

fn downsample_bins_max_halve(bins: &mut Vec<u8>) {
    if bins.len() <= 1 {
        bins.clear();
        return;
    }
    let new_len = bins.len().div_ceil(2);
    for i in 0..new_len {
        let a = bins[i * 2];
        let b = bins.get(i * 2 + 1).copied().unwrap_or(0);
        bins[i] = a.max(b);
    }
    bins.truncate(new_len);
}

fn waveform_wire_bytes_upper_bound(update: &WaveformUpdate) -> usize {
    let epoch_len = update.playback_epoch.as_ref().map_or(0, String::len);
    let total_bins = update
        .map
        .peaks
        .len()
        .saturating_add(update.map.low.len())
        .saturating_add(update.map.mid.len())
        .saturating_add(update.map.high.len())
        .saturating_add(update.map.vocal.len());

    // Worst-case JSON escapes (\u00XX = 6x per ASCII control byte), 20-digit u64 scalars,
    // and max 96-byte WaveformSection entries guarantee upper_bound >= exact serialized bytes.
    640usize
        .saturating_add(update.track_id.len().saturating_mul(6))
        .saturating_add(epoch_len.saturating_mul(6))
        .saturating_add(total_bins.saturating_mul(4))
        .saturating_add(update.map.beat_times_ms.len().saturating_mul(12))
        .saturating_add(update.map.sections.len().saturating_mul(104))
}

fn waveform_wire_bytes(update: &WaveformUpdate) -> usize {
    struct CountWriter(usize);
    impl std::io::Write for CountWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[derive(Serialize)]
    #[serde(tag = "type", content = "payload", rename_all = "snake_case")]
    enum WireView<'a> {
        WaveformUpdated(&'a WaveformUpdate),
    }

    let mut counter = CountWriter(0);
    let _ = serde_json::to_writer(&mut counter, &WireView::WaveformUpdated(update));
    counter.0
}

fn exceeds_waveform_wire_cap(update: &WaveformUpdate) -> bool {
    waveform_wire_bytes_upper_bound(update) > MAX_WAVEFORM_WIRE_BYTES
        && waveform_wire_bytes(update) > MAX_WAVEFORM_WIRE_BYTES
}

impl WaveformUpdate {
    /// Sanitize identifiers and map fields, then shed optional detail in order
    /// (beats -> lowest-intensity sections -> max-pooled bins) until the
    /// serialized `WsEvent::WaveformUpdated` frame fits within [`MAX_WAVEFORM_WIRE_BYTES`].
    pub fn sanitize_for_wire(&mut self) {
        truncate_utf8(&mut self.track_id, MAX_WAVEFORM_TRACK_ID_BYTES);
        if let Some(epoch) = self.playback_epoch.as_mut() {
            truncate_utf8(epoch, 64);
        }
        self.map.sanitize();

        if waveform_wire_bytes_upper_bound(self) <= MAX_WAVEFORM_WIRE_BYTES {
            return;
        }

        while !self.map.beat_times_ms.is_empty() && exceeds_waveform_wire_cap(self) {
            if self.map.beat_times_ms.len() <= 1 {
                self.map.beat_times_ms.clear();
            } else {
                let new_len = self.map.beat_times_ms.len().div_ceil(2);
                for i in 1..new_len {
                    self.map.beat_times_ms[i] = self.map.beat_times_ms[i * 2];
                }
                self.map.beat_times_ms.truncate(new_len);
            }
        }

        while !self.map.sections.is_empty() && exceeds_waveform_wire_cap(self) {
            if let Some((min_idx, _)) = self
                .map
                .sections
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.intensity)
            {
                self.map.sections.remove(min_idx);
            }
        }

        while !self.map.peaks.is_empty() && exceeds_waveform_wire_cap(self) {
            let was_single = self.map.peaks.len() <= 1;
            for bins in [
                &mut self.map.peaks,
                &mut self.map.low,
                &mut self.map.mid,
                &mut self.map.high,
                &mut self.map.vocal,
            ] {
                downsample_bins_max_halve(bins);
            }
            if !was_single && self.map.bin_width_ms > 0 {
                self.map.bin_width_ms = self.map.bin_width_ms.saturating_mul(2);
            }
        }
    }
}

/// Glass surface treatment layered over the active theme and custom theme.
///
/// Independent of `AppConfig::theme` and `AppConfig::custom_theme`: every
/// palette stays selectable in each mode, and `Off` restores the stock opaque
/// rendering. Stored values this build does not know read as `Off`, so a
/// config written by a newer build still loads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlassMode {
    #[default]
    Off,
    Clear,
    Dark,
}

impl GlassMode {
    /// Every mode in picker order.
    pub const ALL: [Self; 3] = [Self::Off, Self::Clear, Self::Dark];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Clear => "clear",
            Self::Dark => "dark",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clear" => Self::Clear,
            "dark" => Self::Dark,
            _ => Self::Off,
        }
    }

    pub fn is_glass(self) -> bool {
        self != Self::Off
    }
}

impl<'de> Deserialize<'de> for GlassMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Name(String),
            Other(serde::de::IgnoredAny),
        }

        Ok(match Stored::deserialize(deserializer)? {
            Stored::Name(name) => Self::from_str_lossy(&name),
            Stored::Other(_) => Self::Off,
        })
    }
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualizerMode {
    NeonBar,
    Radial,
    Prism,
    Off,
    #[default]
    #[serde(other)]
    Aurora,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsDisplayMode {
    Kinetic,
    ChordChart,
    #[default]
    #[serde(other)]
    Calm,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StagePreferences {
    pub visualizer: VisualizerMode,
    pub lyrics: LyricsDisplayMode,
    pub focus_lyrics: LyricsDisplayMode,
    pub font_scale: f32,
}

impl Default for StagePreferences {
    fn default() -> Self {
        Self {
            visualizer: VisualizerMode::Aurora,
            lyrics: LyricsDisplayMode::Calm,
            focus_lyrics: LyricsDisplayMode::Kinetic,
            font_scale: 1.0,
        }
    }
}

/// What the Cinema player remembers between runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CinemaPreferences {
    pub autoplay: bool,
    pub caption_size_percent: u16,
    pub ambient_mode: bool,
}

impl CinemaPreferences {
    /// The caption sizes the player offers, in percent.
    pub const CAPTION_SIZES: [u16; 7] = [50, 75, 100, 150, 200, 300, 400];

    /// The offered caption size closest to `percent`.
    pub fn nearest_caption_size(percent: u16) -> u16 {
        Self::CAPTION_SIZES
            .into_iter()
            .min_by_key(|size| size.abs_diff(percent))
            .unwrap_or(100)
    }
}

impl Default for CinemaPreferences {
    fn default() -> Self {
        Self {
            autoplay: true,
            caption_size_percent: 100,
            ambient_mode: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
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
    /// Whether similar music follows when the queue runs out.
    pub autoplay_radio: bool,
    pub album_art_adaptive_tint: bool,
    pub audio_output_device: Option<String>,
    pub wasapi_exclusive: bool,
    pub bluetooth_music_mode: bool,
    pub video_preferred_quality: String,
    pub video_sync_native_audio: bool,
    pub ui_density: String,
    pub custom_theme: CustomThemeConfig,
    pub glass_mode: GlassMode,
    pub auto_check_updates: bool,
    pub update_include_prereleases: bool,
    pub window_placement: WindowPlacementConfig,
    pub talk_translate: TalkTranslateConfig,
    pub sheetsage: crate::SheetSageConfig,
    pub hardware_setup_completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_profile: Option<crate::AudioOptimizationProfile>,
    pub waveform_fx_mode: WaveformFxMode,
    pub stage: StagePreferences,
    pub cinema: CinemaPreferences,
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
            autoplay_radio: true,
            album_art_adaptive_tint: false,
            audio_output_device: None,
            wasapi_exclusive: false,
            bluetooth_music_mode: true,
            video_preferred_quality: "1080p".to_string(),
            video_sync_native_audio: true,
            ui_density: "standard".to_string(),
            custom_theme: CustomThemeConfig::default(),
            glass_mode: GlassMode::Off,
            auto_check_updates: true,
            update_include_prereleases: true,
            window_placement: WindowPlacementConfig::default(),
            talk_translate: TalkTranslateConfig::default(),
            sheetsage: crate::SheetSageConfig::default(),
            hardware_setup_completed: false,
            audio_profile: None,
            waveform_fx_mode: WaveformFxMode::Dynamic,
            stage: StagePreferences::default(),
            cinema: CinemaPreferences::default(),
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
    RecommendationChanged {
        track: HiddenRecommendation,
        hidden: bool,
    },
    RecommendationsInvalidated,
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
    WaveformUpdated(WaveformUpdate),
    ChordChartUpdated(crate::ChordChartUpdate),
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HiddenRecommendation {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
}

impl HiddenRecommendation {
    pub fn normalized(self) -> Option<Self> {
        if self.id.is_empty()
            || self.id.len() > 256
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
        {
            return None;
        }
        let label = |s: &str| {
            s.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect::<String>()
        };
        let title = label(&self.title);
        Some(Self {
            title: if title.is_empty() {
                self.id.clone()
            } else {
                title
            },
            artist: label(&self.artist),
            id: self.id,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MusicHomeData {
    pub quick_picks: Vec<Track>,
    pub sections: Vec<MusicHomeSection>,
    pub featured_playlists: Vec<MusicShelfPlaylist>,
}

impl MusicHomeData {
    pub fn retain_recommendations(&mut self, keep: impl Fn(&Track) -> bool) {
        self.quick_picks.retain(&keep);
        for shelf in &mut self.sections {
            shelf.items.retain(&keep);
        }
        self.sections.retain(|shelf| !shelf.items.is_empty());
    }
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
    /// YouTube Music's own best match, when it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<MusicSearchTop>,
    #[serde(default)]
    pub artists: Vec<ArtistCard>,
    #[serde(default)]
    pub albums: Vec<AlbumCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MusicSearchTop {
    Artist(ArtistCard),
    Album(AlbumCard),
    Track(Box<Track>),
}

/// One credited artist. `id` is missing when the source gives only a name.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// An artist as shown on a card. `id` is a YouTube channel ID (`UC…`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistCard {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub thumbnail_url: String,
}

/// An album, EP or single as shown on a card. `id` is an album browse ID (`MPREb_…`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AlbumCard {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    /// アルバム, シングル or EP, in the language the page was requested in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_kind: Option<String>,
    pub thumbnail_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistPage {
    pub id: String,
    pub name: String,
    pub thumbnail_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub top_tracks: Vec<Track>,
    /// The playlist behind the popular songs, for the full list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_tracks_id: Option<String>,
    /// Albums, singles, videos, similar artists: in YouTube Music's order, under its titles.
    /// Neither IDs nor page types tell an album from a single, only the shelf does.
    #[serde(default)]
    pub shelves: Vec<ArtistShelf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuffle_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistShelf {
    pub title: String,
    pub items: Vec<CatalogCard>,
    /// Where the rest of the shelf is, when it is longer than what the page shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<CatalogMore>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CatalogMore {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CatalogCard {
    Album(AlbumCard),
    Artist(ArtistCard),
    Playlist(MusicShelfPlaylist),
    Track(Box<Track>),
}

/// One line of an album. A track this account cannot play stays on the page, greyed out.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AlbumTrack {
    pub number: u32,
    pub playable: bool,
    pub track: Track,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AlbumPage {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub thumbnail_url: String,
    #[serde(default)]
    pub artists: Vec<ArtistRef>,
    pub tracks: Vec<AlbumTrack>,
    /// The album as a playlist (`OLAK5uy_…`), for sharing and saving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_id: Option<String>,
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
pub struct QueueCopySummary {
    pub track_count: usize,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistProposal {
    pub proposal_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_copy: Option<QueueCopySummary>,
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
                output: None,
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
            "output_revision",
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
            minutes: Some(1),
            remaining_ms: 60_000,
            fading: false,
            fired: false,
        };
        let prog_dec: VideoProgressItem =
            serde_json::from_str(&serde_json::to_string(&prog).unwrap()).unwrap();
        let sleep_dec: SleepTimerStatus =
            serde_json::from_str(&serde_json::to_string(&sleep).unwrap()).unwrap();
        assert_eq!(prog_dec, prog);
        assert_eq!(sleep_dec, sleep);
        let mut legacy = serde_json::to_value(&sleep).unwrap();
        legacy.as_object_mut().unwrap().remove("minutes");
        let old_status: SleepTimerStatus = serde_json::from_value(legacy).unwrap();
        assert_eq!(old_status.minutes, None);
        assert_eq!(old_status.remaining_ms, 60_000);
        assert!(!old_status.fired);
    }

    #[test]
    fn a_sleep_timer_report_only_grows_a_field_when_the_timer_fired() {
        let running = SleepTimerStatus {
            active: true,
            mode: "countdown".to_string(),
            minutes: Some(1),
            remaining_ms: 60_000,
            fading: false,
            fired: false,
        };
        // What every client has always been sent.
        assert_eq!(
            serde_json::to_value(WsEvent::SleepTimer(running)).unwrap(),
            serde_json::json!({
                "type": "sleep_timer",
                "payload": {
                    "active": true,
                    "mode": "countdown",
                    "minutes": 1,
                    "remaining_ms": 60_000,
                    "fading": false
                }
            })
        );
        let fired = WsEvent::SleepTimer(SleepTimerStatus {
            mode: "off".to_string(),
            fired: true,
            ..SleepTimerStatus::default()
        });
        let sent = serde_json::to_value(&fired).unwrap();
        assert_eq!(
            sent["payload"],
            serde_json::json!({
                "active": false,
                "mode": "off",
                "remaining_ms": 0,
                "fading": false,
                "fired": true
            })
        );
        assert_eq!(serde_json::from_value::<WsEvent>(sent).unwrap(), fired);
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
    fn lyrics_sanitize_drops_whitespace_only_timing_and_partial_byte_budget_rows() {
        let make_line = |text: String, words: &[&str]| LyricLine {
            time_ms: 0,
            end_ms: None,
            text,
            translation: None,
            words: words
                .iter()
                .map(|word| LyricWord {
                    start_ms: 0,
                    end_ms: None,
                    text: (*word).to_string(),
                })
                .collect(),
            vocal_curve_ms: Vec::new(),
        };
        let mut lines = vec![
            make_line("星空".into(), &[" ", "　"]),
            make_line("a b".into(), &["a", " ", "b"]),
        ];
        let available = MAX_LYRIC_TOTAL_TEXT_BYTES - "星空a ba b夜".len() - 1;
        lines.extend(
            (0..available)
                .step_by(MAX_LYRIC_LINE_CHARS)
                .map(|i| make_line("x".repeat((available - i).min(MAX_LYRIC_LINE_CHARS)), &[])),
        );
        lines.push(make_line("夜".into(), &[" ", "夜"]));
        let mut bundle = LyricsBundle {
            track_id: "truncated".into(),
            synced: true,
            instrumental: false,
            source: "test".into(),
            lines,
            plain: None,
        };
        bundle.sanitize();
        assert!(bundle.lines[0].words.is_empty());
        assert_eq!(bundle.lines[1].words[1].text, " ");
        let last = bundle.lines.last().unwrap();
        assert_eq!(last.text, "夜");
        assert!(last.words.is_empty());
    }

    #[test]
    fn lyrics_sanitize_strips_html_markup_but_preserves_math_and_hearts() {
        let mut bundle = LyricsBundle {
            track_id: "t-html".to_string(),
            synced: true,
            instrumental: false,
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
        assert_eq!(
            strip_html_markup(&unterminated_then_gt),
            unterminated_then_gt
        );

        let nested_quotes = format!("{}>", "<a \"<b '".repeat(15_000));
        assert!(strip_html_markup(&nested_quotes).len() < nested_quotes.len());

        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "strip_html_markup took too long on adversarial inputs: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn waveform_types_and_ws_event_serde_roundtrip() {
        let mut map = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 4,
            duration_ms: 215_000,
            covered_ms: 120_000,
            bin_width_ms: 1_000,
            is_complete: false,
            peaks: vec![10, 80, 255],
            low: vec![20, 90, 200],
            mid: vec![15, 70, 180],
            high: vec![5, 40, 160],
            vocal: vec![0, 55, 220],
            bpm: Some(128.5),
            beat_offset_ms: 240,
            beat_times_ms: vec![240, 707, 1174],
            sections: vec![
                WaveformSection {
                    start_ms: 0,
                    end_ms: 30_000,
                    kind: WaveformSectionKind::Intro,
                    intensity: 70,
                },
                WaveformSection {
                    start_ms: 30_000,
                    end_ms: 90_000,
                    kind: WaveformSectionKind::Drop,
                    intensity: 240,
                },
            ],
            peak_drop_ms: Some(30_000),
            climax_ms: Some(75_000),
            dynamic_range_db: Some(9.5),
        };
        map.sanitize();

        let update = WaveformUpdate {
            track_id: "local:abc_123.wav".to_string(),
            playback_epoch: Some("epoch-7".to_string()),
            map: map.clone(),
        };

        let map_json = serde_json::to_string(&map).unwrap();
        let decoded_map: TrackWaveformMap = serde_json::from_str(&map_json).unwrap();
        assert_eq!(decoded_map, map);

        let update_json = serde_json::to_string(&update).unwrap();
        let decoded_update: WaveformUpdate = serde_json::from_str(&update_json).unwrap();
        assert_eq!(decoded_update, update);

        let event = WsEvent::WaveformUpdated(update);
        let event_json = serde_json::to_string(&event).unwrap();
        assert!(event_json.contains("\"type\":\"waveform_updated\""));
        let decoded_event: WsEvent = serde_json::from_str(&event_json).unwrap();
        assert_eq!(decoded_event, event);
    }

    #[test]
    fn app_config_json_without_waveform_fx_mode_defaults_to_dynamic() {
        let mut config_val = serde_json::to_value(AppConfig::default()).unwrap();
        config_val
            .as_object_mut()
            .unwrap()
            .remove("waveform_fx_mode");
        let loaded: AppConfig = serde_json::from_value(config_val).unwrap();
        assert_eq!(loaded.waveform_fx_mode, WaveformFxMode::Dynamic);

        let custom = AppConfig {
            waveform_fx_mode: WaveformFxMode::Subtle,
            ..AppConfig::default()
        };
        let roundtrip: AppConfig =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(roundtrip.waveform_fx_mode, WaveformFxMode::Subtle);
    }

    #[test]
    fn waveform_fx_mode_helpers() {
        assert_eq!(WaveformFxMode::default(), WaveformFxMode::Dynamic);
        assert_eq!(WaveformFxMode::Dynamic.as_str(), "dynamic");
        assert_eq!(WaveformFxMode::Subtle.as_str(), "subtle");
        assert_eq!(WaveformFxMode::Off.as_str(), "off");

        assert_eq!(
            WaveformFxMode::from_str_lossy("dynamic"),
            WaveformFxMode::Dynamic
        );
        assert_eq!(
            WaveformFxMode::from_str_lossy("  SUBTLE "),
            WaveformFxMode::Subtle
        );
        assert_eq!(WaveformFxMode::from_str_lossy("Off\n"), WaveformFxMode::Off);
        assert_eq!(
            WaveformFxMode::from_str_lossy("unknown"),
            WaveformFxMode::Dynamic
        );

        assert_eq!(WaveformFxMode::Dynamic.cycle_next(), WaveformFxMode::Subtle);
        assert_eq!(WaveformFxMode::Subtle.cycle_next(), WaveformFxMode::Off);
        assert_eq!(WaveformFxMode::Off.cycle_next(), WaveformFxMode::Dynamic);
    }

    #[test]
    fn glass_mode_defaults_to_off_for_new_and_legacy_configs() {
        assert_eq!(GlassMode::default(), GlassMode::Off);
        assert_eq!(AppConfig::default().glass_mode, GlassMode::Off);

        let mut legacy_json = serde_json::to_value(AppConfig::default()).unwrap();
        legacy_json.as_object_mut().unwrap().remove("glass_mode");
        let loaded: AppConfig = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(loaded.glass_mode, GlassMode::Off);

        let mut legacy_toml = toml::Value::try_from(AppConfig::default()).unwrap();
        legacy_toml.as_table_mut().unwrap().remove("glass_mode");
        let loaded: AppConfig = toml::from_str(&toml::to_string(&legacy_toml).unwrap()).unwrap();
        assert_eq!(loaded.glass_mode, GlassMode::Off);
    }

    #[test]
    fn glass_mode_serializes_as_off_clear_dark_in_json_and_toml() {
        for (mode, name) in [
            (GlassMode::Off, "off"),
            (GlassMode::Clear, "clear"),
            (GlassMode::Dark, "dark"),
        ] {
            assert_eq!(mode.as_str(), name);
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{name}\""));

            let config = AppConfig {
                glass_mode: mode,
                ..AppConfig::default()
            };
            let json = serde_json::to_value(&config).unwrap();
            assert_eq!(json["glass_mode"], name);
            let from_json: AppConfig = serde_json::from_value(json).unwrap();
            assert_eq!(from_json.glass_mode, mode);

            let text = toml::to_string(&config).unwrap();
            assert!(text.contains(&format!("glass_mode = \"{name}\"")), "{text}");
            let from_toml: AppConfig = toml::from_str(&text).unwrap();
            assert_eq!(from_toml.glass_mode, mode);
        }
    }

    #[test]
    fn glass_mode_unknown_or_malformed_values_degrade_to_off() {
        for (raw, expected) in [
            (r#""clear""#, GlassMode::Clear),
            (r#"" Dark ""#, GlassMode::Dark),
            (r#""frosted""#, GlassMode::Off),
            (r#""""#, GlassMode::Off),
            ("null", GlassMode::Off),
            ("7", GlassMode::Off),
            ("true", GlassMode::Off),
            (r#"["clear"]"#, GlassMode::Off),
            (r#"{"mode":"dark"}"#, GlassMode::Off),
        ] {
            let parsed: GlassMode = serde_json::from_str(raw).unwrap();
            assert_eq!(parsed, expected, "{raw}");
        }

        let config = AppConfig {
            theme: "kyoto-washi".to_string(),
            cache_max_mb: 4096,
            ..AppConfig::default()
        };
        for unknown in [
            toml::Value::String("frosted".to_string()),
            toml::Value::Integer(5),
            toml::Value::Boolean(true),
        ] {
            let mut document = toml::Value::try_from(&config).unwrap();
            let table = document.as_table_mut().unwrap();
            table.insert("glass_mode".to_string(), unknown);
            let loaded: AppConfig = toml::from_str(&toml::to_string(&document).unwrap()).unwrap();
            assert_eq!(loaded.glass_mode, GlassMode::Off);
            assert_eq!(loaded.theme, "kyoto-washi");
            assert_eq!(loaded.cache_max_mb, 4096);
        }
    }

    #[test]
    fn glass_mode_coexists_with_every_theme_and_the_custom_theme() {
        for mode in GlassMode::ALL {
            for theme in CANONICAL_THEMES {
                for custom_enabled in [false, true] {
                    let config = AppConfig {
                        theme: (*theme).to_string(),
                        glass_mode: mode,
                        custom_theme: CustomThemeConfig {
                            enabled: custom_enabled,
                            accent_hex: Some("#ff8800".to_string()),
                            ..CustomThemeConfig::default()
                        },
                        ..AppConfig::default()
                    };
                    let text = toml::to_string(&config).unwrap();
                    let loaded: AppConfig = toml::from_str(&text).unwrap();
                    assert_eq!(loaded.glass_mode, mode);
                    assert_eq!(loaded.theme, *theme);
                    assert_eq!(loaded.custom_theme.enabled, custom_enabled);
                    assert_eq!(loaded.custom_theme.accent_hex.as_deref(), Some("#ff8800"));
                }
            }
        }
    }

    #[test]
    fn glass_mode_helpers() {
        assert_eq!(
            GlassMode::ALL,
            [GlassMode::Off, GlassMode::Clear, GlassMode::Dark]
        );
        assert!(!GlassMode::Off.is_glass());
        assert!(GlassMode::Clear.is_glass());
        assert!(GlassMode::Dark.is_glass());
        for mode in GlassMode::ALL {
            assert_eq!(GlassMode::from_str_lossy(mode.as_str()), mode);
        }
    }

    #[test]
    fn waveform_track_id_validation() {
        assert!(is_valid_waveform_track_id("local:abc_123.wav"));
        assert!(is_valid_waveform_track_id("dQw4w9WgXcQ"));
        assert!(is_valid_waveform_track_id("yt-1_2:3.opus"));
        assert!(is_valid_waveform_track_id(
            &"a".repeat(MAX_WAVEFORM_TRACK_ID_BYTES)
        ));

        assert!(!is_valid_waveform_track_id(""));
        assert!(!is_valid_waveform_track_id(".."));
        assert!(!is_valid_waveform_track_id("local:../secret"));
        assert!(!is_valid_waveform_track_id("local:a..b"));
        assert!(!is_valid_waveform_track_id("dir/track"));
        assert!(!is_valid_waveform_track_id("dir\\track"));
        assert!(!is_valid_waveform_track_id("has space"));
        assert!(!is_valid_waveform_track_id("has\ttab"));
        assert!(!is_valid_waveform_track_id("ctrl\x00id"));
        assert!(!is_valid_waveform_track_id("ctrl\x7fid"));
        assert!(!is_valid_waveform_track_id("non_ascii_あ"));
        assert!(!is_valid_waveform_track_id(
            &"a".repeat(MAX_WAVEFORM_TRACK_ID_BYTES + 1)
        ));
    }

    #[test]
    fn waveform_map_sanitize_normalizes_bounds_and_arrays() {
        let mut map = TrackWaveformMap {
            version: 0,
            revision: 2,
            duration_ms: 100_000,
            covered_ms: 150_000,
            bin_width_ms: 500,
            is_complete: true,
            peaks: vec![200; 300],
            low: vec![100; 5],
            mid: vec![50],
            high: vec![],
            vocal: vec![120; 250],
            bpm: Some(f32::NAN),
            beat_offset_ms: 100,
            beat_times_ms: (0..700)
                .rev()
                .map(|i| i * 100)
                .chain([500, 500, 120_000])
                .collect(),
            sections: (0..30)
                .map(|i| WaveformSection {
                    start_ms: (29 - i) * 3_000,
                    end_ms: (29 - i) * 3_000 + 2_000,
                    kind: WaveformSectionKind::Chorus,
                    intensity: (i as u8) * 5,
                })
                .chain([
                    WaveformSection {
                        start_ms: 50_000,
                        end_ms: 40_000,
                        kind: WaveformSectionKind::Bridge,
                        intensity: 10,
                    },
                    WaveformSection {
                        start_ms: 110_000,
                        end_ms: 120_000,
                        kind: WaveformSectionKind::Outro,
                        intensity: 20,
                    },
                ])
                .collect(),
            peak_drop_ms: Some(140_000),
            climax_ms: Some(90_000),
            dynamic_range_db: Some(f32::INFINITY),
        };
        map.sanitize();

        assert_eq!(map.version, WAVEFORM_VERSION);
        assert_eq!(map.covered_ms, 100_000);
        assert_eq!(map.peak_drop_ms, Some(100_000));
        assert_eq!(map.climax_ms, Some(90_000));
        assert_eq!(map.bpm, None);
        assert_eq!(map.dynamic_range_db, None);

        for bins in [&map.peaks, &map.low, &map.mid, &map.high, &map.vocal] {
            assert_eq!(bins.len(), MAX_WAVEFORM_BINS);
        }
        assert_eq!(map.low[5], 0);
        assert_eq!(map.high[0], 0);

        assert!(map.beat_times_ms.len() <= MAX_WAVEFORM_BEATS);
        assert!(map.beat_times_ms.windows(2).all(|w| w[0] < w[1]));
        assert!(
            map.beat_times_ms
                .iter()
                .all(|&b| u64::from(b) <= map.duration_ms)
        );

        assert_eq!(map.sections.len(), MAX_WAVEFORM_SECTIONS);
        assert!(
            map.sections
                .iter()
                .all(|s| s.end_ms > s.start_ms && s.end_ms <= map.duration_ms)
        );
        assert!(
            map.sections
                .windows(2)
                .all(|w| (w[0].start_ms, w[0].end_ms) <= (w[1].start_ms, w[1].end_ms))
        );

        map.bpm = Some(5.0);
        map.dynamic_range_db = Some(-3.0);
        map.sanitize();
        assert_eq!(map.bpm, Some(30.0));
        assert_eq!(map.dynamic_range_db, Some(0.0));

        map.bpm = Some(999.0);
        map.dynamic_range_db = Some(120.0);
        map.sanitize();
        assert_eq!(map.bpm, Some(300.0));
        assert_eq!(map.dynamic_range_db, Some(60.0));
    }

    #[test]
    fn waveform_update_sanitize_for_wire_enforces_wire_budget() {
        // 1. Pre-sanitize oversized payload (oversized UTF-8 strings, extra bins/beats/sections).
        let mut oversized = WaveformUpdate {
            track_id: format!("{}あいう", "x".repeat(MAX_WAVEFORM_TRACK_ID_BYTES - 1)),
            playback_epoch: Some(format!("{}えお", "e".repeat(63))),
            map: TrackWaveformMap {
                version: 0,
                revision: 99,
                duration_ms: 4_000_000_000,
                covered_ms: 4_000_000_000,
                bin_width_ms: 1_000,
                is_complete: true,
                peaks: vec![255; 1_000],
                low: vec![254; 1_000],
                mid: vec![253; 1_000],
                high: vec![252; 1_000],
                vocal: vec![251; 1_000],
                bpm: Some(174.0),
                beat_offset_ms: 123,
                beat_times_ms: (0..2_000u32).map(|i| 3_000_000_000 + i * 500).collect(),
                sections: (0..40u64)
                    .map(|i| WaveformSection {
                        start_ms: 3_000_000_000 + i * 10_000,
                        end_ms: 3_000_000_000 + i * 10_000 + 9_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: (i as u8) * 5,
                    })
                    .collect(),
                peak_drop_ms: Some(2_000_000_000),
                climax_ms: Some(3_000_000_000),
                dynamic_range_db: Some(12.5),
            },
        };

        let oversized_before = serde_json::to_vec(&WsEvent::WaveformUpdated(oversized.clone()))
            .unwrap()
            .len();
        assert!(oversized_before > MAX_WAVEFORM_WIRE_BYTES);
        oversized.sanitize_for_wire();
        let oversized_after = serde_json::to_vec(&WsEvent::WaveformUpdated(oversized.clone()))
            .unwrap()
            .len();
        assert!(oversized_after <= MAX_WAVEFORM_WIRE_BYTES);

        // 2. Post-sanitize max-bounds adversarial payload that still exceeds 14 KiB
        //    even after map.sanitize() caps bins/beats/sections.
        let mut max_bounds = WaveformUpdate {
            track_id: "\x00".repeat(MAX_WAVEFORM_TRACK_ID_BYTES),
            playback_epoch: Some("\x00".repeat(64)),
            map: TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: u32::MAX,
                duration_ms: u64::MAX,
                covered_ms: u64::MAX,
                bin_width_ms: u64::MAX,
                is_complete: true,
                peaks: vec![255; MAX_WAVEFORM_BINS],
                low: vec![254; MAX_WAVEFORM_BINS],
                mid: vec![253; MAX_WAVEFORM_BINS],
                high: vec![252; MAX_WAVEFORM_BINS],
                vocal: vec![251; MAX_WAVEFORM_BINS],
                bpm: Some(174.12345),
                beat_offset_ms: u32::MAX,
                beat_times_ms: (0..MAX_WAVEFORM_BEATS as u32)
                    .map(|i| 4_000_000_000 + i * 500)
                    .collect(),
                sections: (0..MAX_WAVEFORM_SECTIONS as u64)
                    .map(|i| WaveformSection {
                        start_ms: 10_000_000_000_000_000_000 + i * 10_000,
                        end_ms: 10_000_000_000_000_000_000 + i * 10_000 + 9_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 255,
                    })
                    .collect(),
                peak_drop_ms: Some(u64::MAX),
                climax_ms: Some(u64::MAX),
                dynamic_range_db: Some(12.34567),
            },
        };

        let before_bytes = serde_json::to_vec(&WsEvent::WaveformUpdated(max_bounds.clone()))
            .unwrap()
            .len();
        assert!(
            before_bytes > MAX_WAVEFORM_WIRE_BYTES,
            "adversarial input should exceed wire budget before sanitization (got {before_bytes})"
        );
        assert_eq!(waveform_wire_bytes(&max_bounds), before_bytes);

        max_bounds.sanitize_for_wire();

        assert!(max_bounds.track_id.len() <= MAX_WAVEFORM_TRACK_ID_BYTES);
        assert!(max_bounds.playback_epoch.as_ref().unwrap().len() <= 64);

        let after_bytes = serde_json::to_vec(&WsEvent::WaveformUpdated(max_bounds.clone()))
            .unwrap()
            .len();
        assert!(
            after_bytes <= MAX_WAVEFORM_WIRE_BYTES,
            "serialized WsEvent::WaveformUpdated exceeded wire limit: {after_bytes} > {MAX_WAVEFORM_WIRE_BYTES}"
        );
        assert_eq!(waveform_wire_bytes(&max_bounds), after_bytes);
        assert_eq!(max_bounds.map.peaks.len(), max_bounds.map.low.len());
        assert_eq!(max_bounds.map.peaks.len(), max_bounds.map.mid.len());
        assert_eq!(max_bounds.map.peaks.len(), max_bounds.map.high.len());
        assert_eq!(max_bounds.map.peaks.len(), max_bounds.map.vocal.len());

        // 3. Verify bin downsampling preserves peaks via max pooling.
        let mut bins = vec![10, 250, 40, 120, 77];
        downsample_bins_max_halve(&mut bins);
        assert_eq!(bins, vec![250, 120, 77]);
        downsample_bins_max_halve(&mut bins);
        assert_eq!(bins, vec![250, 77]);
        downsample_bins_max_halve(&mut bins);
        assert_eq!(bins, vec![250]);
        downsample_bins_max_halve(&mut bins);
        assert!(bins.is_empty());
    }

    #[test]
    fn waveform_map_sanitize_thins_beats_by_power_of_two_halving() {
        let mut map = TrackWaveformMap {
            duration_ms: 400_000,
            beat_times_ms: (0..576u32).map(|i| 250 + i * 500).collect(),
            ..TrackWaveformMap::default()
        };
        map.sanitize();

        assert_eq!(map.beat_times_ms.len(), 288);
        assert_eq!(map.beat_times_ms[0], 250);
        assert!(
            map.beat_times_ms.windows(2).all(|w| w[1] - w[0] == 1_000),
            "expected constant half-time delta of 1000ms"
        );

        let mut longer = TrackWaveformMap {
            duration_ms: 800_000,
            beat_times_ms: (0..1_152u32).map(|i| 100 + i * 500).collect(),
            ..TrackWaveformMap::default()
        };
        longer.sanitize();

        assert_eq!(longer.beat_times_ms.len(), 288);
        assert_eq!(longer.beat_times_ms[0], 100);
        assert!(
            longer
                .beat_times_ms
                .windows(2)
                .all(|w| w[1] - w[0] == 2_000),
            "expected constant quarter-time delta of 2000ms"
        );
    }

    #[test]
    fn waveform_wire_fast_path_and_in_place_halving_accuracy() {
        // Verify in-place halving handles empty, singleton, even, and odd lengths without reallocating.
        let mut empty: Vec<u8> = Vec::new();
        downsample_bins_max_halve(&mut empty);
        assert!(empty.is_empty());

        let mut single = vec![42];
        downsample_bins_max_halve(&mut single);
        assert!(single.is_empty());

        let mut even = vec![12, 99, 180, 40, 5, 6, 255, 0];
        let even_ptr = even.as_ptr();
        let even_cap = even.capacity();
        downsample_bins_max_halve(&mut even);
        assert_eq!(even, vec![99, 180, 6, 255]);
        assert_eq!(even.as_ptr(), even_ptr);
        assert_eq!(even.capacity(), even_cap);

        let mut odd = vec![3, 19, 88, 12, 200, 150, 73];
        let odd_ptr = odd.as_ptr();
        let odd_cap = odd.capacity();
        downsample_bins_max_halve(&mut odd);
        assert_eq!(odd, vec![19, 88, 200, 73]);
        downsample_bins_max_halve(&mut odd);
        assert_eq!(odd, vec![88, 200]);
        assert_eq!(odd.as_ptr(), odd_ptr);
        assert_eq!(odd.capacity(), odd_cap);

        // Verify analytical upper bound >= real serialized size across small, typical, and max-escaped inputs,
        // and fast-path leaves normal updates untouched.
        let small = WaveformUpdate {
            track_id: "dQw4w9WgXcQ".to_string(),
            playback_epoch: Some("epoch-1700000000".to_string()),
            map: TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: 7,
                duration_ms: 213_000,
                covered_ms: 213_000,
                bin_width_ms: 887,
                is_complete: true,
                peaks: (0..120u8).collect(),
                low: (0..120u8).map(|v| v / 2).collect(),
                mid: (0..120u8).map(|v| v / 3).collect(),
                high: (0..120u8).map(|v| v / 4).collect(),
                vocal: (0..120u8).map(|v| v / 5).collect(),
                bpm: Some(113.0),
                beat_offset_ms: 420,
                beat_times_ms: (0..200u32).map(|i| 420 + i * 530).collect(),
                sections: vec![
                    WaveformSection {
                        start_ms: 0,
                        end_ms: 30_000,
                        kind: WaveformSectionKind::Intro,
                        intensity: 90,
                    },
                    WaveformSection {
                        start_ms: 30_000,
                        end_ms: 95_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 220,
                    },
                ],
                peak_drop_ms: Some(30_000),
                climax_ms: Some(75_000),
                dynamic_range_db: Some(11.5),
            },
        };
        assert!(waveform_wire_bytes_upper_bound(&small) >= waveform_wire_bytes(&small));
        assert!(waveform_wire_bytes_upper_bound(&small) <= MAX_WAVEFORM_WIRE_BYTES);

        let mut fast_path = small.clone();
        fast_path.sanitize_for_wire();
        assert_eq!(fast_path, small);

        // Adversarial scalar-max empty-array case must still satisfy upper_bound >= exact bytes.
        let scalar_max = WaveformUpdate {
            track_id: "\x01\"\\\x1f".repeat(32),
            playback_epoch: Some("\x00\n\r\t".repeat(16)),
            map: TrackWaveformMap {
                version: u8::MAX,
                revision: u32::MAX,
                duration_ms: u64::MAX,
                covered_ms: u64::MAX,
                bin_width_ms: u64::MAX,
                is_complete: false,
                peaks: Vec::new(),
                low: Vec::new(),
                mid: Vec::new(),
                high: Vec::new(),
                vocal: Vec::new(),
                bpm: Some(299.99997),
                beat_offset_ms: u32::MAX,
                beat_times_ms: Vec::new(),
                sections: (0..MAX_WAVEFORM_SECTIONS as u64)
                    .map(|i| WaveformSection {
                        start_ms: u64::MAX - 100 + i,
                        end_ms: u64::MAX - 50 + i,
                        kind: WaveformSectionKind::Chorus,
                        intensity: u8::MAX,
                    })
                    .collect(),
                peak_drop_ms: Some(u64::MAX),
                climax_ms: Some(u64::MAX),
                dynamic_range_db: Some(59.999996),
            },
        };
        assert!(waveform_wire_bytes_upper_bound(&scalar_max) >= waveform_wire_bytes(&scalar_max));
    }
}
