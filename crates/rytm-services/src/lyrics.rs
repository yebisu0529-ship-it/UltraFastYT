//! LRCLIB (https://lrclib.net) lyrics client plus a self-contained `.lrc`
//! parser, plus title/artist hygiene helpers for the noisy metadata YouTube
//! and YouTube Music attach to their uploads.
//!
//! The parser accepts the common LRC dialects: `[mm:ss]`, `[mm:ss.xx]`,
//! `[mm:ss.xxx]`, several timestamps on one line, the global
//! `[offset:+/-ms]` tag, metadata tags (`[ar:...]`, ...), CJK/UTF-8 text and
//! enhanced word-level `<mm:ss.xx>` tags (stripped from the displayed text).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::USER_AGENT;
use rytm_core::{LyricLine, LyricWord, LyricsBundle};
use serde::Deserialize;

use crate::error::{Result, ServiceError};

const LRCLIB_BASE: &str = "https://lrclib.net";
const LYRICS_OVH_BASE: &str = "https://api.lyrics.ovh";
const USER_AGENT_VALUE: &str = concat!("UltraFastYT/", env!("CARGO_PKG_VERSION"));
const GET_TIMEOUT: Duration = Duration::from_secs(6);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);
const TIMED_UPGRADE_TIMEOUT: Duration = Duration::from_secs(2);
const CLEANED_LOOKUP_HEDGE_DELAY: Duration = Duration::from_millis(180);
const LYRICS_CACHE_CAPACITY: usize = 256;
const LYRICS_POSITIVE_TTL: Duration = Duration::from_secs(30 * 60);
const LYRICS_NEGATIVE_TTL: Duration = Duration::from_secs(5 * 60);
/// It answers with lyrics in about a second, but takes six or more to say it has none.
const LYRICS_OVH_TIMEOUT: Duration = Duration::from_millis(2_500);
const MAX_LYRICS_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(ServiceError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("response Content-Length {len} exceeds {max_bytes} bytes"),
        )));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if buf.len() + chunk.len() > max_bytes {
            return Err(ServiceError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("response body exceeds {max_bytes} bytes"),
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub(crate) async fn read_bounded_text(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<String> {
    let bytes = read_bounded_bytes(response, max_bytes).await?;
    String::from_utf8(bytes).map_err(|err| {
        ServiceError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("response body is not valid UTF-8: {err}"),
        ))
    })
}

pub(crate) async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<T> {
    let bytes = read_bounded_bytes(response, max_bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Response payload from `https://api.lyrics.ovh/v1/{artist}/{title}`.
#[derive(Debug, Deserialize)]
struct LyricsOvhResponse {
    #[serde(default)]
    lyrics: Option<String>,
}

/// One LRCLIB hit (used by both `/api/get` and `/api/search`).
#[derive(Debug, Deserialize)]
struct LrclibHit {
    #[serde(default, rename = "trackName")]
    track_name: Option<String>,
    #[serde(default, rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    /// Track length in whole seconds; absent on some responses.
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: Option<bool>,
}

/// Parse an `.lrc` document into chronologically sorted [`LyricLine`]s.
///
/// Behaviour:
/// - `[mm:ss]`, `[mm:ss.xx]` and `[mm:ss.xxx]` stamps are supported (1-3
///   fractional digits scale to milliseconds, more digits are truncated);
/// - several timestamps on one line duplicate the line
///   (`[00:12.00][01:05.00]Chorus` produces two entries);
/// - `[offset:+/-ms]` shifts every stamp (positive = lyrics appear sooner);
/// - metadata tags (`[ar:...]`, `[ti:...]`, `[by:...]`, `[length:...]`, ...)
///   are skipped;
/// - enhanced word tags `<mm:ss.xx>` are stripped from the text;
/// - output is sorted by `time_ms` (stable, so equal stamps keep their
///   source order) and each line's `end_ms` is filled with the next line's
///   `time_ms` — the last line keeps `None`.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut parsed: Vec<LyricLine> = Vec::new();
    let mut offset_ms: i64 = 0;

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(after_open) = line.strip_prefix('[')
            && let Some(close) = after_open.find(']')
        {
            let tag = after_open[..close].trim();
            let tail = &after_open[close + 1..];
            if let Some(stamp) = parse_time_tag(tag)
                && !tail.trim_start().starts_with('[')
            {
                let (text, words) = parse_enhanced_words(tail, stamp);
                parsed.push(LyricLine {
                    time_ms: stamp,
                    end_ms: None,
                    text,
                    translation: None,
                    words,
                    vocal_curve_ms: Vec::new(),
                });
                continue;
            }
        }

        let mut stamps: Vec<u64> = Vec::new();
        let mut rest = line;

        // Consume leading bracket tags until a non-tag prefix remains.
        loop {
            let Some(after_open) = rest.strip_prefix('[') else {
                break;
            };
            let Some(close) = after_open.find(']') else {
                break;
            };
            let tag = after_open[..close].trim();
            let tail = &after_open[close + 1..];

            if let Some(ms) = parse_time_tag(tag) {
                stamps.push(ms);
                rest = tail;
            } else if let Some((key, value)) = tag.split_once(':')
                && key.trim().eq_ignore_ascii_case("offset")
            {
                if let Ok(shift) = value.trim().parse::<i64>() {
                    offset_ms = shift;
                }
                rest = tail;
            } else if tag.contains(':') {
                rest = tail; // metadata tag such as [ar:...] / [ti:...]
            } else {
                break; // literal text that merely starts with '['
            }
        }

        if stamps.is_empty() {
            continue; // untimed lines carry no sync information
        }

        for stamp in stamps {
            let (text, words) = parse_enhanced_words(rest, stamp);
            parsed.push(LyricLine {
                time_ms: stamp,
                end_ms: None,
                text,
                translation: None,
                words,
                vocal_curve_ms: Vec::new(),
            });
        }
    }

    if offset_ms != 0 {
        let earlier = offset_ms > 0;
        let shift = offset_ms.unsigned_abs();
        let shift_ts = |ts: u64| {
            if earlier {
                ts.saturating_sub(shift)
            } else {
                ts.saturating_add(shift)
            }
        };
        for entry in &mut parsed {
            entry.time_ms = shift_ts(entry.time_ms);
            for word in &mut entry.words {
                word.start_ms = shift_ts(word.start_ms);
                word.end_ms = word.end_ms.map(shift_ts);
            }
        }
    }

    parsed.sort_by_key(|entry| entry.time_ms);

    for index in 0..parsed.len() {
        let next_time = parsed.get(index + 1).map(|next| next.time_ms);
        parsed[index].end_ms = next_time;
    }

    parsed
}

/// Parse the inside of a bracket as an LRC timestamp, in milliseconds.
fn parse_time_tag(tag: &str) -> Option<u64> {
    let (minutes_raw, seconds_raw) = tag.split_once(':')?;
    let minutes: u64 = minutes_raw.trim().parse().ok()?;

    let (seconds_raw, fraction_raw) = match seconds_raw.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (seconds_raw, None),
    };
    let seconds: u64 = seconds_raw.trim().parse().ok()?;

    let fraction_ms = match fraction_raw {
        Some(fraction) if !fraction.is_empty() => {
            if !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let clamped = &fraction[..fraction.len().min(3)];
            let digits = clamped.len();
            let value: u64 = clamped.parse().ok()?;
            value * 10u64.pow(3 - digits as u32)
        }
        _ => 0,
    };

    minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(fraction_ms)
}

/// Parse enhanced-LRC A2 `<mm:ss(.xx|.xxx)>` inline word timestamps.
///
/// Returns the cleaned line text and, when at least one valid `<...>` word
/// timestamp is present, word entries whose concatenated `text` equals the
/// cleaned line text. Lines without `<...>` timestamp tags return an empty
/// `words` vector.
fn parse_enhanced_words(raw: &str, line_time_ms: u64) -> (String, Vec<LyricWord>) {
    let trimmed = raw.trim();
    if !trimmed.contains('<') {
        return (trimmed.to_string(), Vec::new());
    }
    let mut plain_text = String::with_capacity(trimmed.len());
    let mut segments: Vec<(u64, String)> = Vec::new();
    let mut current_start: Option<u64> = None;
    let mut current_buf = String::new();
    let mut saw_word_tag = false;
    let mut rest = trimmed;

    while let Some(open) = rest.find('<') {
        let chunk = &rest[..open];
        plain_text.push_str(chunk);
        current_buf.push_str(chunk);

        match rest[open..].find('>') {
            Some(close) => {
                let inside = rest[open + 1..open + close].trim();
                rest = &rest[open + close + 1..];
                if let Some(ts) = parse_time_tag(inside) {
                    saw_word_tag = true;
                    if !current_buf.is_empty() {
                        segments.push((
                            current_start.unwrap_or(line_time_ms),
                            std::mem::take(&mut current_buf),
                        ));
                    }
                    current_start = Some(ts);
                }
            }
            None => {
                plain_text.push('<');
                current_buf.push('<');
                rest = &rest[open + 1..];
            }
        }
    }

    plain_text.push_str(rest);
    current_buf.push_str(rest);
    let mut trailing_end_ms: Option<u64> = None;
    if !current_buf.trim().is_empty() {
        segments.push((current_start.unwrap_or(line_time_ms), current_buf));
    } else if !segments.is_empty() {
        trailing_end_ms = current_start;
    }

    let text = plain_text.trim().to_string();
    if !saw_word_tag || text.is_empty() {
        return (text, Vec::new());
    }

    // Trim outer line whitespace from the boundary segments so concatenating
    // `words` reproduces `text` verbatim.
    while let Some((_, first_text)) = segments.first_mut() {
        let trimmed_start = first_text.trim_start();
        if trimmed_start.is_empty() {
            segments.remove(0);
        } else {
            if trimmed_start.len() != first_text.len() {
                *first_text = trimmed_start.to_string();
            }
            break;
        }
    }
    while let Some((_, last_text)) = segments.last_mut() {
        let trimmed_end = last_text.trim_end();
        if trimmed_end.is_empty() {
            segments.pop();
        } else {
            if trimmed_end.len() != last_text.len() {
                *last_text = trimmed_end.to_string();
            }
            break;
        }
    }

    let mut words: Vec<LyricWord> = segments
        .into_iter()
        .map(|(start_ms, word_text)| LyricWord {
            start_ms,
            end_ms: None,
            text: word_text,
        })
        .collect();

    for i in 0..words.len().saturating_sub(1) {
        words[i].end_ms = Some(words[i + 1].start_ms);
    }
    if let (Some(end_ms), Some(last_word)) = (trailing_end_ms, words.last_mut())
        && end_ms >= last_word.start_ms
    {
        last_word.end_ms = Some(end_ms);
    }

    (text, words)
}

/// Remove enhanced-LRC word tags (`<mm:ss.xx>`) from display text.
fn strip_word_tags(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        cleaned.push_str(&rest[..open]);
        match rest[open..].find('>') {
            Some(close) => rest = &rest[open + close + 1..],
            None => {
                cleaned.push('<');
                rest = &rest[open + 1..];
            }
        }
    }
    cleaned.push_str(rest);
    cleaned
}

/// Binary-search (via [`slice::partition_point`]) for the lyric line active
/// at `position_ms`: the last line whose `time_ms` is at or before the
/// position. Returns `None` before the first line (or for an empty slice).
///
/// The input must be sorted by `time_ms`, exactly as [`parse_lrc`] returns
/// it.
pub fn active_line_index(lines: &[LyricLine], position_ms: u64) -> Option<usize> {
    let started = lines.partition_point(|line| line.time_ms <= position_ms);
    if started == 0 {
        None
    } else {
        Some(started - 1)
    }
}

/// Bracket pairs recognised when scanning titles for noisy video-kind
/// groups. `「」`/`『』` are deliberately absent: they quote the song itself
/// in `"Artist 「Song」"` titles.
const NOISE_BRACKETS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('（', '）'), ('【', '】')];

/// Trailing artist-name suffixes attached by YouTube / YouTube Music
/// automation (matched case-insensitively against the tail of the name).
const ARTIST_NOISE_SUFFIXES: [&str; 4] = [" - topic", " - official", " official channel", "vevo"];

/// Unbracketed markers that start a trailing credit on a title
/// ("Song feat. Someone"); everything from the marker on is dropped.
const TITLE_CREDIT_MARKERS: [&str; 6] = ["feat.", "ft.", "prod.", "feat ", "ft ", "featuring "];

/// Collapse runs of whitespace and trim both ends.
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalise an artist name for lyric lookups: strip the channel suffixes
/// YouTube / YouTube Music appends to auto-generated uploads — ` - Topic`,
/// ` - Official`, `VEVO` and ` Official Channel` (case-insensitive) — then
/// collapse whitespace. A suffix is only removed while a non-empty core
/// name remains, so an artist literally named "VEVO" survives untouched.
pub fn clean_artist_name(raw: &str) -> String {
    let mut name = collapse_whitespace(raw);
    while let Some(stripped) = strip_artist_suffix(&name) {
        name = stripped;
    }
    // Removing " Official Channel" can leave a dangling "-"; drop a
    // trailing separator as well, but never empty the name.
    let tidy = name.trim_end_matches([' ', '-']);
    if tidy.is_empty() {
        name
    } else {
        tidy.to_string()
    }
}

/// Strip one trailing channel suffix from `name`, if a non-empty core
/// remains.
fn strip_artist_suffix(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    for suffix in ARTIST_NOISE_SUFFIXES {
        if lower.len() > suffix.len() && lower.ends_with(suffix) {
            let core = name[..name.len() - suffix.len()].trim_end();
            if !core.is_empty() {
                return Some(core.to_string());
            }
        }
    }
    None
}

/// Normalise a track title for lyric lookups: repeatedly strip the noisy
/// video-kind suffixes YouTube / YouTube Music titles carry —
/// `(Official Music Video)`, `(Official Audio)`, `(Lyric Video)`, `(MV)`,
/// `[Official ...]`, `【MV】`, `【公式】`, `/ THE FIRST TAKE`, `(feat. ...)`,
/// `feat. ...`, `ft. ...`, `prod. ...` — from the tail and then the head,
/// collapsing whitespace. Nothing is removed when that would leave an empty
/// core, so a title made purely of noise (e.g. `(Official Video)`) is
/// returned unchanged.
pub fn clean_track_title(raw: &str) -> String {
    let mut title = collapse_whitespace(raw);
    while let Some(stripped) = strip_title_noise_suffix(&title) {
        title = stripped;
    }
    while let Some(stripped) = strip_leading_noise_group(&title) {
        title = stripped;
    }
    title
}

/// Returns `true` when the right-hand side of a candidate `"Left - Right"`
/// split is merely a video-kind or version label rather than a song title.
fn is_version_or_video_suffix(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let cleaned = clean_track_title(trimmed);
    let normalized: String = cleaned
        .to_ascii_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || ch.is_whitespace())
        .collect();
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    if matches!(
        tokens.as_slice(),
        ["live", "at" | "from" | "in" | "on", ..]
            | ["cover" | "covered" | "remix", "by", ..]
            | ["acoustic", "session" | "live", ..]
            | ["tv", "size", ..]
    ) {
        return true;
    }
    tokens.iter().all(|tok| {
        matches!(
            *tok,
            "official"
                | "mv"
                | "pv"
                | "video"
                | "audio"
                | "music"
                | "lyric"
                | "lyrics"
                | "acoustic"
                | "live"
                | "remix"
                | "instrumental"
                | "inst"
                | "off"
                | "vocal"
                | "karaoke"
                | "sped"
                | "up"
                | "slowed"
                | "reverb"
                | "ver"
                | "version"
                | "short"
                | "full"
                | "size"
                | "tv"
                | "edit"
                | "mix"
                | "cover"
                | "remaster"
                | "remastered"
                | "hd"
                | "4k"
                | "topic"
                | "first"
                | "take"
        )
    })
}

/// Split a YouTube-style `"Artist - Song"` or `"Artist 「Song」"` /
/// `"Artist 『Song』"` title into `(artist, song)`. Returns `None` unless both
/// halves are non-empty and the right half is not merely a version/video tag.
/// Whitespace is collapsed in both halves.
pub fn split_artist_title_from_youtube(title: &str) -> Option<(String, String)> {
    let title = collapse_whitespace(title);

    for sep in [" - ", " – ", " — "] {
        if let Some((artist, song)) = title.split_once(sep) {
            let artist = artist.trim();
            let song = song.trim();
            if !artist.is_empty() && !song.is_empty() && !is_version_or_video_suffix(song) {
                return Some((artist.to_string(), song.to_string()));
            }
        }
    }

    for (open, close) in [('「', '」'), ('『', '』')] {
        if title.ends_with(close)
            && let Some(open_idx) = title.rfind(open)
        {
            let artist = title[..open_idx].trim();
            let song = &title[open_idx + open.len_utf8()..title.len() - close.len_utf8()];
            let song = song.trim();
            if !artist.is_empty() && !song.is_empty() {
                return Some((artist.to_string(), song.to_string()));
            }
        }
    }

    None
}

/// Artist metadata that carries no usable signal: empty, whitespace, or a
/// generic placeholder such as "Unknown Artist".
fn is_generic_artist_name(artist: &str) -> bool {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return true;
    }
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "unknown" | "unknown artist" | "n/a" | "none" | "no artist" | "-" | "—"
    )
}

/// Strip one noisy suffix from the tail of `title`; `None` when the tail is
/// already clean.
fn strip_title_noise_suffix(title: &str) -> Option<String> {
    // Trailing bracketed group with noise content: "(Official Video)".
    if let Some(last) = title.chars().last() {
        for (open, close) in NOISE_BRACKETS {
            if close == last {
                if let Some(open_idx) = find_matching_open(title, open, close) {
                    let content =
                        &title[open_idx + open.len_utf8()..title.len() - close.len_utf8()];
                    if is_noise_bracket_content(content) {
                        let core = title[..open_idx].trim_end();
                        if !core.is_empty() {
                            return Some(core.to_string());
                        }
                    }
                }
                break;
            }
        }
    }

    strip_first_take_suffix(title).or_else(|| strip_trailing_credit(title))
}

/// Strip one noisy bracketed group from the head of `title`
/// (e.g. `【公式】Title`), keeping a non-empty core.
fn strip_leading_noise_group(title: &str) -> Option<String> {
    let first = title.chars().next()?;
    for (open, close) in NOISE_BRACKETS {
        if open == first {
            if let Some(close_idx) = find_matching_close(title, open, close) {
                let content = &title[open.len_utf8()..close_idx];
                if is_noise_bracket_content(content) {
                    let core = title[close_idx + close.len_utf8()..].trim_start();
                    if !core.is_empty() {
                        return Some(core.to_string());
                    }
                }
            }
            break;
        }
    }
    None
}

/// Decide whether bracketed title content is video-kind noise rather than
/// part of the song name: "Official ...", "MV", "Lyric(s) ...", "公式 ...",
/// a credit like "feat. ...", or any explicit "official/lyric video"
/// wording anywhere in the group ("YOASOBI Official Music Video").
fn is_noise_bracket_content(content: &str) -> bool {
    let normalized = normalize_fullwidth_ascii(content);
    let content = normalized.trim();
    if content.is_empty() {
        return false;
    }
    let lower = content.to_ascii_lowercase();
    lower.starts_with("official")
        || lower.starts_with("mv")
        || lower.starts_with("lyric")
        || TITLE_CREDIT_MARKERS
            .iter()
            .any(|marker| lower.starts_with(marker))
        || lower.starts_with("公式")
        || lower.contains("official music video")
        || lower.contains("official video")
        || lower.contains("official audio")
        || lower.contains("official mv")
        || lower.contains("lyric video")
        || lower.contains("music video")
}

/// Strip a trailing `/ THE FIRST TAKE` session suffix, keeping a non-empty
/// core. Case-insensitive, with flexible spacing around the slash.
fn strip_first_take_suffix(title: &str) -> Option<String> {
    const TAKE: &str = "the first take";
    let lower = title.to_ascii_lowercase();
    let end = lower.rfind(TAKE)? + TAKE.len();
    if end != lower.len() {
        return None;
    }
    let head = title[..end - TAKE.len()]
        .trim_end()
        .strip_suffix('/')?
        .trim_end();
    if head.is_empty() {
        None
    } else {
        Some(head.to_string())
    }
}

/// Strip a trailing, unbracketed credit ("feat. ...", "ft. ...",
/// "prod. ...") together with everything after it, keeping a non-empty
/// core. The marker must start its own word, so "Left." stays intact.
fn strip_trailing_credit(title: &str) -> Option<String> {
    let lower = title.to_ascii_lowercase();
    let mut marker_idx: Option<usize> = None;
    for marker in TITLE_CREDIT_MARKERS {
        for (idx, _) in lower.match_indices(marker) {
            let preceded_by_space = lower[..idx]
                .chars()
                .last()
                .is_some_and(|ch| ch.is_whitespace());
            if preceded_by_space {
                marker_idx = Some(match marker_idx {
                    Some(previous) if previous > idx => previous,
                    _ => idx,
                });
            }
        }
    }
    let core = title[..marker_idx?].trim_end();
    if core.is_empty() {
        None
    } else {
        Some(core.to_string())
    }
}

/// Index of the `open` bracket matching a `close` that ends `text`.
fn find_matching_open(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth: u32 = 0;
    for (idx, ch) in text.char_indices().rev() {
        if ch == close {
            depth += 1;
        } else if ch == open {
            if depth <= 1 {
                return Some(idx);
            }
            depth -= 1;
        }
    }
    None
}

/// Index of the `close` bracket matching an `open` that starts `text`.
fn find_matching_close(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth: u32 = 0;
    for (idx, ch) in text.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            if depth <= 1 {
                return Some(idx);
            }
            depth -= 1;
        }
    }
    None
}

/// Normalise `(title, artist)` for lyrics lookups, splitting YouTube-style
/// `"Artist - Song"` or `"Artist 「Song」"` titles into `(song, artist)` even when
/// the uploader/channel artist differs (e.g. cover uploads like `"LiSA - 炎"`
/// uploaded by `"송제이 SongJ"`). Returns `(clean_title, clean_artist)`.
fn normalize_metadata_for_lookup(title: &str, artist: &str) -> (String, String) {
    normalize_metadata_with_split_flag(title, artist).0
}

/// Same as [`normalize_metadata_for_lookup`], plus a boolean indicating
/// whether `(title, artist)` came from splitting an embedded artist in `title`.
fn normalize_metadata_with_split_flag(title: &str, artist: &str) -> ((String, String), bool) {
    let mut clean_title = clean_track_title(title);
    let mut clean_artist = clean_artist_name(artist);
    if let Some((split_artist, split_title)) = split_artist_title_from_youtube(&clean_title)
        .or_else(|| split_artist_title_from_youtube(title))
    {
        let split_title = clean_track_title(&split_title);
        let split_artist = clean_artist_name(&split_artist);
        if !split_title.is_empty() && !split_artist.is_empty() {
            clean_title = split_title;
            clean_artist = split_artist;
            return ((clean_title, clean_artist), true);
        }
    } else if is_generic_artist_name(&clean_artist) {
        clean_artist.clear();
    }
    ((clean_title, clean_artist), false)
}

/// Parse a `WEBVTT` caption track into chronologically sorted [`LyricLine`]s.
///
/// Handles `MM:SS.mmm` and `HH:MM:SS.mmm` timestamps, strips inline `<c>` /
/// `<00:00:00.000>` / HTML tags, decodes common HTML entities, drops noise cues
/// (`[Music]`, `[音楽]`, `[拍手]`, `[Applause]`, `[Laughter]`, `♪`-only), and
/// deduplicates rolling overlapping captions emitted by YouTube ASR.
pub fn parse_vtt(raw: &str) -> Vec<LyricLine> {
    let normalized = raw.trim_start_matches('\u{feff}');
    let mut parsed: Vec<LyricLine> = Vec::new();
    let mut prev_cue_lines: Vec<String> = Vec::new();
    let mut active_cue: Option<(u64, u64, Vec<String>)> = None;
    let mut in_ignored_block = false;

    for raw_line in normalized.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();

        if trimmed.is_empty() {
            if let Some((start_ms, end_ms, raw_lines)) = active_cue.take() {
                push_vtt_cue(
                    start_ms,
                    end_ms,
                    &raw_lines,
                    &mut prev_cue_lines,
                    &mut parsed,
                );
            }
            in_ignored_block = false;
            continue;
        }

        if let Some((start_ms, end_ms)) = parse_vtt_timing_line(trimmed) {
            if let Some((prev_start, prev_end, raw_lines)) = active_cue.take() {
                push_vtt_cue(
                    prev_start,
                    prev_end,
                    &raw_lines,
                    &mut prev_cue_lines,
                    &mut parsed,
                );
            }
            in_ignored_block = false;
            active_cue = Some((start_ms, end_ms, Vec::new()));
            continue;
        }

        if let Some((_, _, ref mut lines)) = active_cue {
            lines.push(trimmed.to_string());
            continue;
        }

        if in_ignored_block {
            continue;
        }

        let upper = trimmed.to_ascii_uppercase();
        if upper == "WEBVTT"
            || upper.starts_with("WEBVTT ")
            || upper.starts_with("WEBVTT\t")
            || upper == "NOTE"
            || upper.starts_with("NOTE ")
            || upper.starts_with("NOTE\t")
            || upper == "STYLE"
            || upper.starts_with("STYLE ")
            || upper == "REGION"
            || upper.starts_with("REGION ")
        {
            in_ignored_block = true;
        }
    }

    if let Some((start_ms, end_ms, raw_lines)) = active_cue.take() {
        push_vtt_cue(
            start_ms,
            end_ms,
            &raw_lines,
            &mut prev_cue_lines,
            &mut parsed,
        );
    }

    parsed.sort_by_key(|entry| entry.time_ms);
    for idx in 0..parsed.len() {
        if let Some(next_start) = parsed.get(idx + 1).map(|next| next.time_ms)
            && let Some(end) = parsed[idx].end_ms
            && end > next_start
            && next_start >= parsed[idx].time_ms
        {
            parsed[idx].end_ms = Some(next_start);
        }
    }
    parsed
}

fn push_vtt_cue(
    start_ms: u64,
    end_ms: u64,
    raw_lines: &[String],
    prev_cue_lines: &mut Vec<String>,
    parsed: &mut Vec<LyricLine>,
) {
    let cleaned_lines: Vec<String> = raw_lines
        .iter()
        .map(|raw| {
            let stripped = strip_word_tags(raw);
            let decoded = decode_html_entities(&stripped);
            collapse_whitespace(&decoded)
        })
        .filter(|line| !line.is_empty() && !is_vtt_noise_cue(line))
        .collect();

    if cleaned_lines.is_empty() {
        return;
    }

    let max_overlap = prev_cue_lines.len().min(cleaned_lines.len());
    let mut overlap = 0usize;
    for k in (1..=max_overlap).rev() {
        let prev_tail = &prev_cue_lines[prev_cue_lines.len() - k..];
        let cur_head = &cleaned_lines[..k];
        if prev_tail
            .iter()
            .zip(cur_head.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            overlap = k;
            break;
        }
    }

    *prev_cue_lines = cleaned_lines.clone();
    let fresh_lines = &cleaned_lines[overlap..];
    if fresh_lines.is_empty() {
        if let Some(last) = parsed.last_mut() {
            last.end_ms = Some(last.end_ms.unwrap_or(start_ms).max(end_ms.max(start_ms)));
        }
        return;
    }

    let text = fresh_lines.join(" ");
    if let Some(last) = parsed.last_mut()
        && last.text.eq_ignore_ascii_case(&text)
    {
        last.end_ms = Some(last.end_ms.unwrap_or(start_ms).max(end_ms.max(start_ms)));
        return;
    }

    parsed.push(LyricLine {
        time_ms: start_ms,
        end_ms: Some(end_ms.max(start_ms)),
        text,
        translation: None,
        words: Vec::new(),
        vocal_curve_ms: Vec::new(),
    });
}

fn parse_vtt_timing_line(line: &str) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start_token = left.split_whitespace().last()?;
    let end_token = right.split_whitespace().next()?;
    let start_ms = parse_vtt_timestamp(start_token)?;
    let end_ms = parse_vtt_timestamp(end_token)?;
    Some((start_ms, end_ms))
}

fn parse_vtt_timestamp(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (hms_part, frac_part) = match trimmed.split_once('.').or_else(|| trimmed.split_once(',')) {
        Some((hms, frac)) => (hms, Some(frac)),
        None => (trimmed, None),
    };
    let parts: Vec<&str> = hms_part.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [mm, ss] => (0u64, parse_ascii_digits(mm)?, parse_ascii_digits(ss)?),
        [hh, mm, ss] => {
            let h = parse_ascii_digits(hh)?;
            let m = parse_ascii_digits(mm)?;
            let s = parse_ascii_digits(ss)?;
            if m >= 60 {
                return None;
            }
            (h, m, s)
        }
        _ => return None,
    };
    if seconds >= 60 {
        return None;
    }

    let fraction_ms = match frac_part {
        Some(fraction) => {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let prefix = &fraction[..fraction.len().min(3)];
            let value = parse_ascii_digits(prefix)?;
            let scale = 10u64.pow((3 - prefix.len()) as u32);
            value * scale
        }
        None => 0,
    };

    hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(fraction_ms)
}

fn parse_ascii_digits(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse().ok()
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&idx| idx > 0 && idx <= 10) {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_vtt_noise_cue(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let non_note =
        trimmed.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '♪' | '♫' | '♬' | '♩'));
    if non_note.is_empty() {
        return true;
    }
    let inner = if (non_note.starts_with('[') && non_note.ends_with(']'))
        || (non_note.starts_with('(') && non_note.ends_with(')'))
        || (non_note.starts_with('【') && non_note.ends_with('】'))
    {
        let start = non_note.chars().next().map_or(0, char::len_utf8);
        let end = non_note.len() - non_note.chars().next_back().map_or(0, char::len_utf8);
        non_note[start..end].trim()
    } else {
        return false;
    };
    matches!(
        inner.to_ascii_lowercase().as_str(),
        "music"
            | "music playing"
            | "background music"
            | "bgm"
            | "instrumental"
            | "singing"
            | "applause"
            | "laughter"
            | "cheering"
            | "silence"
            | "音楽"
            | "拍手"
            | "笑い"
            | "歓声"
            | "歌"
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LyricsCacheKey {
    title: String,
    artist: String,
    duration_secs: u64,
    allow_instrumental: bool,
}

impl LyricsCacheKey {
    fn new(title: &str, artist: &str, duration_secs: u64, allow_instrumental: bool) -> Self {
        Self {
            title: title.trim().to_lowercase(),
            artist: artist.trim().to_lowercase(),
            duration_secs,
            allow_instrumental,
        }
    }
}

struct LyricsCacheEntry {
    bundle: LyricsBundle,
    expires_at: Instant,
    last_used: u64,
}

struct LyricsLruCache {
    entries: HashMap<LyricsCacheKey, LyricsCacheEntry>,
    clock: u64,
}

impl LyricsLruCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }

    fn get(&mut self, key: &LyricsCacheKey, now: Instant) -> Option<LyricsBundle> {
        if self
            .entries
            .get(key)
            .is_some_and(|entry| now >= entry.expires_at)
        {
            self.entries.remove(key);
            return None;
        }
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.last_used = self.clock;
        Some(entry.bundle.clone())
    }

    fn insert(&mut self, key: LyricsCacheKey, bundle: LyricsBundle, ttl: Duration, now: Instant) {
        let expires_at = now + ttl;
        self.clock = self.clock.wrapping_add(1);
        let last_used = self.clock;

        if let Some(existing) = self.entries.get_mut(&key) {
            existing.bundle = bundle;
            existing.expires_at = expires_at;
            existing.last_used = last_used;
            return;
        }

        if self.entries.len() >= LYRICS_CACHE_CAPACITY {
            self.entries.retain(|_, entry| now < entry.expires_at);
        }
        if self.entries.len() >= LYRICS_CACHE_CAPACITY
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }

        self.entries.insert(
            key,
            LyricsCacheEntry {
                bundle,
                expires_at,
                last_used,
            },
        );
    }
}

fn is_found_lyrics_bundle(bundle: &LyricsBundle) -> bool {
    bundle.synced || bundle.plain.is_some() || bundle.instrumental
}

fn is_transient_http_status(status: u16) -> bool {
    status == 408 || status == 429 || (500..600).contains(&status)
}

/// HTTP client for LRCLIB: exact `/api/get` lookups (raw metadata first,
/// then cleaned metadata for noisy YouTube titles), `/api/search` fallbacks
/// ranked by duration agreement, and a graceful empty bundle when nothing
/// is found, plus a `lyrics.ovh` plain-lyrics fallback helper.
#[derive(Clone)]
pub struct LyricsClient {
    http: reqwest::Client,
    base_url: String,
    lyrics_ovh_base_url: String,
    cooldown: Arc<crate::request_policy::HostCooldown>,
    cache: Arc<Mutex<LyricsLruCache>>,
}

impl LyricsClient {
    /// Wrap an existing `reqwest::Client` (shared with the rest of the app).
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: LRCLIB_BASE.to_string(),
            lyrics_ovh_base_url: LYRICS_OVH_BASE.to_string(),
            cooldown: Arc::new(crate::request_policy::HostCooldown::new()),
            cache: Arc::new(Mutex::new(LyricsLruCache::new())),
        }
    }

    /// Point the client at a different LRCLIB deployment (self-hosting, tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        let next = base_url.into().trim_end_matches('/').to_string();
        if self.base_url != next {
            self.base_url = next;
            self.cache = Arc::new(Mutex::new(LyricsLruCache::new()));
        }
        self
    }

    /// Point the client at a different Lyrics.ovh deployment (tests).
    pub fn with_lyrics_ovh_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.lyrics_ovh_base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    fn get_cached_lyrics(&self, key: &LyricsCacheKey) -> Option<LyricsBundle> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(key, Instant::now())
    }

    fn put_cached_lyrics(&self, key: LyricsCacheKey, bundle: LyricsBundle, ttl: Duration) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(key, bundle, ttl, Instant::now());
    }

    /// Fetch lyrics for a track. "Not found" (404, empty search, hit without
    /// lyrics) never fails: it degrades to an empty, unsynced bundle. Only
    /// transport failures return [`ServiceError`].
    ///
    /// Lookup ladder:
    /// 1. `/api/get` with the raw `(title, artist, duration)`;
    /// 2. `/api/get` again with cleaned metadata ([`clean_track_title`] /
    ///    [`clean_artist_name`], plus a YouTube `"Artist - Song"` split when
    ///    applicable) whenever it differs from the raw pair;
    /// 3. `/api/search` with `"{clean_artist} {clean_title}"`, verified against
    ///    title/artist agreement and ranked by synced-ness and duration;
    /// 4. a final `/api/search` on the cleaned title alone, enforcing title
    ///    agreement, artist agreement when available, and ±6s duration
    ///    agreement when the track duration is known.
    ///
    /// A plain direct match gets one bounded search for the same lyrics with timing.
    pub async fn fetch_lyrics(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
        duration_ms: u64,
    ) -> Result<LyricsBundle> {
        self.fetch_lyrics_opts(track_id, title, artist, duration_ms, true)
            .await
    }

    pub async fn fetch_lyrics_opts(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
        duration_ms: u64,
        allow_instrumental: bool,
    ) -> Result<LyricsBundle> {
        let duration_secs = duration_ms / 1000;
        let cache_key = LyricsCacheKey::new(title, artist, duration_secs, allow_instrumental);
        if let Some(mut cached) = self.get_cached_lyrics(&cache_key) {
            cached.track_id = track_id.to_string();
            return Ok(cached);
        }

        let transient_failure = AtomicBool::new(false);
        let bundle = self
            .fetch_lyrics_uncached(
                track_id,
                title,
                artist,
                duration_secs,
                allow_instrumental,
                &transient_failure,
            )
            .await?;

        if is_found_lyrics_bundle(&bundle) {
            self.put_cached_lyrics(cache_key, bundle.clone(), LYRICS_POSITIVE_TTL);
        } else if !transient_failure.load(Ordering::Relaxed) {
            self.put_cached_lyrics(cache_key, bundle.clone(), LYRICS_NEGATIVE_TTL);
        }

        Ok(bundle)
    }

    async fn fetch_lyrics_uncached(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
        duration_secs: u64,
        allow_instrumental: bool,
        transient_failure: &AtomicBool,
    ) -> Result<LyricsBundle> {
        let ((clean_title, clean_artist), was_split) =
            normalize_metadata_with_split_flag(title, artist);
        let credited_artist =
            title_feature_credit(title).map(|credit| format!("{clean_artist}, {credit}"));
        let clean_pair = (
            clean_title.as_str(),
            credited_artist.as_deref().unwrap_or(&clean_artist),
        );
        let raw_only_pairs = [(title, artist)];
        let split_pairs = [(title, artist), clean_pair];
        let pairs: HitMatchCriteria<'_> = if was_split {
            &split_pairs
        } else {
            &raw_only_pairs
        };
        let clean_only_pairs = [clean_pair];
        let needs_clean_retry =
            !clean_title.is_empty() && (clean_title != title || clean_artist != artist);

        let raw_fut = async {
            self.get_lookup_verified(
                title,
                artist,
                title,
                duration_secs,
                pairs,
                transient_failure,
            )
            .await
            .filter(|hit| allow_instrumental || hit.instrumental != Some(true))
            .and_then(|hit| bundle_from_hit(track_id, &hit, "lrclib:get"))
        };

        let mut direct = if !needs_clean_retry {
            raw_fut.await
        } else {
            let clean_title_ref = clean_title.as_str();
            let clean_artist_ref = clean_artist.as_str();
            let clean_pairs_ref: HitMatchCriteria<'_> = &clean_only_pairs;
            let clean_fut = async {
                self.get_lookup_verified(
                    clean_title_ref,
                    clean_artist_ref,
                    title,
                    duration_secs,
                    clean_pairs_ref,
                    transient_failure,
                )
                .await
                .filter(|hit| allow_instrumental || hit.instrumental != Some(true))
                .and_then(|hit| bundle_from_hit(track_id, &hit, "lrclib:get"))
            };

            tokio::pin!(raw_fut);
            tokio::select! {
                biased;
                raw_res = &mut raw_fut => match raw_res {
                    Some(bundle) => Some(bundle),
                    None => clean_fut.await,
                },
                _ = tokio::time::sleep(CLEANED_LOOKUP_HEDGE_DELAY) => {
                    tokio::pin!(clean_fut);
                    tokio::select! {
                        biased;
                        raw_res = &mut raw_fut => match raw_res {
                            Some(bundle) => Some(bundle),
                            None => clean_fut.await,
                        },
                        clean_res = &mut clean_fut => match clean_res {
                            Some(bundle) => Some(bundle),
                            None => raw_fut.await,
                        },
                    }
                }
            }
        };

        if let Some(mut bundle) = direct.take_if(|bundle| !bundle.instrumental || duration_secs > 0)
        {
            if bundle.instrumental {
                return Ok(bundle);
            }
            let upgrade_transient = AtomicBool::new(false);
            if !bundle.synced
                && duration_secs > 0
                && !clean_title.is_empty()
                && !is_generic_artist_name(&clean_artist)
                && let Some(plain) = bundle.plain.as_deref()
                && let Ok(Ok(hits)) = tokio::time::timeout(
                    TIMED_UPGRADE_TIMEOUT,
                    self.search_hits(&format!("{clean_artist} {clean_title}"), &upgrade_transient),
                )
                .await
                && let Some(mut timed) =
                    matching_timed_lyrics(&hits, track_id, plain, title, duration_secs, pairs)
            {
                timed.plain = bundle.plain.take();
                return Ok(timed);
            }
            return Ok(bundle);
        }

        // 3) Search fallback with the cleaned query, ranked so that a
        //    title/artist/duration-correct synced hit beats unrelated ones.
        let query = format!("{clean_artist} {clean_title}").trim().to_string();
        for search in [query.as_str(), clean_title.as_str()]
            .into_iter()
            .enumerate()
            .filter_map(|(index, search)| {
                (!search.is_empty() && (index == 0 || search != query)).then_some(search)
            })
        {
            let hits = match self.search_hits(search, transient_failure).await {
                Ok(hits) => hits,
                Err(err) => return direct.ok_or(err),
            };
            if let Some(hit) = pick_best_hit_matching(
                &hits,
                title,
                duration_secs,
                pairs,
                allow_instrumental && direct.is_none(),
            ) && let Some(bundle) = bundle_from_hit(track_id, hit, "lrclib:search")
            {
                return Ok(bundle);
            }
        }
        if let Some(bundle) = direct {
            return Ok(bundle);
        }

        // 5) Graceful miss: empty unsynced bundle, never an error.
        Ok(LyricsBundle {
            track_id: track_id.to_string(),
            synced: false,
            instrumental: false,
            source: "lrclib".to_string(),
            lines: Vec::new(),
            plain: None,
        })
    }

    /// Fetch plain lyrics from `https://api.lyrics.ovh/v1/{artist}/{title}`
    /// using cleaned metadata (and `"Artist - Song"` split when `artist` is
    /// empty or generic). Returns `Ok(None)` on 404 or empty lyrics.
    pub async fn fetch_lyrics_ovh(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
    ) -> Result<Option<LyricsBundle>> {
        let (clean_title, clean_artist) = normalize_metadata_for_lookup(title, artist);
        if clean_title.is_empty()
            || is_generic_artist_name(&clean_artist)
            || version_annotation_flags(title)
                & (QUAL_COVER | QUAL_SHORT | QUAL_INSTRUMENTAL | QUAL_KARAOKE)
                != 0
        {
            return Ok(None);
        }

        let url = format!(
            "{}/v1/{}/{}",
            self.lyrics_ovh_base_url,
            urlencoding::encode(&clean_artist),
            urlencoding::encode(&clean_title)
        );
        let cooldown_key = crate::request_policy::cooldown_key_for_url(&url);
        if cooldown_key
            .as_deref()
            .and_then(|key| self.cooldown.remaining(key))
            .is_some()
        {
            tracing::debug!("lyrics.ovh skipped during Retry-After cooldown");
            return Ok(None);
        }

        match self
            .http
            .get(&url)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .timeout(LYRICS_OVH_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match read_bounded_json::<LyricsOvhResponse>(response, MAX_LYRICS_RESPONSE_BYTES)
                    .await
                {
                    Ok(payload) => {
                        let plain = payload
                            .lyrics
                            .map(|raw| raw.replace("\r\n", "\n").trim().to_string())
                            .filter(|s| !s.is_empty());
                        Ok(plain.and_then(|text| {
                            let mut bundle = LyricsBundle {
                                track_id: track_id.to_string(),
                                synced: false,
                                instrumental: false,
                                source: "lyrics.ovh".to_string(),
                                lines: Vec::new(),
                                plain: Some(text),
                            };
                            bundle.sanitize();
                            bundle.plain.is_some().then_some(bundle)
                        }))
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "lyrics.ovh body was not valid JSON");
                        Ok(None)
                    }
                }
            }
            Ok(response) => {
                record_response_cooldown(
                    &self.cooldown,
                    cooldown_key.as_deref(),
                    response.status().as_u16(),
                    response.headers(),
                );
                tracing::debug!(status = %response.status(), "lyrics.ovh miss");
                Ok(None)
            }
            Err(err) if err.is_timeout() => Ok(None),
            Err(err) => {
                tracing::warn!(error = %err, "lyrics.ovh transport failure");
                Err(ServiceError::Http(err))
            }
        }
    }

    /// One `/api/get` lookup. Every miss (non-success status, unparsable
    /// body) is logged and reported as `None`; transport failures are
    /// logged, not raised.
    async fn get_lookup_verified(
        &self,
        title: &str,
        artist: &str,
        version_title: &str,
        duration_secs: u64,
        accepted_pairs: &[(&str, &str)],
        transient_failure: &AtomicBool,
    ) -> Option<LrclibHit> {
        let mut params: Vec<(&str, String)> = vec![
            ("track_name", title.to_string()),
            ("artist_name", artist.to_string()),
        ];
        if duration_secs > 0 {
            params.push(("duration", duration_secs.to_string()));
        }

        let url = format!("{}/api/get", self.base_url);
        let cooldown_key = crate::request_policy::cooldown_key_for_url(&url);
        if cooldown_key
            .as_deref()
            .and_then(|key| self.cooldown.remaining(key))
            .is_some()
        {
            transient_failure.store(true, Ordering::Relaxed);
            tracing::debug!("lrclib /api/get skipped during Retry-After cooldown");
            return None;
        }

        match self
            .http
            .get(&url)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .query(&params)
            .timeout(GET_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match read_bounded_json::<LrclibHit>(response, MAX_LYRICS_RESPONSE_BYTES).await {
                    Ok(hit) => lrclib_hit_score_matching(
                        &hit,
                        version_title,
                        duration_secs,
                        accepted_pairs,
                        HitLookup::Direct,
                    )
                    .is_some()
                    .then_some(hit),
                    Err(err) => {
                        transient_failure.store(true, Ordering::Relaxed);
                        tracing::debug!(error = %err, "lrclib /api/get body was not a lyrics object");
                        None
                    }
                }
            }
            Ok(response) => {
                let status = response.status().as_u16();
                if is_transient_http_status(status) {
                    transient_failure.store(true, Ordering::Relaxed);
                }
                record_response_cooldown(
                    &self.cooldown,
                    cooldown_key.as_deref(),
                    status,
                    response.headers(),
                );
                tracing::debug!(status = %response.status(), "lrclib /api/get miss");
                None
            }
            Err(err) => {
                transient_failure.store(true, Ordering::Relaxed);
                tracing::warn!(error = %err, "lrclib /api/get transport failure");
                None
            }
        }
    }

    /// One `/api/search` call. Transport failures return `Err`; every other
    /// miss (non-success status, unparsable body) degrades to an empty hit
    /// list.
    async fn search_hits(
        &self,
        query: &str,
        transient_failure: &AtomicBool,
    ) -> Result<Vec<LrclibHit>> {
        let url = format!("{}/api/search", self.base_url);
        let cooldown_key = crate::request_policy::cooldown_key_for_url(&url);
        if cooldown_key
            .as_deref()
            .and_then(|key| self.cooldown.remaining(key))
            .is_some()
        {
            transient_failure.store(true, Ordering::Relaxed);
            tracing::debug!("lrclib /api/search skipped during Retry-After cooldown");
            return Ok(Vec::new());
        }

        match self
            .http
            .get(&url)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .query(&[("q", query)])
            .timeout(SEARCH_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match read_bounded_json::<Vec<LrclibHit>>(response, MAX_LYRICS_RESPONSE_BYTES).await
                {
                    Ok(hits) => Ok(hits),
                    Err(err) => {
                        transient_failure.store(true, Ordering::Relaxed);
                        tracing::debug!(error = %err, "lrclib /api/search body was not a list");
                        Ok(Vec::new())
                    }
                }
            }
            Ok(response) => {
                let status = response.status().as_u16();
                if is_transient_http_status(status) {
                    transient_failure.store(true, Ordering::Relaxed);
                }
                record_response_cooldown(
                    &self.cooldown,
                    cooldown_key.as_deref(),
                    status,
                    response.headers(),
                );
                tracing::debug!(status = %response.status(), "lrclib /api/search miss");
                Ok(Vec::new())
            }
            Err(err) => {
                transient_failure.store(true, Ordering::Relaxed);
                tracing::warn!(error = %err, "lrclib /api/search transport failure");
                Err(ServiceError::Http(err))
            }
        }
    }
}

fn record_response_cooldown(
    cooldown: &crate::request_policy::HostCooldown,
    host_key: Option<&str>,
    status: u16,
    headers: &reqwest::header::HeaderMap,
) {
    let Some(host) = host_key else {
        return;
    };
    let explicit = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| crate::request_policy::parse_retry_after(v, std::time::SystemTime::now()));
    if status == 429 || (status == 503 && explicit.is_some()) {
        cooldown.record_retry_after(host, explicit.unwrap_or(std::time::Duration::from_secs(5)));
    }
}

/// Turn an LRCLIB hit into a [`LyricsBundle`], preferring synced lyrics and
/// falling back to plain text. `None` when the hit carries no usable lyrics.
fn bundle_from_hit(track_id: &str, hit: &LrclibHit, source: &str) -> Option<LyricsBundle> {
    if hit.instrumental == Some(true) {
        return Some(LyricsBundle::instrumental(track_id, source));
    }
    if let Some(lrc) = hit.synced_lyrics.as_deref()
        && !lrc.trim().is_empty()
    {
        let lines = parse_lrc(lrc);
        if !lines.is_empty() {
            let mut bundle = LyricsBundle {
                track_id: track_id.to_string(),
                synced: true,
                instrumental: false,
                source: source.to_string(),
                lines,
                plain: hit
                    .plain_lyrics
                    .clone()
                    .filter(|plain| !plain.trim().is_empty()),
            };
            bundle.sanitize();
            if !bundle.lines.is_empty() || bundle.plain.is_some() {
                return Some(bundle);
            }
        }
    }

    hit.plain_lyrics
        .as_deref()
        .filter(|plain| !plain.trim().is_empty())
        .and_then(|plain| {
            let mut bundle = LyricsBundle {
                track_id: track_id.to_string(),
                synced: false,
                instrumental: false,
                source: source.to_string(),
                lines: Vec::new(),
                plain: Some(plain.to_string()),
            };
            bundle.sanitize();
            bundle.plain.is_some().then_some(bundle)
        })
}

const QUAL_ACOUSTIC: u16 = 1 << 0;
const QUAL_LIVE: u16 = 1 << 1;
const QUAL_REMIX: u16 = 1 << 2;
const QUAL_INSTRUMENTAL: u16 = 1 << 3;
const QUAL_KARAOKE: u16 = 1 << 4;
const QUAL_SPED_UP: u16 = 1 << 5;
const QUAL_SLOWED: u16 = 1 << 6;
const QUAL_COVER: u16 = 1 << 7;
const QUAL_SHORT: u16 = 1 << 8;

fn version_qualifier_flags(text: &str) -> u16 {
    let lower = normalize_fullwidth_ascii(text).to_ascii_lowercase();
    let mut flags = 0;
    let mut prev = "";
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        match token {
            "acoustic" => flags |= QUAL_ACOUSTIC,
            "live" => flags |= QUAL_LIVE,
            "remix" => flags |= QUAL_REMIX,
            "instrumental" => flags |= QUAL_INSTRUMENTAL,
            "karaoke" => flags |= QUAL_KARAOKE,
            "slowed" => flags |= QUAL_SLOWED,
            "up" if prev == "sped" => flags |= QUAL_SPED_UP,
            "cover" | "covered" => flags |= QUAL_COVER,
            "size" if prev == "tv" => flags |= QUAL_SHORT,
            _ => {}
        }
        prev = token;
    }
    flags
}

fn leading_annotation(text: &str) -> Option<(&str, &str)> {
    let (open, close) = NOISE_BRACKETS
        .into_iter()
        .find(|&(open, _)| text.starts_with(open))?;
    let end = find_matching_close(text, open, close)?;
    let rest = text[end + close.len_utf8()..].trim_start();
    (!rest.is_empty()).then_some((&text[open.len_utf8()..end], rest))
}

fn annotation_flags(content: &str) -> u16 {
    let lower = content.trim().to_ascii_lowercase();
    if TITLE_CREDIT_MARKERS
        .iter()
        .any(|marker| lower.starts_with(marker))
    {
        return 0;
    }
    version_qualifier_flags(content)
}

fn version_annotation_flags(title: &str) -> u16 {
    let title = normalize_fullwidth_ascii(title);
    let mut core = title.trim();
    let mut flags = 0;
    while let Some((content, rest)) = leading_annotation(core) {
        flags |= annotation_flags(content);
        core = rest;
    }
    while let Some((open, close)) = NOISE_BRACKETS
        .into_iter()
        .find(|&(_, close)| core.ends_with(close))
    {
        let Some(start) = find_matching_open(core, open, close) else {
            break;
        };
        if start == 0 {
            break;
        }
        let content = &core[start + open.len_utf8()..core.len() - close.len_utf8()];
        flags |= annotation_flags(content);
        core = core[..start].trim_end();
    }
    for sep in [" - ", " – ", " — "] {
        if let Some((_, tail)) = core.rsplit_once(sep)
            && is_version_or_video_suffix(tail)
        {
            flags |= version_qualifier_flags(tail);
            break;
        }
    }
    flags
}

/// Reject hits that introduce an unwanted version qualifier (or instrumental flag)
/// absent from the query title, or lack a qualifier explicitly present in the query
/// when the hit exposes `trackName`.
fn has_version_mismatch(query_title: &str, hit: &LrclibHit) -> bool {
    let query_flags = version_annotation_flags(query_title);
    let hit_flags = hit
        .track_name
        .as_deref()
        .map(version_annotation_flags)
        .unwrap_or(0);
    if (hit_flags & !query_flags) != 0 {
        return true;
    }
    hit.track_name.is_some() && (query_flags & !hit_flags) != 0
}

type HitMatchCriteria<'a> = &'a [(&'a str, &'a str)];

fn normalize_fullwidth_ascii(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch as u32 {
            0x3000 => ' ',
            0xFF01..=0xFF5E => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            _ => ch,
        })
        .collect()
}

fn is_version_bracket_content(content: &str) -> bool {
    let lower = normalize_fullwidth_ascii(content).to_ascii_lowercase();
    let trimmed = lower.trim();
    if trimmed.is_empty() {
        return false;
    }
    if is_noise_bracket_content(trimmed) || version_qualifier_flags(trimmed) != 0 {
        return true;
    }
    trimmed
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| {
            matches!(
                tok,
                "ver"
                    | "version"
                    | "mix"
                    | "remaster"
                    | "remastered"
                    | "edit"
                    | "short"
                    | "full"
                    | "feat"
                    | "ft"
            )
        })
        || trimmed.contains("アニメ")
}

fn strip_title_annotations(input: &str) -> String {
    let normalized = collapse_whitespace(&normalize_fullwidth_ascii(input));
    let mut core = normalized.as_str();
    while let Some((content, rest)) = leading_annotation(core)
        && is_version_bracket_content(content)
    {
        core = rest;
    }
    let mut s = core.to_owned();
    loop {
        let Some(last) = s.chars().last() else {
            break;
        };
        let mut stripped = None;
        for (open, close) in [('(', ')'), ('[', ']'), ('【', '】')] {
            if last == close
                && let Some(open_idx) = find_matching_open(&s, open, close)
            {
                let content = &s[open_idx + open.len_utf8()..s.len() - close.len_utf8()];
                if is_version_bracket_content(content) {
                    let core = s[..open_idx].trim_end();
                    if !core.is_empty() {
                        stripped = Some(core.to_string());
                    }
                }
                break;
            }
        }
        match stripped {
            Some(next) => s = next,
            None => break,
        }
    }
    for sep in [" - ", " – ", " — "] {
        if let Some((core, tail)) = s.rsplit_once(sep)
            && !core.is_empty()
            && is_version_or_video_suffix(tail)
        {
            return core.to_string();
        }
    }
    s
}

fn normalize_compare_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in normalize_fullwidth_ascii(raw).chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !matches!(ch, '\'' | '’') && !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn title_matches(expected: &str, candidate: &str) -> bool {
    let expected = strip_title_annotations(&clean_track_title(expected));
    let candidate = strip_title_annotations(&clean_track_title(candidate));
    let expected_tokens = normalize_compare_tokens(&expected);
    let candidate_tokens = normalize_compare_tokens(&candidate);
    if expected_tokens.is_empty() {
        return !expected.is_empty() && expected == candidate;
    }
    let compact = |s: &str| {
        s.contains(['.', '-', '‐', '‑']) || s.chars().any(|c| !c.is_ascii() && c.is_alphanumeric())
    };
    expected_tokens == candidate_tokens
        || ((compact(&expected) || compact(&candidate))
            && expected_tokens.concat() == candidate_tokens.concat())
}

fn split_feature_credit(name: &str) -> Option<(&str, &str)> {
    let lowercase = name.to_ascii_lowercase();
    [" featuring ", " feat. ", " feat ", " ft. ", " ft "]
        .iter()
        .filter_map(|marker| lowercase.find(marker).map(|index| (index, marker.len())))
        .min()
        .map(|(index, length)| (&name[..index], &name[index + length..]))
}

fn title_feature_credit(title: &str) -> Option<&str> {
    let truncate = |credit: &str| {
        [")", "]", "】", "）", " - "]
            .iter()
            .filter_map(|delimiter| credit.find(delimiter))
            .min()
            .unwrap_or(credit.len())
    };
    for annotation in title.split(['(', '[', '【', '（']).skip(1) {
        let annotation = annotation.trim_start();
        let lowercase = annotation.to_ascii_lowercase();
        if let Some(marker) = ["featuring ", "feat. ", "feat ", "ft. ", "ft "]
            .iter()
            .find(|marker| lowercase.starts_with(**marker))
        {
            let credit = &annotation[marker.len()..];
            return Some(credit[..truncate(credit)].trim()).filter(|credit| !credit.is_empty());
        }
    }
    let (_, credit) = split_feature_credit(title)?;
    Some(credit[..truncate(credit)].trim()).filter(|credit| !credit.is_empty())
}

fn artist_credits(name: &str) -> Vec<String> {
    let name = normalize_fullwidth_ascii(name);
    let name = match split_feature_credit(&name) {
        Some((lead, featured)) => {
            format!("{},{}", lead.trim_end_matches([' ', '(', '[']), featured)
        }
        None => name,
    };
    name.replace(" & ", ",")
        .replace(" / ", ",")
        .split([',', '×', '、'])
        .map(|part| normalize_compare_tokens(part).concat())
        .filter(|part| !part.is_empty())
        .collect()
}

fn artist_match_rank(expected: &str, candidate: &str) -> Option<u8> {
    let clean_exp = clean_artist_name(expected);
    let clean_cand = clean_artist_name(candidate);
    if is_generic_artist_name(&clean_exp) || is_generic_artist_name(&clean_cand) {
        return None;
    }
    let mut expected = artist_credits(&clean_exp);
    let mut candidate = artist_credits(&clean_cand);
    let matching_lead = expected.first()? == candidate.first()?;
    expected.sort_unstable();
    candidate.sort_unstable();
    expected.dedup();
    candidate.dedup();
    if expected == candidate {
        Some(0)
    } else if matching_lead
        && (expected.iter().all(|item| candidate.contains(item))
            || candidate.iter().all(|item| expected.contains(item)))
    {
        Some(1)
    } else {
        None
    }
}

#[cfg(test)]
fn artist_matches_single(expected: &str, candidate: &str) -> bool {
    artist_match_rank(expected, candidate).is_some()
}

fn metadata_match_rank(
    criteria: HitMatchCriteria<'_>,
    hit: &LrclibHit,
    allow_missing_artist: bool,
) -> Option<u8> {
    let hit_title = hit.track_name.as_deref().filter(|s| !s.trim().is_empty());
    let hit_artist = hit
        .artist_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !is_generic_artist_name(s));
    if hit_artist.is_none()
        && !allow_missing_artist
        && criteria
            .iter()
            .any(|&(_, artist)| !is_generic_artist_name(artist))
    {
        return None;
    }
    criteria
        .iter()
        .filter_map(|&(title, artist)| {
            if !title.trim().is_empty() && hit_title.is_some_and(|name| !title_matches(title, name))
            {
                return None;
            }
            if is_generic_artist_name(artist) {
                return Some(0);
            }
            match hit_artist {
                Some(name) => {
                    let expected =
                        title_feature_credit(title).map(|credit| format!("{artist}, {credit}"));
                    let candidate = hit_title
                        .and_then(title_feature_credit)
                        .map(|credit| format!("{name}, {credit}"));
                    artist_match_rank(
                        expected.as_deref().unwrap_or(artist),
                        candidate.as_deref().unwrap_or(name),
                    )
                }
                None => allow_missing_artist.then_some(2),
            }
        })
        .min()
}

/// Pick the best hit from a search response, preferring synced lyrics closest
/// to `duration_secs`, while rejecting mismatched versions, mismatched titles,
/// or (when expected artists are enforced) mismatched artists.
#[cfg_attr(not(test), allow(dead_code))]
fn pick_best_hit<'a>(
    hits: &'a [LrclibHit],
    query_title: &str,
    duration_secs: u64,
) -> Option<&'a LrclibHit> {
    pick_best_hit_matching(hits, query_title, duration_secs, &[(query_title, "")], true)
}

fn lyric_trigrams(text: impl Iterator<Item = char>) -> std::collections::HashSet<[char; 3]> {
    let chars: Vec<_> = text
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

fn matching_timed_lyrics(
    hits: &[LrclibHit],
    track_id: &str,
    plain: &str,
    version_title: &str,
    duration_secs: u64,
    criteria: HitMatchCriteria<'_>,
) -> Option<LyricsBundle> {
    let mut candidates: Vec<_> = hits
        .iter()
        .filter_map(|hit| {
            if hit.track_name.as_deref()?.trim().is_empty()
                || is_generic_artist_name(hit.artist_name.as_deref()?)
                || !has_usable_synced(hit, duration_secs)
            {
                return None;
            }
            let score = lrclib_hit_score_matching(
                hit,
                version_title,
                duration_secs,
                criteria,
                HitLookup::TimedUpgrade,
            )?;
            Some((score, hit))
        })
        .collect();
    candidates.sort_by_key(|(score, _)| *score);
    let reference = lyric_trigrams(plain.chars());
    if reference.is_empty() {
        return None;
    }
    candidates.into_iter().find_map(|(_, hit)| {
        let timed = bundle_from_hit(track_id, hit, "lrclib:search")?;
        if !timed.synced || timed.lines.first()?.time_ms >= timed.lines.last()?.time_ms {
            return None;
        }
        let words = lyric_trigrams(timed.lines.iter().flat_map(|line| line.text.chars()));
        let overlap = reference.intersection(&words).count();
        (overlap * 3 >= reference.len().max(words.len()) * 2).then_some(timed)
    })
}

fn pick_best_hit_matching<'a>(
    hits: &'a [LrclibHit],
    version_title: &str,
    duration_secs: u64,
    criteria: HitMatchCriteria<'_>,
    allow_instrumental: bool,
) -> Option<&'a LrclibHit> {
    hits.iter()
        .filter(|hit| allow_instrumental || hit.instrumental != Some(true))
        .filter_map(|hit| {
            lrclib_hit_score_matching(
                hit,
                version_title,
                duration_secs,
                criteria,
                HitLookup::Search,
            )
            .map(|k| (hit, k))
        })
        .min_by_key(|&(_, key)| key)
        .map(|(hit, _)| hit)
}

/// Pick a hit from a title-only search. Such a query matches too broadly,
/// so a hit is only accepted when its title matches and its duration agrees
/// within ±6s; without a track duration, fall back to the regular ranking.
#[cfg_attr(not(test), allow(dead_code))]
fn pick_title_only_hit<'a>(
    hits: &'a [LrclibHit],
    query_title: &str,
    duration_secs: u64,
) -> Option<&'a LrclibHit> {
    pick_best_hit_matching(hits, query_title, duration_secs, &[(query_title, "")], true)
}

#[derive(Clone, Copy)]
enum HitLookup {
    Direct,
    Search,
    TimedUpgrade,
}

/// Deterministic ranking key `(tier, artist_rank, is_inst_rank, delta_ms)` for LRCLIB search hits:
/// - Tier 0: usable synced + within ±2.5s
/// - Tier 1: usable synced + within ±`mid_tolerance_secs`
/// - Tier 2: usable plain + within ±2.5s
/// - Tier 3: usable synced + within ±`max_tolerance_secs`
/// - Tier 4: usable plain + within ±`mid_tolerance_secs`
/// - Tier 5: usable synced + duration unknown (when `allow_unknown_duration`)
/// - Tier 6: usable plain + within ±`max_tolerance_secs`
/// - Tier 7: usable plain + duration unknown (when `allow_unknown_duration`)
fn lrclib_hit_score_matching(
    hit: &LrclibHit,
    version_title: &str,
    duration_secs: u64,
    criteria: HitMatchCriteria<'_>,
    lookup: HitLookup,
) -> Option<(u8, u8, u8, u64)> {
    if has_version_mismatch(version_title, hit) {
        return None;
    }
    let artist_rank = metadata_match_rank(criteria, hit, matches!(lookup, HitLookup::Direct))?;
    let instrumental = hit.instrumental == Some(true);
    let is_inst_rank = u8::from(instrumental);
    let (mid_tolerance_secs, max_tolerance_secs, allow_unknown_duration) = match lookup {
        HitLookup::Direct if instrumental => (3.0, 3.0, duration_secs == 0),
        HitLookup::Direct => (6.0, 15.0, true),
        HitLookup::Search => (3.0, 6.0, duration_secs == 0),
        HitLookup::TimedUpgrade => (2.5, 2.5, false),
    };

    let is_synced = if instrumental || has_usable_synced(hit, duration_secs) {
        true
    } else if has_usable_plain(hit)
        && hit
            .synced_lyrics
            .as_deref()
            .is_none_or(|lrc| !lrc_ends_after_track(&parse_lrc(lrc), duration_secs))
    {
        false
    } else {
        return None;
    };

    if duration_secs == 0 || hit.duration.is_none() {
        let tier = if is_synced { 5 } else { 7 };
        return allow_unknown_duration.then_some((tier, artist_rank, is_inst_rank, 0));
    }

    let secs = hit.duration?;
    if !secs.is_finite() {
        return None;
    }
    let delta_secs = (secs - duration_secs as f64).abs();
    if delta_secs > max_tolerance_secs || (artist_rank == 1 && delta_secs > 2.5) {
        return None;
    }
    let tier = match (
        is_synced,
        delta_secs <= 2.5,
        delta_secs <= mid_tolerance_secs,
    ) {
        (true, true, _) => 0,
        (true, false, true) => 1,
        (false, true, _) => 2,
        (true, false, false) => 3,
        (false, false, true) => 4,
        (false, false, false) => 6,
    };
    let delta_ms = (delta_secs * 1000.0).round() as u64;
    Some((tier, artist_rank, is_inst_rank, delta_ms))
}

/// Whether the hit carries synced lyrics worth using.
fn has_usable_synced(hit: &LrclibHit, duration_secs: u64) -> bool {
    hit.synced_lyrics.as_deref().is_some_and(|lrc| {
        let lines = parse_lrc(lrc);
        !lines.is_empty() && !lrc_ends_after_track(&lines, duration_secs)
    })
}

fn lrc_ends_after_track(lines: &[LyricLine], duration_secs: u64) -> bool {
    duration_secs > 0
        && lines.last().is_some_and(|line| {
            line.time_ms > duration_secs.saturating_add(10).saturating_mul(1000)
        })
}

/// Whether the hit carries plain lyrics worth using.
fn has_usable_plain(hit: &LrclibHit) -> bool {
    hit.plain_lyrics
        .as_deref()
        .is_some_and(|plain| !plain.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn client(base: &str) -> LyricsClient {
        LyricsClient::new(reqwest::Client::new()).with_base_url(base.to_string())
    }

    /// Build a search/get hit with an optional synced/plain body and length.
    fn hit_with(synced: Option<&str>, plain: Option<&str>, duration: Option<f64>) -> LrclibHit {
        LrclibHit {
            track_name: None,
            artist_name: None,
            synced_lyrics: synced.map(str::to_string),
            plain_lyrics: plain.map(str::to_string),
            duration,
            instrumental: None,
        }
    }

    #[test]
    fn handles_multiple_timestamps_and_fills_end_ms() {
        let lines = parse_lrc("[00:12.00][01:05.00]Chorus\n[00:20.000]Verse 2\n");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 12_000);
        assert_eq!(lines[0].end_ms, Some(20_000));
        assert_eq!(lines[0].text, "Chorus");
        assert_eq!(lines[1].time_ms, 20_000);
        assert_eq!(lines[1].end_ms, Some(65_000));
        assert_eq!(lines[1].text, "Verse 2");
        assert_eq!(lines[2].time_ms, 65_000);
        assert_eq!(lines[2].end_ms, None);
        assert_eq!(lines[2].text, "Chorus");
    }

    #[test]
    fn parses_cjk_text_and_metadata_tags() {
        let lines = parse_lrc(
            "[ar:YOASOBI]\n[al:THE BOOK]\n[ti:夜に駆ける]\n[00:01.123]夜に駆ける\n[03:41.999]終わらない\n",
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].time_ms, 1_123);
        assert_eq!(lines[0].text, "夜に駆ける");
        assert_eq!(lines[0].end_ms, Some(3 * 60_000 + 41_999));
        assert_eq!(lines[1].time_ms, 3 * 60_000 + 41_999);
        assert_eq!(lines[1].end_ms, None);
        assert_eq!(lines[1].text, "終わらない");
    }

    #[test]
    fn applies_positive_and_negative_offsets() {
        let lines = parse_lrc("[offset:+500]\n[00:10.000]A\n");
        assert_eq!(lines[0].time_ms, 9_500);

        let lines = parse_lrc("[offset:-250]\n[00:10.000]A\n");
        assert_eq!(lines[0].time_ms, 10_250);
    }

    #[test]
    fn sorts_out_of_order_lines() {
        let lines = parse_lrc("[00:30.000]B\n[00:10.000]A\n[01:00.000]C\n");
        let stamps: Vec<u64> = lines.iter().map(|line| line.time_ms).collect();
        assert_eq!(stamps, vec![10_000, 30_000, 60_000]);
        assert_eq!(lines[0].text, "A");
        assert_eq!(lines[0].end_ms, Some(30_000));
        assert_eq!(lines[2].end_ms, None);
    }

    #[test]
    fn strips_enhanced_word_tags() {
        let lines = parse_lrc("[00:10.00]<00:10.00>バラ<00:12.50>バラ\n");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "バラバラ");
        assert_eq!(lines[0].time_ms, 10_000);
    }

    #[test]
    fn fractional_digits_scale_to_milliseconds() {
        assert_eq!(parse_time_tag("00:12"), Some(12_000));
        assert_eq!(parse_time_tag("00:12.5"), Some(12_500));
        assert_eq!(parse_time_tag("00:12.05"), Some(12_050));
        assert_eq!(parse_time_tag("00:12.005"), Some(12_005));
        // 4+ digits are sub-millisecond precision: truncate, don't round or overflow.
        assert_eq!(parse_time_tag("00:12.0049"), Some(12_004));
        assert_eq!(
            parse_time_tag("00:12.1234567890123456789012345"),
            Some(12_123)
        );
        assert_eq!(
            parse_time_tag("00:12.9876543210987654321098765"),
            Some(12_987)
        );
        assert_eq!(parse_time_tag("00:12.12a"), None);
        assert_eq!(parse_time_tag("02:03.250"), Some(123_250));
    }

    #[test]
    fn parses_enhanced_a2_words_preserving_spacing_and_end_ms() {
        let lines =
            parse_lrc("[00:10.00] <00:10.00>Hello <00:10.500>world \n[00:12.00]Plain line\n");
        assert_eq!(lines.len(), 2);

        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(
            lines[0].words,
            vec![
                LyricWord {
                    start_ms: 10_000,
                    end_ms: Some(10_500),
                    text: "Hello ".to_string(),
                },
                LyricWord {
                    start_ms: 10_500,
                    end_ms: None,
                    text: "world".to_string(),
                },
            ]
        );
        let joined: String = lines[0].words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined, lines[0].text);

        assert_eq!(lines[1].text, "Plain line");
        assert!(lines[1].words.is_empty());
    }

    #[test]
    fn offset_tag_is_case_insensitive_and_shifts_words() {
        let lines =
            parse_lrc("[OFFSET:+500]\n[00:00.20]<00:00.20>Hi <00:00.80>there\n[00:02.00]Next\n");
        assert_eq!(lines[0].time_ms, 0);
        assert_eq!(lines[0].end_ms, Some(1_500));
        assert_eq!(
            lines[0].words,
            vec![
                LyricWord {
                    start_ms: 0,
                    end_ms: Some(300),
                    text: "Hi ".to_string(),
                },
                LyricWord {
                    start_ms: 300,
                    end_ms: None,
                    text: "there".to_string(),
                },
            ]
        );

        let lines = parse_lrc("[Offset:-250]\n[00:10.00]<00:10.00>A<00:10.50>B\n");
        assert_eq!(lines[0].time_ms, 10_250);
        assert_eq!(lines[0].words[0].start_ms, 10_250);
        assert_eq!(lines[0].words[0].end_ms, Some(10_750));
        assert_eq!(lines[0].words[1].start_ms, 10_750);
        assert_eq!(lines[0].words[1].end_ms, None);
    }

    #[test]
    fn active_line_index_binary_search_boundaries() {
        let lines = parse_lrc("[00:10.00]A\n[00:20.00]B\n[00:30.00]C\n");

        assert_eq!(active_line_index(&lines, 0), None);
        assert_eq!(active_line_index(&lines, 9_999), None);
        assert_eq!(active_line_index(&lines, 10_000), Some(0));
        assert_eq!(active_line_index(&lines, 19_999), Some(0));
        assert_eq!(active_line_index(&lines, 20_000), Some(1));
        assert_eq!(active_line_index(&lines, 123_456), Some(2));
        assert_eq!(active_line_index(&[], 1_000), None);
    }

    #[tokio::test]
    async fn fetch_builds_synced_bundle_from_get_endpoint() {
        let body = serde_json::json!({
            "trackName": "夜に駆ける",
            "artistName": "YOASOBI",
            "syncedLyrics": "[00:01.000]夜に\n[00:03.500]駆ける\n",
            "plainLyrics": "夜に\n駆ける\n",
        })
        .to_string();
        let base = testutil::spawn(vec![(200, body)]);

        let bundle = client(&base)
            .fetch_lyrics("yt-123", "夜に駆ける", "YOASOBI", 254_000)
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:get");
        assert_eq!(bundle.track_id, "yt-123");
        assert_eq!(bundle.lines.len(), 2);
        assert_eq!(bundle.lines[0].text, "夜に");
        assert_eq!(bundle.lines[0].time_ms, 1_000);
        assert_eq!(bundle.lines[0].end_ms, Some(3_500));
        assert_eq!(bundle.plain.as_deref(), Some("夜に\n駆ける"));
    }

    #[tokio::test]
    async fn fetch_upgrades_plain_get_only_to_matching_timed_text() {
        let plain = serde_json::json!({
            "trackName":"春の道", "artistName":"青空", "duration":200,
            "plainLyrics":"風が街を抜ける\n窓に朝の光がさす"
        });
        let timed = "[00:03.00]風が 街を抜ける。\n[00:11.50]窓に朝の光がさす";
        let search = serde_json::json!([
            {"trackName":"春の道","artistName":"夕空","duration":200,"syncedLyrics":timed},
            {"trackName":"春の道","artistName":"青空","duration":200,"syncedLyrics":"[00:02.00]A\n[00:03]translation"},
            {"trackName":"春の道","artistName":"青空","duration":200,"syncedLyrics":"malformed"},
            {"trackName":"春の道","artistName":"青空","duration":200.2,"syncedLyrics":timed}
        ]);
        for noisy in [false, true] {
            let mut replies = vec![(200, plain.to_string()), (200, search.to_string())];
            if noisy {
                replies.insert(0, (404, String::new()));
            }
            let title = if noisy {
                "春の道 (Official MV)"
            } else {
                "春の道"
            };
            let bundle = client(&testutil::spawn(replies))
                .fetch_lyrics("id", title, "青空", 200_000)
                .await
                .unwrap();
            assert!(bundle.synced);
            assert_eq!(bundle.source, "lrclib:search");
            assert_eq!(bundle.lines[1].time_ms, 11_500);
            assert_eq!(
                bundle.plain.as_deref(),
                Some("風が街を抜ける\n窓に朝の光がさす")
            );
        }
    }

    #[tokio::test]
    async fn fetch_preserves_plain_get_if_timed_search_fails_or_cannot_confirm_identity() {
        let plain = serde_json::json!({"plainLyrics":"Original words", "duration":200});
        let timed = "[00:01]Original\n[00:02]words";
        let unsafe_matches = serde_json::json!([
            {"trackName":"Song","artistName":"Someone else","duration":200,"syncedLyrics":timed},
            {"trackName":"Song (Live)","artistName":"Sunrise","duration":200,"syncedLyrics":timed},
            {"trackName":"Song","artistName":"Sunrise","duration":205,"syncedLyrics":timed},
            {"trackName":"Song","artistName":"Sunrise","syncedLyrics":timed},
            {"trackName":"Song","duration":200,"syncedLyrics":timed},
            {"artistName":"Sunrise","duration":200,"syncedLyrics":timed},
            {"trackName":"Song","artistName":"Sunrise","duration":200,"syncedLyrics":"[00:01]Other\n[00:02]song"},
            {"trackName":"Song","artistName":"Sunrise","duration":200,"syncedLyrics":"[00:00]Original\n[00:00]words"}
        ]);
        for response in [
            None,
            Some((429, String::new())),
            Some((200, unsafe_matches.to_string())),
        ] {
            let mut replies = vec![(200, plain.to_string())];
            replies.extend(response);
            let bundle = client(&testutil::spawn(replies))
                .fetch_lyrics("id", "Song", "Sunrise", 200_000)
                .await
                .unwrap();
            assert!(!bundle.synced);
            assert_eq!(bundle.source, "lrclib:get");
            assert_eq!(bundle.plain.as_deref(), Some("Original words"));
        }
    }

    #[tokio::test]
    async fn fetch_falls_back_to_search_after_get_duration_mismatch() {
        let mismatched = serde_json::json!({
            "syncedLyrics": "[00:01.000]wrong song",
            "duration": 270.0,
        });
        let matching = serde_json::json!([
            { "trackName": "Song", "artistName": "Artist", "plainLyrics": "matched", "duration": 254.0 },
        ]);
        let base = testutil::spawn(vec![
            (200, mismatched.to_string()),
            (200, matching.to_string()),
        ]);
        let bundle = client(&base)
            .fetch_lyrics("id", "Song", "Artist", 254_000)
            .await
            .unwrap();
        assert_eq!(bundle.source, "lrclib:search");
        assert_eq!(bundle.plain.as_deref(), Some("matched"));
    }

    #[tokio::test]
    async fn fetch_falls_back_to_search_after_get_miss() {
        let search_body = serde_json::json!([
            { "trackName": "Title", "artistName": "Artist", "syncedLyrics": "[00:05.000]fallback", "plainLyrics": null },
        ])
        .to_string();
        let base = testutil::spawn(vec![(404, String::new()), (200, search_body)]);

        let bundle = client(&base)
            .fetch_lyrics("id", "Title", "Artist", 0)
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:search");
        assert_eq!(bundle.lines.len(), 1);
        assert_eq!(bundle.lines[0].time_ms, 5_000);
        assert_eq!(bundle.lines[0].text, "fallback");
    }

    #[tokio::test]
    async fn fetch_returns_empty_bundle_when_nothing_found() {
        // 1: raw /api/get miss; 2: artist+title search without hits;
        // 3: the title-only fallback search, also without hits.
        let base = testutil::spawn(vec![
            (404, String::new()),
            (200, "[]".to_string()),
            (200, "[]".to_string()),
        ]);

        let bundle = client(&base).fetch_lyrics("id", "T", "A", 0).await.unwrap();

        assert!(!bundle.synced);
        assert!(bundle.lines.is_empty());
        assert!(bundle.plain.is_none());
        assert_eq!(bundle.source, "lrclib");
        assert_eq!(bundle.track_id, "id");
    }

    #[tokio::test]
    async fn fetch_uses_plain_lyrics_when_unsynced() {
        let body =
            serde_json::json!({ "plainLyrics": "just words", "syncedLyrics": null }).to_string();
        let base = testutil::spawn(vec![(200, body)]);

        let bundle = client(&base).fetch_lyrics("id", "T", "A", 0).await.unwrap();

        assert!(!bundle.synced);
        assert!(bundle.lines.is_empty());
        assert_eq!(bundle.plain.as_deref(), Some("just words"));
        assert_eq!(bundle.source, "lrclib:get");
    }

    #[tokio::test]
    async fn instrumental_candidates_do_not_hide_matching_vocals() {
        let instrumental = serde_json::json!({
            "trackName": "Song", "artistName": "Artist", "duration": 200,
            "instrumental": true,
        });
        let vocal = serde_json::json!({
            "trackName": "Song", "artistName": "Artist", "duration": 202,
            "syncedLyrics": "[00:01.000]Vocal",
        });
        for (direct, duration_ms, allow_instrumental) in [
            ((404, String::new()), 200_000, true),
            ((200, instrumental.to_string()), 200_000, false),
            ((200, instrumental.to_string()), 0, true),
        ] {
            let hits = serde_json::json!([instrumental, vocal]);
            let base = testutil::spawn(vec![direct, (200, hits.to_string())]);
            let bundle = client(&base)
                .fetch_lyrics_opts("id", "Song", "Artist", duration_ms, allow_instrumental)
                .await
                .unwrap();
            assert!(bundle.synced && !bundle.instrumental);
            assert_eq!(bundle.lines[0].text, "Vocal");
        }
    }

    #[test]
    fn featured_artist_stops_at_annotation_boundary() {
        for title in [
            "Song (feat. X) - Remastered",
            "Song [ft. X] - Remastered",
            "Song 【feat. X】 - Remastered",
            "Song （feat. X） - Remastered",
            "Song feat. X - Remastered",
        ] {
            assert_eq!(title_feature_credit(title), Some("X"), "{title}");
        }
    }

    #[test]
    fn clean_track_title_strips_youtube_noise() {
        assert_eq!(
            clean_track_title("夜に駆ける (Official Music Video)"),
            "夜に駆ける"
        );
        assert_eq!(clean_track_title("アイドル [Official MV]"), "アイドル");
        assert_eq!(clean_track_title("ブリブリ [MV]"), "ブリブリ");
        assert_eq!(
            clean_track_title("歌に形はないけれど 【公式】"),
            "歌に形はないけれど"
        );
        assert_eq!(
            clean_track_title("Silence 【Official Music Video】"),
            "Silence"
        );
        assert_eq!(clean_track_title("Rocket (OFFICIAL VIDEO)"), "Rocket");
        assert_eq!(clean_track_title("Song (Lyric Video)"), "Song");
        assert_eq!(clean_track_title("Song (Official Audio)"), "Song");
        assert_eq!(
            clean_track_title("Stacked (Official Video) [MV]"),
            "Stacked"
        );
    }

    #[test]
    fn clean_track_title_strips_credits_first_take_and_leading_noise() {
        assert_eq!(clean_track_title("Song (feat. Someone)"), "Song");
        assert_eq!(clean_track_title("Song feat. Someone"), "Song");
        assert_eq!(clean_track_title("Song ft. Someone"), "Song");
        assert_eq!(clean_track_title("Song (prod. Beatmaker)"), "Song");
        assert_eq!(
            clean_track_title("メフィスト / THE FIRST TAKE"),
            "メフィスト"
        );
        assert_eq!(
            clean_track_title("song / The First Take (Official Video)"),
            "song"
        );
        assert_eq!(clean_track_title("【公式】夜に駆ける"), "夜に駆ける");
        assert_eq!(
            clean_track_title("【公式】夜に駆ける (Official Video)"),
            "夜に駆ける"
        );
        // never blank out the whole title
        assert_eq!(clean_track_title("(Official Video)"), "(Official Video)");
        assert_eq!(clean_track_title("feat. Someone"), "feat. Someone");
        assert_eq!(clean_track_title("Left. Right"), "Left. Right");
        assert_eq!(clean_track_title("   "), "");
    }

    #[test]
    fn clean_artist_name_strips_channel_suffixes() {
        assert_eq!(clean_artist_name("YOASOBI - Topic"), "YOASOBI");
        assert_eq!(clean_artist_name("yoasobi - TOPIC"), "yoasobi");
        assert_eq!(clean_artist_name("ArtistVEVO"), "Artist");
        assert_eq!(clean_artist_name("Artist - Official"), "Artist");
        assert_eq!(clean_artist_name("Artist Official Channel"), "Artist");
        assert_eq!(clean_artist_name("Artist - Official Channel"), "Artist");
        assert_eq!(clean_artist_name("  Many   Spaces  "), "Many Spaces");
        // never blank out the whole name
        assert_eq!(clean_artist_name("VEVO"), "VEVO");
        assert_eq!(clean_artist_name(""), "");
    }

    #[test]
    fn split_artist_title_handles_youtube_patterns() {
        assert_eq!(
            split_artist_title_from_youtube("YOASOBI - 夜に駆ける"),
            Some(("YOASOBI".to_string(), "夜に駆ける".to_string()))
        );
        assert_eq!(
            split_artist_title_from_youtube("Ado 「うっせぇわ」"),
            Some(("Ado".to_string(), "うっせぇわ".to_string()))
        );
        assert_eq!(
            split_artist_title_from_youtube("A - B - C"),
            Some(("A".to_string(), "B - C".to_string()))
        );
        assert_eq!(split_artist_title_from_youtube("no separator"), None);
        assert_eq!(split_artist_title_from_youtube(" - Part"), None);
        assert_eq!(split_artist_title_from_youtube("「Untitled」"), None);
    }

    #[test]
    fn generic_artist_detection() {
        assert!(is_generic_artist_name(""));
        assert!(is_generic_artist_name("  "));
        assert!(is_generic_artist_name("Unknown Artist"));
        assert!(is_generic_artist_name("-"));
        assert!(!is_generic_artist_name("YOASOBI"));
        assert!(!is_generic_artist_name("A"));
    }

    #[test]
    fn search_ranking_prefers_duration_matched_synced_hit() {
        let hits = vec![
            hit_with(None, Some("plain"), Some(300.0)),
            hit_with(Some("[00:01.00]synced"), None, Some(303.0)),
            hit_with(Some("[00:01.00]other"), None, Some(400.0)),
        ];
        let best = pick_best_hit(&hits, "", 300).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]synced"));

        // Without a track duration, any synced hit still beats plain text.
        let hits = vec![
            hit_with(None, Some("plain"), None),
            hit_with(Some("[00:01.00]synced"), None, None),
        ];
        assert!(pick_best_hit(&hits, "", 0).unwrap().synced_lyrics.is_some());
    }

    #[test]
    fn search_ranking_falls_back_to_duration_matched_plain() {
        let hits = vec![hit_with(None, Some("plain"), Some(302.0))];
        let best = pick_best_hit(&hits, "", 300).unwrap();
        assert_eq!(best.plain_lyrics.as_deref(), Some("plain"));

        let hits = vec![
            hit_with(None, Some("plain"), Some(300.0)),
            hit_with(Some("[00:01.00]synced"), None, Some(305.0)),
        ];
        assert_eq!(
            pick_best_hit(&hits, "", 300)
                .unwrap()
                .plain_lyrics
                .as_deref(),
            Some("plain")
        );
    }

    #[test]
    fn search_ranking_rejects_duration_mismatches_for_synced_and_plain_hits() {
        let hits = [
            hit_with(Some("[00:01.00]synced"), None, Some(306.1)),
            hit_with(None, Some("plain"), Some(293.9)),
        ];
        assert!(pick_best_hit(&hits, "", 300).is_none());

        let hits = [
            hit_with(Some("[00:01.00]synced"), None, Some(999.0)),
            hit_with(None, Some("plain"), None),
        ];
        assert!(pick_best_hit(&hits, "", 300).is_none());
        assert!(pick_best_hit(&hits[1..], "", 0).is_some());
    }

    #[test]
    fn title_only_hits_must_agree_on_duration() {
        let hits = vec![
            hit_with(None, Some("plain"), Some(999.0)),
            hit_with(Some("[00:01.00]synced"), None, Some(254.0)),
        ];
        let best = pick_title_only_hit(&hits, "", 254).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]synced"));

        // Nothing within ±6s: reject everything, even synced lyrics.
        let hits = vec![hit_with(Some("[00:01.00]synced"), None, Some(999.0))];
        assert!(pick_title_only_hit(&hits, "", 254).is_none());

        // Unknown track duration: fall back to the regular ranking.
        let hits = vec![hit_with(None, Some("plain"), None)];
        let best = pick_title_only_hit(&hits, "", 0).unwrap();
        assert_eq!(best.plain_lyrics.as_deref(), Some("plain"));
    }

    #[test]
    fn search_ranking_picks_closest_duration_over_first_hit() {
        let hits = vec![
            hit_with(Some("[00:01.00]mid"), None, Some(305.0)),
            hit_with(Some("[00:01.00]exact"), None, Some(300.5)),
        ];
        let best = pick_best_hit(&hits, "", 300).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]exact"));

        let same_tier = vec![
            hit_with(Some("[00:01.00]2s-off"), None, Some(302.0)),
            hit_with(Some("[00:01.00]0.5s-off"), None, Some(300.5)),
        ];
        let best = pick_best_hit(&same_tier, "", 300).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]0.5s-off"));

        let title_hits = vec![
            hit_with(Some("[00:01.00]far"), None, Some(308.0)),
            hit_with(Some("[00:01.00]near"), None, Some(301.0)),
        ];
        let best = pick_title_only_hit(&title_hits, "", 300).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]near"));
    }

    #[test]
    fn lrclib_hit_tolerates_missing_duration() {
        let hit: LrclibHit = serde_json::from_str(
            r#"{"trackName":"T","artistName":"A","syncedLyrics":null,"plainLyrics":"x"}"#,
        )
        .unwrap();
        assert_eq!(hit.duration, None);

        let hit: LrclibHit = serde_json::from_str(r#"{"duration": 253.5}"#).unwrap();
        assert_eq!(hit.duration, Some(253.5));
    }

    #[tokio::test]
    async fn fetch_retries_get_with_cleaned_metadata() {
        // 1: raw /api/get with the noisy title and channel artist → miss.
        // 2: cleaned /api/get → a lyrics *object*, which only a /api/get
        //    call can consume (searches expect arrays).
        let cleaned = serde_json::json!({
            "trackName": "夜に駆ける",
            "artistName": "YOASOBI",
            "syncedLyrics": "[00:01.000]夜に\n",
            "plainLyrics": null,
        })
        .to_string();
        let base = testutil::spawn(vec![(404, String::new()), (200, cleaned)]);

        let bundle = client(&base)
            .fetch_lyrics(
                "id",
                "夜に駆ける (Official Music Video)",
                "YOASOBI - Topic",
                0,
            )
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:get");
        assert_eq!(bundle.lines[0].text, "夜に");
    }

    #[tokio::test]
    async fn fetch_search_ranks_duration_matched_synced_first() {
        // Raw and cleaned metadata agree, so there is no second /api/get;
        // the search must rank the duration-matched synced hit over the plain one.
        let search = serde_json::json!([
            { "artistName": "Artist", "syncedLyrics": null, "plainLyrics": "plain", "duration": 300 },
            { "artistName": "Artist", "syncedLyrics": "[00:01.000]synced", "plainLyrics": null, "duration": 201 },
        ])
        .to_string();
        let base = testutil::spawn(vec![(404, String::new()), (200, search)]);

        let bundle = client(&base)
            .fetch_lyrics("id", "Title", "Artist", 200_000)
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:search");
        assert_eq!(bundle.lines[0].text, "synced");
    }

    #[tokio::test]
    async fn fetch_falls_back_to_title_only_search_with_duration_guard() {
        // 1: raw /api/get miss. 2: cleaned /api/get miss. 3: artist+title
        // search, empty. 4: title-only search — only the hit whose duration
        // is within ±6s may be accepted.
        let title_only = serde_json::json!([
            { "artistName": "YOASOBI", "plainLyrics": "a cover of the wrong song", "duration": 999 },
            { "syncedLyrics": "[00:01.000]missing artist", "duration": 254 },
            { "artistName": "YOASOBI", "syncedLyrics": "[00:02.000]matched", "duration": 254 },
        ])
        .to_string();
        let base = testutil::spawn(vec![
            (404, String::new()),
            (404, String::new()),
            (200, "[]".to_string()),
            (200, title_only),
        ]);

        let bundle = client(&base)
            .fetch_lyrics("id", "夜に駆ける (Official MV)", "YOASOBI", 254_000)
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:search");
        assert_eq!(bundle.lines[0].text, "matched");
        assert_eq!(bundle.lines[0].time_ms, 2_000);
    }

    #[tokio::test]
    async fn fetch_splits_artist_from_title_when_artist_is_generic() {
        // 1: raw /api/get with the whole "Artist - Song" string → miss.
        // 2: cleaned /api/get after the YouTube split → plain lyrics.
        let cleaned =
            serde_json::json!({ "plainLyrics": "just words", "syncedLyrics": null }).to_string();
        let base = testutil::spawn(vec![(404, String::new()), (200, cleaned)]);

        let bundle = client(&base)
            .fetch_lyrics("id", "YOASOBI - 夜に駆ける", "", 0)
            .await
            .unwrap();

        assert!(!bundle.synced);
        assert_eq!(bundle.source, "lrclib:get");
        assert_eq!(bundle.plain.as_deref(), Some("just words"));
    }

    #[tokio::test]
    async fn fetch_skips_title_only_search_when_query_is_already_title_only() {
        // No separator to split on and no cleaning gain: the search query
        // is already the bare title, so the title-only retry must not
        // repeat it — a third request would exhaust the mock responses and
        // fail the fetch.
        let base = testutil::spawn(vec![(404, String::new()), (200, "[]".to_string())]);

        let bundle = client(&base)
            .fetch_lyrics("id", "Song", "", 0)
            .await
            .unwrap();

        assert!(!bundle.synced);
        assert!(bundle.lines.is_empty());
        assert_eq!(bundle.source, "lrclib");
    }

    #[tokio::test]
    async fn fetch_lyrics_ovh_parses_plain_lyrics_and_handles_404() {
        let base = testutil::spawn(vec![
            (
                200,
                serde_json::json!({ "lyrics": "Line 1\r\nLine 2\r\n" }).to_string(),
            ),
            (404, String::new()),
        ]);
        let cli = LyricsClient::new(reqwest::Client::new()).with_lyrics_ovh_base_url(base);

        let hit = cli
            .fetch_lyrics_ovh("vid-1", "YOASOBI - 夜に駆ける (Official Video)", "")
            .await
            .unwrap()
            .expect("lyrics.ovh hit");
        assert!(!hit.synced);
        assert_eq!(hit.source, "lyrics.ovh");
        assert_eq!(hit.track_id, "vid-1");
        assert!(hit.lines.is_empty());
        assert_eq!(hit.plain.as_deref(), Some("Line 1\nLine 2"));

        let miss = cli
            .fetch_lyrics_ovh("vid-2", "Missing Song", "Missing Artist")
            .await
            .unwrap();
        assert!(miss.is_none());

        let blank_artist = cli
            .fetch_lyrics_ovh("vid-3", "Single Title Only", "")
            .await
            .unwrap();
        assert!(blank_artist.is_none());
    }

    #[test]
    fn parse_vtt_handles_tags_entities_noise_and_rolling_captions() {
        let vtt = "\u{feff}WEBVTT\nKind: captions\nLanguage: en\n\n\
            NOTE ignored comment\n\n\
            00:01.000 --> 00:03.000 align:start position:0%\n\
            [Music]\n\n\
            00:03.000 --> 00:05.500\n\
            <c>First</c> <00:03.500><c>line &amp; &quot;quoted&quot;</c>\n\n\
            00:05.500 --> 00:05.510\n\
            First line &amp; &quot;quoted&quot;\n\n\
            00:05.510 --> 00:08.000\n\
            First line &amp; &quot;quoted&quot;\n\
            Second &lt;line&gt; &#39;here&#39;\n\n\
            00:08.500 --> 00:10.000\n\
            ♪ ♪\n\n\
            00:10.000 --> 00:12.000\n\
            [拍手]\n\n\
            01:02:03.450 --> 01:02:06.000\n\
            [Applause]\n\
            Final chorus\n";

        let lines = parse_vtt(vtt);
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0].time_ms, 3_000);
        assert_eq!(lines[0].end_ms, Some(5_510));
        assert_eq!(lines[0].text, "First line & \"quoted\"");

        assert_eq!(lines[1].time_ms, 5_510);
        assert_eq!(lines[1].end_ms, Some(8_000));
        assert_eq!(lines[1].text, "Second <line> 'here'");

        assert_eq!(lines[2].time_ms, 3_723_450);
        assert_eq!(lines[2].end_ms, Some(3_726_000));
        assert_eq!(lines[2].text, "Final chorus");
    }

    #[test]
    fn parse_vtt_timestamp_handles_long_and_malformed_fractions_without_overflow() {
        assert_eq!(
            parse_vtt_timestamp("00:01.0000000000000000000000000"),
            Some(1_000)
        );
        assert_eq!(
            parse_vtt_timestamp("00:01.9876543210987654321098765"),
            Some(1_987)
        );
        assert_eq!(parse_vtt_timestamp("00:01.5"), Some(1_500));
        assert_eq!(parse_vtt_timestamp("00:01.05"), Some(1_050));
        assert_eq!(parse_vtt_timestamp("00:01."), None);
        assert_eq!(parse_vtt_timestamp("00:01.12a"), None);
        assert_eq!(parse_vtt_timestamp("9999999999999999:00.000"), None);

        let vtt = "WEBVTT\n\n00:01.0000000000000000000000000 --> 00:02.1234567890123456789012345\nSafe cue\n";
        let lines = parse_vtt(vtt);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].time_ms, 1_000);
        assert_eq!(lines[0].end_ms, Some(2_123));
        assert_eq!(lines[0].text, "Safe cue");
    }

    #[test]
    fn parse_lrc_trailing_word_tag_sets_last_word_end_ms_and_untagged_stays_none() {
        let lrc = "\
[00:10.00]<00:10.00>Hello <00:10.50>world<00:11.20>
[00:20.00]<00:20.00>Untagged <00:20.40>final
[00:30.00]Next line";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0].words.len(), 2);
        assert_eq!(lines[0].words[0].text, "Hello ");
        assert_eq!(lines[0].words[0].end_ms, Some(10_500));
        assert_eq!(lines[0].words[1].text, "world");
        assert_eq!(lines[0].words[1].start_ms, 10_500);
        assert_eq!(lines[0].words[1].end_ms, Some(11_200));

        assert_eq!(lines[1].words.len(), 2);
        assert_eq!(lines[1].words[1].text, "final");
        assert_eq!(lines[1].words[1].end_ms, None);
    }

    #[test]
    fn search_ranking_prefers_exact_plain_over_drifted_or_unknown_synced() {
        let hits = vec![
            hit_with(Some("[00:01.00]drifted-synced"), None, Some(312.0)),
            hit_with(Some("[00:01.00]unknown-synced"), None, None),
            hit_with(None, Some("exact-plain"), Some(300.5)),
        ];
        let best = pick_best_hit(&hits, "", 300).unwrap();
        assert_eq!(best.plain_lyrics.as_deref(), Some("exact-plain"));
    }

    #[test]
    fn lyrics_bundle_sanitize_enforces_limits_control_chars_and_monotonicity() {
        let long_text = "a".repeat(800);
        let mut many_words = Some(
            (0..120)
                .map(|i| rytm_core::types::LyricWord {
                    start_ms: if i % 2 == 0 { 5_000 } else { 4_000 },
                    end_ms: Some(3_000),
                    text: format!("w{i}\x07"),
                })
                .collect::<Vec<_>>(),
        );
        let mut lines = Vec::new();
        for idx in 0..1_050 {
            lines.push(LyricLine {
                time_ms: if idx == 0 { 2_000 } else { 1_000 },
                end_ms: Some(500),
                text: if idx == 0 {
                    format!("{long_text}\x00\x1b[31m")
                } else {
                    format!("Line {idx}\t\x08")
                },
                translation: None,
                words: if idx == 0 {
                    many_words.take().unwrap_or_default()
                } else {
                    Vec::new()
                },
                vocal_curve_ms: Vec::new(),
            });
        }
        let mut bundle = LyricsBundle {
            track_id: "t".to_string(),
            synced: true,
            instrumental: false,
            source: "lrclib".to_string(),
            lines,
            plain: Some(format!("Hello\x00\nWorld\x1b{}", "z".repeat(200_000))),
        };
        bundle.sanitize();

        assert_eq!(bundle.lines.len(), 1_000);
        assert!(bundle.lines[0].text.chars().count() <= 500);
        assert!(!bundle.lines[0].text.contains('\x00'));
        assert!(!bundle.lines[0].text.contains('\x1b'));
        assert_eq!(bundle.lines[0].words.len(), 100);
        assert!(bundle.lines[1].time_ms >= bundle.lines[0].time_ms);
        assert_eq!(bundle.lines[0].end_ms, Some(bundle.lines[0].time_ms));
        assert!(bundle.lines[0].words[1].start_ms >= bundle.lines[0].words[0].start_ms);
        let plain = bundle.plain.as_deref().unwrap();
        assert!(!plain.contains('\x00'));
        assert!(!plain.contains('\x1b'));
        assert!(plain.contains('\n'));
    }

    #[test]
    fn pick_best_hit_rejects_version_qualifier_mismatches() {
        let studio_hit = LrclibHit {
            track_name: Some("Midnight Song".to_string()),
            artist_name: None,
            synced_lyrics: Some("[00:01.00]studio".to_string()),
            plain_lyrics: None,
            duration: Some(200.0),
            instrumental: Some(false),
        };
        let remix_hit = LrclibHit {
            track_name: Some("Midnight Song (Club Remix)".to_string()),
            artist_name: None,
            synced_lyrics: Some("[00:01.00]remix".to_string()),
            plain_lyrics: None,
            duration: Some(200.0),
            instrumental: None,
        };
        let instrumental_hit = LrclibHit {
            track_name: Some("Midnight Song".to_string()),
            artist_name: None,
            synced_lyrics: Some("[00:01.00]la la".to_string()),
            plain_lyrics: None,
            duration: Some(200.0),
            instrumental: Some(true),
        };
        for qualifier in [
            "Acoustic",
            "Live",
            "Remix",
            "Instrumental",
            "Karaoke",
            "Sped Up",
            "Slowed",
        ] {
            let qualified = LrclibHit {
                track_name: Some(format!("Midnight Song ({qualifier})")),
                artist_name: None,
                synced_lyrics: Some("[00:01.00]variant".to_string()),
                plain_lyrics: None,
                duration: Some(200.0),
                instrumental: None,
            };
            assert!(
                pick_best_hit(&[qualified], "Midnight Song", 200).is_none(),
                "expected {qualifier} hit to be rejected for plain studio query"
            );
        }
        let hits = [instrumental_hit];
        let instrumental = pick_best_hit(&hits, "Midnight Song", 200).unwrap();
        let bundle = bundle_from_hit("track", instrumental, "lrclib:search").unwrap();
        assert!(bundle.instrumental);
        assert!(bundle.lines.is_empty() && bundle.plain.is_none());

        let binding = [remix_hit, studio_hit];
        let picks_studio = pick_best_hit(&binding, "Midnight Song", 200).unwrap();
        assert_eq!(
            picks_studio.synced_lyrics.as_deref(),
            Some("[00:01.00]studio")
        );

        let acoustic_hit = LrclibHit {
            track_name: Some("Midnight Song (Acoustic Version)".to_string()),
            artist_name: None,
            synced_lyrics: Some("[00:01.00]acoustic".to_string()),
            plain_lyrics: None,
            duration: Some(200.0),
            instrumental: None,
        };
        assert!(
            pick_best_hit(&[acoustic_hit], "Midnight Song (Acoustic)", 200).is_some(),
            "matching acoustic qualifier should be accepted"
        );
    }

    #[test]
    fn youtube_cover_split_and_strict_cjk_title_artist_matching() {
        // Cover upload where channel differs from the artist embedded in title.
        assert_eq!(
            normalize_metadata_for_lookup("LiSA - 炎", "송제이 SongJ"),
            ("炎".to_string(), "LiSA".to_string())
        );
        // Right-hand side video/version suffix must never be treated as song title.
        assert_eq!(
            split_artist_title_from_youtube("Midnight Song - Official MV"),
            None
        );
        assert_eq!(
            split_artist_title_from_youtube("Midnight Song - Acoustic Version"),
            None
        );
        assert_eq!(
            split_artist_title_from_youtube("Midnight Song - Instrumental"),
            None
        );

        let wrong_title = LrclibHit {
            track_name: Some("Catch you".to_string()),
            artist_name: Some("Some Artist".to_string()),
            synced_lyrics: Some("[00:01.00]Catch you, catch you Here we go".to_string()),
            plain_lyrics: None,
            duration: Some(275.0),
            instrumental: Some(false),
        };
        let wrong_cjk_title = LrclibHit {
            track_name: Some("炎上".to_string()),
            artist_name: Some("LiSA".to_string()),
            synced_lyrics: Some("[00:01.00]wrong cjk".to_string()),
            plain_lyrics: None,
            duration: Some(275.0),
            instrumental: Some(false),
        };
        let wrong_artist_same_title = LrclibHit {
            track_name: Some("炎".to_string()),
            artist_name: Some("別の歌手".to_string()),
            synced_lyrics: Some("[00:01.00]wrong artist".to_string()),
            plain_lyrics: None,
            duration: Some(275.0),
            instrumental: Some(false),
        };
        let right_hit = LrclibHit {
            track_name: Some("炎".to_string()),
            artist_name: Some("LiSA".to_string()),
            synced_lyrics: Some("[00:01.00]さよなら ありがとう".to_string()),
            plain_lyrics: None,
            duration: Some(275.0),
            instrumental: Some(false),
        };
        let criteria: HitMatchCriteria<'_> = &[("炎", "LiSA"), ("炎", "송제이 SongJ")];
        assert!(
            pick_best_hit_matching(
                &[wrong_title, wrong_cjk_title, wrong_artist_same_title],
                "炎",
                275,
                criteria,
                true,
            )
            .is_none()
        );
        let hits = [
            LrclibHit {
                track_name: Some("Catch you".to_string()),
                artist_name: Some("Other".to_string()),
                synced_lyrics: Some("[00:01.00]wrong".to_string()),
                plain_lyrics: None,
                duration: Some(275.0),
                instrumental: None,
            },
            right_hit,
        ];
        let picked = pick_best_hit_matching(&hits, "炎", 275, criteria, true).unwrap();
        assert_eq!(picked.track_name.as_deref(), Some("炎"));
        assert_eq!(picked.artist_name.as_deref(), Some("LiSA"));
    }

    #[tokio::test]
    async fn fetch_lyrics_rejects_unrelated_search_hit_for_cover_upload() {
        // 1: raw /api/get miss; 2: split ("炎", "LiSA") /api/get miss;
        // 3: "LiSA 炎" search returns only an unrelated hit with matching duration;
        // 4: title-only "炎" search returns wrong-artist hit -> must return empty.
        let unrelated = serde_json::json!([
            {
                "trackName": "Catch you",
                "artistName": "Other",
                "syncedLyrics": "[00:01.000]Catch you, catch you",
                "duration": 275.0
            }
        ])
        .to_string();
        let wrong_artist = serde_json::json!([
            {
                "trackName": "炎",
                "artistName": "別のアーティスト",
                "syncedLyrics": "[00:01.000]not LiSA",
                "duration": 275.0
            }
        ])
        .to_string();
        let base = testutil::spawn(vec![
            (404, String::new()),
            (404, String::new()),
            (200, unrelated),
            (200, wrong_artist),
        ]);

        let bundle = client(&base)
            .fetch_lyrics("vid-homura", "LiSA - 炎", "송제이 SongJ", 275_000)
            .await
            .unwrap();
        assert!(bundle.lines.is_empty());
        assert!(bundle.plain.is_none());
    }

    #[tokio::test]
    async fn fetch_lyrics_skips_wrong_artist_get_and_accepts_cleaned_video_metadata() {
        let wrong = serde_json::json!({
            "trackName": "星の歌",
            "artistName": "青空楽団",
            "syncedLyrics": "[00:01.00]別の歌詞",
            "duration": 200,
        });
        let right = serde_json::json!({
            "trackName": "星の歌",
            "artistName": "青空",
            "plainLyrics": "正しい歌詞",
            "duration": 200,
        });
        let base = testutil::spawn(vec![(200, wrong.to_string()), (200, right.to_string())]);

        let bundle = client(&base)
            .fetch_lyrics("id", "星の歌 (Official MV)", "青空 - Topic", 200_000)
            .await
            .unwrap();
        assert_eq!(bundle.plain.as_deref(), Some("正しい歌詞"));
    }

    #[tokio::test]
    async fn fetch_lyrics_rejects_same_title_wrong_artist_on_title_only_search() {
        for (title, artist, other_artist) in [
            ("Star Song", "Daybreak", "Moonlight"),
            ("星の歌", "青空", "夕空"),
        ] {
            let wrong = serde_json::json!([{
                "trackName": title,
                "artistName": other_artist,
                "plainLyrics": "Different song",
                "duration": 200,
            }]);
            let base = testutil::spawn(vec![
                (404, String::new()),
                (200, "[]".to_string()),
                (200, wrong.to_string()),
            ]);

            let bundle = client(&base)
                .fetch_lyrics("id", title, artist, 200_000)
                .await
                .unwrap();
            assert!(bundle.lines.is_empty());
            assert!(bundle.plain.is_none());
        }
    }

    #[tokio::test]
    async fn fetch_lyrics_keeps_title_and_artist_pairs_together() {
        let wrong = serde_json::json!({
            "trackName": "Star Song",
            "artistName": "Moonlight",
            "plainLyrics": "Uploader's unrelated song",
        });
        let right = serde_json::json!({
            "trackName": "Star Song",
            "artistName": "Live",
            "plainLyrics": "Embedded artist's song",
        });
        let base = testutil::spawn(vec![(200, wrong.to_string()), (200, right.to_string())]);
        let bundle = client(&base)
            .fetch_lyrics("id", "Live - Star Song", "Moonlight", 0)
            .await
            .unwrap();
        assert_eq!(bundle.plain.as_deref(), Some("Embedded artist's song"));

        let exact = serde_json::json!({
            "trackName": "Star Song - A Letter",
            "artistName": "Moonlight",
            "plainLyrics": "Lyrics for the title with a dash",
        });
        let base = testutil::spawn(vec![(200, exact.to_string())]);
        let bundle = client(&base)
            .fetch_lyrics("id", "Star Song - A Letter", "Moonlight", 0)
            .await
            .unwrap();
        assert_eq!(
            bundle.plain.as_deref(),
            Some("Lyrics for the title with a dash")
        );
    }

    #[tokio::test]
    async fn fetch_lyrics_keeps_distinct_titles_and_versions_out_of_search_results() {
        for (title, artist) in [
            ("Star Song Again", "Daybreak"),
            ("Star Song (ＴＶ Ｓｉｚｅ)", "Daybreak"),
            ("Star Song (Cover)", "Daybreak"),
            ("Star Song", "Daybreak Collective"),
        ] {
            let search = serde_json::json!([
                {
                    "trackName": title,
                    "artistName": artist,
                    "syncedLyrics": "[00:01.00]Wrong lyrics",
                    "duration": 200,
                },
                {
                    "trackName": "Ｓｔａｒ Ｓｏｎｇ（Ｏｆｆｉｃｉａｌ ＭＶ）",
                    "artistName": "Ｄａｙｂｒｅａｋ feat. Morning",
                    "plainLyrics": "Studio lyrics",
                    "duration": 200,
                },
            ]);
            let base = testutil::spawn(vec![(404, String::new()), (200, search.to_string())]);

            let bundle = client(&base)
                .fetch_lyrics("id", "Star Song", "Daybreak", 200_000)
                .await
                .unwrap();
            assert_eq!(
                bundle.plain.as_deref(),
                Some("Studio lyrics"),
                "{title} / {artist}"
            );
        }
    }

    #[tokio::test]
    async fn search_keeps_subtitles_paired_with_their_original_artist() {
        let hits = serde_json::json!([
            {"trackName":"A Letter", "artistName":"Moonlight", "syncedLyrics":"[00:01.00]Other", "duration":200},
            {"trackName":"Star Song - A Letter", "artistName":"Moonlight", "plainLyrics":"Correct", "duration":200}
        ]);
        let base = testutil::spawn(vec![
            (404, String::new()),
            (404, String::new()),
            (200, hits.to_string()),
            (200, hits.to_string()),
        ]);
        let found = client(&base)
            .fetch_lyrics("id", "Star Song - A Letter", "Moonlight", 200_000)
            .await
            .unwrap();
        assert_eq!(found.plain.as_deref(), Some("Correct"));
    }

    #[test]
    fn instrumental_peace_piece_beats_fuzzy_vocal_search_result() {
        let title = "Peace Piece";
        let artist = "Bill Evans";
        let instrumental = LrclibHit {
            track_name: Some(title.into()),
            artist_name: Some(artist.into()),
            instrumental: Some(true),
            ..hit_with(None, None, Some(401.0))
        };
        let bogus_lrc = (0..75)
            .map(|line| format!("[00:{:02}.00]vocal line", line % 60))
            .collect::<Vec<_>>()
            .join("\n");
        let fuzzy = LrclibHit {
            track_name: Some(title.into()),
            artist_name: Some(artist.into()),
            ..hit_with(Some(&bogus_lrc), None, Some(396.0))
        };
        let hits = [fuzzy, instrumental];
        let best = pick_best_hit_matching(&hits, title, 401, &[(title, artist)], true).unwrap();
        assert!(
            bundle_from_hit("peace", best, "lrclib:search")
                .unwrap()
                .instrumental
        );
    }

    #[test]
    fn sentimental_mood_prefers_full_collaborators_and_rejects_late_lrc() {
        let title = "In a Sentimental Mood (feat. Duke Ellington)";
        let artist = "John Coltrane";
        let hits = [
            LrclibHit {
                track_name: Some("In a Sentimental Mood".into()),
                artist_name: Some(artist.into()),
                ..hit_with(Some("[00:04.00]unrelated vocal"), None, Some(255.0))
            },
            LrclibHit {
                track_name: Some("In a Sentimental Mood".into()),
                artist_name: Some("Duke Ellington & John Coltrane".into()),
                ..hit_with(Some("[05:00.00]late"), Some("late"), Some(255.0))
            },
            LrclibHit {
                track_name: Some("In a Sentimental Mood".into()),
                artist_name: Some("Duke Ellington & John Coltrane".into()),
                instrumental: Some(true),
                ..hit_with(None, None, Some(256.0))
            },
        ];
        let criteria = &[(title, artist)];
        assert!(pick_best_hit_matching(&hits[1..2], title, 255, criteria, true).is_none());
        let best = pick_best_hit_matching(&hits, title, 255, criteria, true).unwrap();
        assert_eq!(best.instrumental, Some(true));
    }

    #[test]
    fn artist_credits_allow_reordered_collaborators_but_not_unrelated_acts() {
        for candidate in [
            "Daybreak feat Morning",
            "Daybreak featuring Morning",
            "Daybreak ft Morning",
            "Daybreak & Morning",
        ] {
            assert!(artist_matches_single("Daybreak", candidate), "{candidate}");
        }
        assert!(artist_matches_single("Daybreak, Morning", "Daybreak"));
        assert!(artist_matches_single(
            "Daybreak, Morning",
            "Morning & Daybreak"
        ));
        assert!(artist_matches_single("夕空 × 朝日", "朝日 / 夕空"));
        assert!(!artist_matches_single("Daybreak", "Daybreak Collective"));
        assert!(!artist_matches_single(
            "Daybreak feat. Morning",
            "Night feat. Morning"
        ));
        assert!(!artist_matches_single(
            "Daybreak, Morning",
            "Daybreak, Night"
        ));
        assert!(!artist_matches_single("AC/DC", "AC"));
    }

    #[test]
    fn version_tags_at_either_end_retain_the_song_identity() {
        for (name, kind) in [
            ("【Cover】星の歌", QUAL_COVER),
            ("[TV Size] 星の歌", QUAL_SHORT),
            ("[Official MV] [Live] Star Song", QUAL_LIVE),
            ("【Instrumental】星の歌", QUAL_INSTRUMENTAL),
            ("Star Song - Live at Tokyo Dome", QUAL_LIVE),
            ("Star Song - Acoustic Session", QUAL_ACOUSTIC),
            ("Star Song - Cover by Alice", QUAL_COVER),
        ] {
            assert_eq!(version_annotation_flags(name), kind, "{name}");
        }
        assert!(title_matches(
            "[Live] Star Song",
            "Star Song - Live at Tokyo Dome"
        ));
        assert_eq!(version_annotation_flags("Artist - Live Forever"), 0);
        assert_eq!(version_annotation_flags("Live and Let Live"), 0);
    }

    #[test]
    fn title_separators_allow_initials_hyphens_and_mixed_scripts() {
        for (title, candidate) in [
            ("U.S.A.", "USA"),
            ("Anti-Hero", "Antihero"),
            ("366日", "366 日"),
        ] {
            assert!(title_matches(title, candidate), "{title}");
            assert!(title_matches(candidate, title), "{candidate}");
        }
        assert!(!title_matches("Star Song", "Star Song Again"));
        assert!(!title_matches("A Part", "Apart"));
    }

    #[tokio::test]
    async fn fetch_lyrics_accepts_equivalent_live_version_labels() {
        let hit = serde_json::json!({
            "trackName": "Star Song - Live",
            "artistName": "Daybreak",
            "plainLyrics": "Live lyrics",
        });
        let base = testutil::spawn(vec![(200, hit.to_string())]);
        let bundle = client(&base)
            .fetch_lyrics("id", "Star Song (Ｌｉｖｅ)", "Daybreak", 200_000)
            .await
            .unwrap();
        assert_eq!(bundle.plain.as_deref(), Some("Live lyrics"));
    }

    #[tokio::test]
    async fn fetch_lyrics_ovh_skips_explicit_lyric_changing_versions() {
        let base = testutil::spawn(vec![(
            200,
            serde_json::json!({ "lyrics": "Studio lyrics" }).to_string(),
        )]);
        let cli = LyricsClient::new(reqwest::Client::new()).with_lyrics_ovh_base_url(base);

        for title in [
            "Star Song (Cover)",
            "星の歌【ＴＶ Ｓｉｚｅ】",
            "星の歌 (Instrumental)",
            "【Cover】星の歌",
            "[TV Size] 星の歌",
            "Star Song - Cover by Alice",
        ] {
            assert!(
                cli.fetch_lyrics_ovh("id", title, "Daybreak")
                    .await
                    .unwrap()
                    .is_none()
            );
        }
        let bundle = cli
            .fetch_lyrics_ovh("id", "Live Forever (Official Video)", "Daybreak")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bundle.plain.as_deref(), Some("Studio lyrics"));
    }

    #[test]
    fn read_bounded_text_and_json_enforce_byte_caps() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut s1, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                let _ = s1.read(&mut buf).await;
                s1.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"lyrics\":\"hi\"}",
                )
                .await
                .unwrap();

                let (mut s2, _) = listener.accept().await.unwrap();
                let _ = s2.read(&mut buf).await;
                s2.write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n10\r\n0123456789abcdef\r\n10\r\n0123456789abcdef\r\n0\r\n\r\n",
                )
                .await
                .unwrap();
            });

            let client = reqwest::Client::new();
            let ok_resp = client.get(format!("http://{addr}/1")).send().await.unwrap();
            let parsed: LyricsOvhResponse = read_bounded_json(ok_resp, 64).await.unwrap();
            assert_eq!(parsed.lyrics.as_deref(), Some("hi"));

            let over_resp = client.get(format!("http://{addr}/2")).send().await.unwrap();
            assert!(read_bounded_text(over_resp, 24).await.is_err());

            server.await.unwrap();
        });
    }

    async fn read_http_head(socket: &mut tokio::net::TcpStream) -> String {
        use tokio::io::AsyncReadExt as _;
        let mut buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 512];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 8192 {
            match socket.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    async fn write_http_reply(socket: &mut tokio::net::TcpStream, status: &str, body: &str) {
        use tokio::io::AsyncWriteExt as _;
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = socket.write_all(resp.as_bytes()).await;
        let _ = socket.shutdown().await;
    }

    #[tokio::test]
    async fn positive_cache_hit_rewrites_track_id_and_skips_http() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&requests);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                server_requests.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_head(&mut socket).await;
                let body = serde_json::json!({
                    "trackName": "夜に駆ける",
                    "artistName": "YOASOBI",
                    "syncedLyrics": "[00:01.000]夜に\n[00:03.500]駆ける\n",
                    "plainLyrics": "夜に\n駆ける\n",
                    "duration": 254.0,
                })
                .to_string();
                write_http_reply(&mut socket, "200 OK", &body).await;
            }
        });

        let cli = client(&format!("http://{addr}"));
        let first = cli
            .fetch_lyrics("track-alpha", "  夜に駆ける  ", " YOASOBI ", 254_100)
            .await
            .unwrap();
        assert_eq!(first.track_id, "track-alpha");
        assert!(first.synced);
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        let cloned = cli.clone();
        let second = cloned
            .fetch_lyrics("track-beta", "夜に駆ける", "yoasobi", 254_900)
            .await
            .unwrap();
        assert_eq!(second.track_id, "track-beta");
        assert_eq!(second.lines.len(), first.lines.len());
        assert_eq!(second.lines[0].text, "夜に");
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        let third = cli
            .fetch_lyrics_opts("track-gamma", "夜に駆ける", "YOASOBI", 254_000, false)
            .await
            .unwrap();
        assert_eq!(third.track_id, "track-gamma");
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        server.abort();
    }

    #[tokio::test]
    async fn graceful_miss_negative_cache_skips_http_within_ttl_and_bounds_capacity() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&requests);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                server_requests.fetch_add(1, Ordering::SeqCst);
                let head = read_http_head(&mut socket).await;
                if head.starts_with("GET /api/get") {
                    write_http_reply(&mut socket, "404 Not Found", "").await;
                } else {
                    write_http_reply(&mut socket, "200 OK", "[]").await;
                }
            }
        });

        let cli = client(&format!("http://{addr}"));
        let miss1 = cli
            .fetch_lyrics("miss-1", "Unlisted Étude", "Unlisted Artist", 180_000)
            .await
            .unwrap();
        assert_eq!(miss1.track_id, "miss-1");
        assert!(!miss1.synced && miss1.plain.is_none() && !miss1.instrumental);
        let first_pass_requests = requests.load(Ordering::SeqCst);
        assert!(first_pass_requests >= 2);

        let miss2 = cli
            .fetch_lyrics("miss-2", " unlisted étude ", " UNLISTED ARTIST ", 180_400)
            .await
            .unwrap();
        assert_eq!(miss2.track_id, "miss-2");
        assert!(!miss2.synced && miss2.plain.is_none() && !miss2.instrumental);
        assert_eq!(requests.load(Ordering::SeqCst), first_pass_requests);

        server.abort();

        let mut cache = LyricsLruCache::new();
        let t0 = Instant::now();
        let pos_key = LyricsCacheKey::new("Found", "Artist", 200, true);
        let neg_key = LyricsCacheKey::new("Miss", "Artist", 200, true);
        let empty_bundle = LyricsBundle {
            track_id: "x".to_string(),
            synced: false,
            instrumental: false,
            source: "lrclib".to_string(),
            lines: Vec::new(),
            plain: None,
        };
        let mut found_bundle = empty_bundle.clone();
        found_bundle.plain = Some("lyrics".to_string());

        cache.insert(
            pos_key.clone(),
            found_bundle.clone(),
            LYRICS_POSITIVE_TTL,
            t0,
        );
        cache.insert(
            neg_key.clone(),
            empty_bundle.clone(),
            LYRICS_NEGATIVE_TTL,
            t0,
        );
        assert!(cache.get(&neg_key, t0 + Duration::from_secs(299)).is_some());
        assert!(cache.get(&neg_key, t0 + LYRICS_NEGATIVE_TTL).is_none());
        assert!(
            cache
                .get(&pos_key, t0 + Duration::from_secs(1_799))
                .is_some()
        );
        assert!(cache.get(&pos_key, t0 + LYRICS_POSITIVE_TTL).is_none());

        for idx in 0..(LYRICS_CACHE_CAPACITY + 8) {
            let key = LyricsCacheKey::new(&format!("song-{idx}"), "artist", 100, true);
            cache.insert(key, found_bundle.clone(), LYRICS_POSITIVE_TTL, t0);
            if idx == 0 {
                let keep = LyricsCacheKey::new("song-0", "artist", 100, true);
                let _ = cache.get(&keep, t0);
            }
            assert!(cache.entries.len() <= LYRICS_CACHE_CAPACITY);
        }
        assert_eq!(cache.entries.len(), LYRICS_CACHE_CAPACITY);
        assert!(
            cache
                .get(&LyricsCacheKey::new("song-1", "artist", 100, true), t0)
                .is_none()
        );
    }

    #[tokio::test]
    async fn broken_200_json_body_is_never_negatively_cached() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let get_requests = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&requests);
        let server_gets = Arc::clone(&get_requests);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let n = server_requests.fetch_add(1, Ordering::SeqCst);
                let head = read_http_head(&mut socket).await;
                if head.starts_with("GET /api/get") {
                    let g = server_gets.fetch_add(1, Ordering::SeqCst);
                    if g == 0 {
                        write_http_reply(&mut socket, "200 OK", "{\"trackName\":\"truncated").await;
                    } else {
                        let body = serde_json::json!({
                            "id": 1,
                            "trackName": "Retry Song",
                            "artistName": "Retry Artist",
                            "duration": 180.0,
                            "plainLyrics": "recovered line"
                        })
                        .to_string();
                        write_http_reply(&mut socket, "200 OK", &body).await;
                    }
                } else if n < 4 {
                    write_http_reply(&mut socket, "200 OK", "[{\"broken").await;
                } else {
                    write_http_reply(&mut socket, "200 OK", "[]").await;
                }
            }
        });

        let cli = client(&format!("http://{addr}"));
        let first = cli
            .fetch_lyrics("trk-1", "Retry Song", "Retry Artist", 180_000)
            .await
            .unwrap();
        assert!(first.plain.is_none());
        let first_pass_reqs = requests.load(Ordering::SeqCst);
        assert!(first_pass_reqs >= 2);

        let second = cli
            .fetch_lyrics("trk-1", "Retry Song", "Retry Artist", 180_000)
            .await
            .unwrap();
        assert_eq!(second.plain.as_deref(), Some("recovered line"));
        assert!(requests.load(Ordering::SeqCst) > first_pass_reqs);

        server.abort();
    }

    #[tokio::test]
    async fn transient_errors_are_never_cached() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let step = Arc::new(AtomicUsize::new(0));
        let server_step = Arc::clone(&step);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let idx = server_step.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_head(&mut socket).await;
                match idx {
                    0 => write_http_reply(&mut socket, "404 Not Found", "").await,
                    1 => drop(socket),
                    2..=4 => write_http_reply(&mut socket, "500 Internal Server Error", "").await,
                    _ => {
                        let body = serde_json::json!({
                            "trackName": "Fragile Song",
                            "artistName": "Daybreak",
                            "plainLyrics": "Recovered lyrics",
                            "duration": 200.0,
                        })
                        .to_string();
                        write_http_reply(&mut socket, "200 OK", &body).await;
                    }
                }
            }
        });

        let cli = client(&format!("http://{addr}"));
        assert!(
            cli.fetch_lyrics("err-1", "Fragile Song", "Daybreak", 200_000)
                .await
                .is_err()
        );

        let degraded = cli
            .fetch_lyrics("err-2", "Fragile Song", "Daybreak", 200_000)
            .await
            .unwrap();
        assert!(degraded.plain.is_none());

        let recovered = cli
            .fetch_lyrics("ok-3", "Fragile Song", "Daybreak", 200_000)
            .await
            .unwrap();
        assert_eq!(recovered.track_id, "ok-3");
        assert_eq!(recovered.plain.as_deref(), Some("Recovered lyrics"));

        server.abort();
    }

    #[tokio::test]
    async fn hedged_cleaned_lookup_fires_after_180ms_when_raw_stalls_and_resolves_fast() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let raw_hits = Arc::new(AtomicUsize::new(0));
        let clean_hits = Arc::new(AtomicUsize::new(0));
        let server_raw = Arc::clone(&raw_hits);
        let server_clean = Arc::clone(&clean_hits);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let raw_counter = Arc::clone(&server_raw);
                let clean_counter = Arc::clone(&server_clean);
                tokio::spawn(async move {
                    let head = read_http_head(&mut socket).await;
                    let first_line = head.lines().next().unwrap_or("");
                    if first_line.contains("Official") || first_line.contains("Topic") {
                        raw_counter.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(2_000)).await;
                        write_http_reply(&mut socket, "404 Not Found", "").await;
                    } else {
                        clean_counter.fetch_add(1, Ordering::SeqCst);
                        let body = serde_json::json!({
                            "trackName": "夜に駆ける",
                            "artistName": "YOASOBI",
                            "syncedLyrics": "[00:01.000]夜に\n[00:03.500]駆ける\n",
                            "duration": 254.0,
                        })
                        .to_string();
                        write_http_reply(&mut socket, "200 OK", &body).await;
                    }
                });
            }
        });

        let cli = client(&format!("http://{addr}"));
        let started = Instant::now();
        let bundle = cli
            .fetch_lyrics(
                "hedge-track",
                "夜に駆ける (Official Music Video)",
                "YOASOBI - Topic",
                254_000,
            )
            .await
            .unwrap();
        let elapsed = started.elapsed();

        assert!(bundle.synced);
        assert_eq!(bundle.track_id, "hedge-track");
        assert_eq!(bundle.lines[0].text, "夜に");
        assert_eq!(raw_hits.load(Ordering::SeqCst), 1);
        assert_eq!(clean_hits.load(Ordering::SeqCst), 1);
        assert!(
            elapsed >= Duration::from_millis(150),
            "cleaned hedge fired too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(1_200),
            "cleaned hedge did not resolve fast while raw stalled: {elapsed:?}"
        );

        server.abort();
    }

    #[test]
    fn single_tag_and_multi_tag_lrc_parsing_remain_identical() {
        let multi_doc = "\
[ar:YOASOBI]
[offset:+150]
[00:10.00][00:30.50]Chorus [live]
[00:15.25]<00:15.25>Word <00:15.75>sync<00:16.00>
[00:20.00] [Literal bracket]
[00:22.00][00:35.00]<00:22.00>Echo <00:22.40>line
[00:40.00]
";
        let single_doc = "\
[ar:YOASOBI]
[offset:+150]
[00:10.00]Chorus [live]
[00:15.25]<00:15.25>Word <00:15.75>sync<00:16.00>
[00:20.00] [Literal bracket]
[00:22.00]<00:22.00>Echo <00:22.40>line
[00:30.50]Chorus [live]
[00:35.00]<00:22.00>Echo <00:22.40>line
[00:40.00]
";
        let multi = parse_lrc(multi_doc);
        let single = parse_lrc(single_doc);
        assert_eq!(multi.len(), single.len());
        for (lhs, rhs) in multi.iter().zip(single.iter()) {
            assert_eq!(lhs.time_ms, rhs.time_ms);
            assert_eq!(lhs.end_ms, rhs.end_ms);
            assert_eq!(lhs.text, rhs.text);
            assert_eq!(lhs.translation, rhs.translation);
            assert_eq!(lhs.words, rhs.words);
            assert_eq!(lhs.vocal_curve_ms, rhs.vocal_curve_ms);
        }
    }
}
