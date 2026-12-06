//! LRCLIB (https://lrclib.net) lyrics client plus a self-contained `.lrc`
//! parser, plus title/artist hygiene helpers for the noisy metadata YouTube
//! and YouTube Music attach to their uploads.
//!
//! The parser accepts the common LRC dialects: `[mm:ss]`, `[mm:ss.xx]`,
//! `[mm:ss.xxx]`, several timestamps on one line, the global
//! `[offset:+/-ms]` tag, metadata tags (`[ar:...]`, ...), CJK/UTF-8 text and
//! enhanced word-level `<mm:ss.xx>` tags (stripped from the displayed text).

use std::time::Duration;

use reqwest::header::USER_AGENT;
use rytm_core::{LyricLine, LyricsBundle};
use serde::Deserialize;

use crate::error::{Result, ServiceError};

const LRCLIB_BASE: &str = "https://lrclib.net";
const LYRICS_OVH_BASE: &str = "https://api.lyrics.ovh";
const USER_AGENT_VALUE: &str = concat!("UltraFastYT/", env!("CARGO_PKG_VERSION"));
const GET_TIMEOUT: Duration = Duration::from_secs(6);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);
const LYRICS_OVH_TIMEOUT: Duration = Duration::from_secs(6);

/// Response payload from `https://api.lyrics.ovh/v1/{artist}/{title}`.
#[derive(Debug, Deserialize)]
struct LyricsOvhResponse {
    #[serde(default)]
    lyrics: Option<String>,
}

/// One LRCLIB hit (used by both `/api/get` and `/api/search`).
#[derive(Debug, Deserialize)]
struct LrclibHit {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    /// Track length in whole seconds; absent on some responses.
    #[serde(default)]
    duration: Option<f64>,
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
            } else if let Some(value) = tag.strip_prefix("offset:") {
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

        let text = strip_word_tags(rest).trim().to_string();
        for stamp in stamps {
            parsed.push(LyricLine {
                time_ms: stamp,
                end_ms: None,
                text: text.clone(),
                translation: None,
            });
        }
    }

    if offset_ms != 0 {
        let earlier = offset_ms > 0;
        let shift = offset_ms.unsigned_abs();
        for entry in &mut parsed {
            entry.time_ms = if earlier {
                entry.time_ms.saturating_sub(shift)
            } else {
                entry.time_ms.saturating_add(shift)
            };
        }
    }

    parsed.sort_by_key(|entry| entry.time_ms);

    for index in 0..parsed.len() {
        if let Some(next) = parsed.get(index + 1) {
            parsed[index].end_ms = Some(next.time_ms);
        }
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
            let digits = fraction.len();
            let value: u64 = fraction.parse().ok()?;
            if digits >= 3 {
                value / 10u64.pow(digits as u32 - 3)
            } else {
                value * 10u64.pow(3 - digits as u32)
            }
        }
        _ => 0,
    };

    Some(minutes * 60_000 + seconds * 1_000 + fraction_ms)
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
const TITLE_CREDIT_MARKERS: [&str; 3] = ["feat.", "ft.", "prod."];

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

/// Split a YouTube-style `"Artist - Song"` or `"Artist 「Song」"` /
/// `"Artist 『Song』"` title into `(artist, song)` for callers whose artist
/// metadata is empty or a generic placeholder. Returns `None` unless both
/// halves are non-empty. Whitespace is collapsed in both halves.
pub fn split_artist_title_from_youtube(title: &str) -> Option<(String, String)> {
    let title = collapse_whitespace(title);

    if let Some((artist, song)) = title.split_once(" - ") {
        let artist = artist.trim();
        let song = song.trim();
        if !artist.is_empty() && !song.is_empty() {
            return Some((artist.to_string(), song.to_string()));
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
    let content = content.trim();
    if content.is_empty() {
        return false;
    }
    let lower = content.to_ascii_lowercase();
    lower.starts_with("official")
        || lower.starts_with("mv")
        || lower.starts_with("lyric")
        || lower.starts_with("feat.")
        || lower.starts_with("ft.")
        || lower.starts_with("prod.")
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
            let preceded_by_space =
                lower[..idx]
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
/// `"Artist - Song"` or `"Artist 「Song」"` titles when `artist` is missing or generic.
fn normalize_metadata_for_lookup(title: &str, artist: &str) -> (String, String) {
    let mut clean_title = clean_track_title(title);
    let mut clean_artist = clean_artist_name(artist);
    if is_generic_artist_name(artist)
        && let Some((split_artist, split_title)) = split_artist_title_from_youtube(title)
    {
        let split_title = clean_track_title(&split_title);
        let split_artist = clean_artist_name(&split_artist);
        if !split_title.is_empty() {
            clean_title = split_title;
        }
        if !split_artist.is_empty() {
            clean_artist = split_artist;
        }
    }
    (clean_title, clean_artist)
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
        [mm, ss] => (
            0u64,
            parse_ascii_digits(mm)?,
            parse_ascii_digits(ss)?,
        ),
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
                _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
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
    let non_note = trimmed
        .trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '♪' | '♫' | '♬' | '♩'));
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

/// HTTP client for LRCLIB: exact `/api/get` lookups (raw metadata first,
/// then cleaned metadata for noisy YouTube titles), `/api/search` fallbacks
/// ranked by duration agreement, and a graceful empty bundle when nothing
/// is found, plus a `lyrics.ovh` plain-lyrics fallback helper.
pub struct LyricsClient {
    http: reqwest::Client,
    base_url: String,
    lyrics_ovh_base_url: String,
}

impl LyricsClient {
    /// Wrap an existing `reqwest::Client` (shared with the rest of the app).
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: LRCLIB_BASE.to_string(),
            lyrics_ovh_base_url: LYRICS_OVH_BASE.to_string(),
        }
    }

    /// Point the client at a different LRCLIB deployment (self-hosting, tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Point the client at a different Lyrics.ovh deployment (tests).
    pub fn with_lyrics_ovh_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.lyrics_ovh_base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Fetch lyrics for a track. "Not found" (404, empty search, hit without
    /// lyrics) never fails: it degrades to an empty, unsynced bundle. Only
    /// transport failures return [`ServiceError`].
    ///
    /// Lookup ladder:
    /// 1. `/api/get` with the raw `(title, artist, duration)`;
    /// 2. `/api/get` again with cleaned metadata ([`clean_track_title`] /
    ///    [`clean_artist_name`], plus a YouTube `"Artist - Song"` split when
    ///    the caller's artist is empty or generic) whenever it differs from
    ///    the raw pair;
    /// 3. `/api/search` with `"{clean_artist} {clean_title}"`, ranked by
    ///    synced-ness and duration agreement;
    /// 4. a final `/api/search` on the cleaned title alone, accepting only
    ///    hits whose duration agrees within ±10s.
    pub async fn fetch_lyrics(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
        duration_ms: u64,
    ) -> Result<LyricsBundle> {
        // 1) Exact lookup with the raw metadata. `duration` is sent in whole
        //    seconds, as the API expects, and omitted when unknown.
        let duration_secs = duration_ms / 1000;
        if let Some(hit) = self.get_lookup(title, artist, duration_secs).await
            && let Some(bundle) = bundle_from_hit(track_id, &hit, "lrclib:get")
        {
            return Ok(bundle);
        }

        // 2) Cleaned retry: YouTube Music / YouTube uploads append noise
        //    ("(Official Music Video)", "- Topic") that breaks exact
        //    matching. When the caller has no artist at all, a YouTube-style
        //    "Artist - Song" split fills the gap first.
        let (clean_title, clean_artist) = normalize_metadata_for_lookup(title, artist);
        if !clean_title.is_empty()
            && (clean_title != title || clean_artist != artist)
            && let Some(hit) = self.get_lookup(&clean_title, &clean_artist, duration_secs).await
            && let Some(bundle) = bundle_from_hit(track_id, &hit, "lrclib:get")
        {
            return Ok(bundle);
        }

        // 3) Search fallback with the cleaned query, ranked so that a
        //    duration-correct synced hit beats a random plain one.
        let query = format!("{clean_artist} {clean_title}").trim().to_string();
        if !query.is_empty() {
            let hits = self.search_hits(&query).await?;
            if let Some(hit) = pick_best_hit(&hits, duration_secs)
                && let Some(bundle) = bundle_from_hit(track_id, hit, "lrclib:search")
            {
                return Ok(bundle);
            }
        }

        // 4) Last resort: the cleaned title alone. Broad enough to match
        //    the wrong song, so only accept hits whose duration agrees
        //    within ±10s (skipped when the query above was already the bare
        //    title).
        if !clean_title.is_empty() && query != clean_title {
            let hits = self.search_hits(&clean_title).await?;
            if let Some(hit) = pick_title_only_hit(&hits, duration_secs)
                && let Some(bundle) = bundle_from_hit(track_id, hit, "lrclib:search")
            {
                return Ok(bundle);
            }
        }

        // 5) Graceful miss: empty unsynced bundle, never an error.
        Ok(LyricsBundle {
            track_id: track_id.to_string(),
            synced: false,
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
        if clean_title.is_empty() || clean_artist.is_empty() {
            return Ok(None);
        }

        let url = format!(
            "{}/v1/{}/{}",
            self.lyrics_ovh_base_url,
            urlencoding::encode(&clean_artist),
            urlencoding::encode(&clean_title)
        );

        match self
            .http
            .get(url)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .timeout(LYRICS_OVH_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match response.json::<LyricsOvhResponse>().await {
                    Ok(payload) => {
                        let plain = payload
                            .lyrics
                            .map(|raw| raw.replace("\r\n", "\n").trim().to_string())
                            .filter(|s| !s.is_empty());
                        Ok(plain.map(|text| LyricsBundle {
                            track_id: track_id.to_string(),
                            synced: false,
                            source: "lyrics.ovh".to_string(),
                            lines: Vec::new(),
                            plain: Some(text),
                        }))
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "lyrics.ovh body was not valid JSON");
                        Ok(None)
                    }
                }
            }
            Ok(response) => {
                tracing::debug!(status = %response.status(), "lyrics.ovh miss");
                Ok(None)
            }
            Err(err) => {
                tracing::warn!(error = %err, "lyrics.ovh transport failure");
                Err(ServiceError::Http(err))
            }
        }
    }

    /// One `/api/get` lookup. Every miss (non-success status, unparsable
    /// body) is logged and reported as `None`; transport failures are
    /// logged, not raised.
    async fn get_lookup(&self, title: &str, artist: &str, duration_secs: u64) -> Option<LrclibHit> {
        let mut params: Vec<(&str, String)> = vec![
            ("track_name", title.to_string()),
            ("artist_name", artist.to_string()),
        ];
        if duration_secs > 0 {
            params.push(("duration", duration_secs.to_string()));
        }

        match self
            .http
            .get(format!("{}/api/get", self.base_url))
            .header(USER_AGENT, USER_AGENT_VALUE)
            .query(&params)
            .timeout(GET_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match response.json::<LrclibHit>().await {
                    Ok(hit) => hit_matches_duration(&hit, duration_secs).then_some(hit),
                    Err(err) => {
                        tracing::debug!(error = %err, "lrclib /api/get body was not a lyrics object");
                        None
                    }
                }
            }
            Ok(response) => {
                tracing::debug!(status = %response.status(), "lrclib /api/get miss");
                None
            }
            Err(err) => {
                tracing::warn!(error = %err, "lrclib /api/get transport failure");
                None
            }
        }
    }

    /// One `/api/search` call. Transport failures return `Err`; every other
    /// miss (non-success status, unparsable body) degrades to an empty hit
    /// list.
    async fn search_hits(&self, query: &str) -> Result<Vec<LrclibHit>> {
        match self
            .http
            .get(format!("{}/api/search", self.base_url))
            .header(USER_AGENT, USER_AGENT_VALUE)
            .query(&[("q", query)])
            .timeout(SEARCH_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                match response.json::<Vec<LrclibHit>>().await {
                    Ok(hits) => Ok(hits),
                    Err(err) => {
                        tracing::debug!(error = %err, "lrclib /api/search body was not a list");
                        Ok(Vec::new())
                    }
                }
            }
            Ok(response) => {
                tracing::debug!(status = %response.status(), "lrclib /api/search miss");
                Ok(Vec::new())
            }
            Err(err) => {
                tracing::warn!(error = %err, "lrclib /api/search transport failure");
                Err(ServiceError::Http(err))
            }
        }
    }
}

/// Turn an LRCLIB hit into a [`LyricsBundle`], preferring synced lyrics and
/// falling back to plain text. `None` when the hit carries no usable lyrics.
fn bundle_from_hit(track_id: &str, hit: &LrclibHit, source: &str) -> Option<LyricsBundle> {
    if let Some(lrc) = hit.synced_lyrics.as_deref() {
        if !lrc.trim().is_empty() {
            let lines = parse_lrc(lrc);
            if !lines.is_empty() {
                return Some(LyricsBundle {
                    track_id: track_id.to_string(),
                    synced: true,
                    source: source.to_string(),
                    lines,
                    plain: hit
                        .plain_lyrics
                        .clone()
                        .filter(|plain| !plain.trim().is_empty()),
                });
            }
        }
    }

    hit.plain_lyrics
        .as_deref()
        .filter(|plain| !plain.trim().is_empty())
        .map(|plain| LyricsBundle {
            track_id: track_id.to_string(),
            synced: false,
            source: source.to_string(),
            lines: Vec::new(),
            plain: Some(plain.to_string()),
        })
}

/// Pick the best hit from a search response, preferring:
/// 1. synced lyrics with a duration within ±6s of the track,
/// 2. synced lyrics within ±15s or with no reported duration,
/// 3. plain lyrics with a duration within ±6s,
/// 4. plain lyrics within ±15s or with no reported duration.
///
/// Without a track duration, any usable synced lyric beats plain text.
fn pick_best_hit(hits: &[LrclibHit], duration_secs: u64) -> Option<&LrclibHit> {
    let mut eligible = hits
        .iter()
        .filter(|hit| hit_matches_duration(hit, duration_secs));
    eligible
        .clone()
        .find(|hit| has_usable_synced(hit) && duration_within(hit, duration_secs, 6.0))
        .or_else(|| eligible.clone().find(|hit| has_usable_synced(hit)))
        .or_else(|| {
            eligible
                .clone()
                .find(|hit| has_usable_plain(hit) && duration_within(hit, duration_secs, 6.0))
        })
        .or_else(|| eligible.find(|hit| has_usable_plain(hit)))
}

fn hit_matches_duration(hit: &LrclibHit, duration_secs: u64) -> bool {
    duration_secs == 0 || hit.duration.is_none() || duration_within(hit, duration_secs, 15.0)
}

/// Pick a hit from a title-only search. Such a query matches too broadly,
/// so a hit is only accepted when its duration agrees with the track within
/// ±10s; without a track duration, fall back to the regular ranking.
fn pick_title_only_hit(hits: &[LrclibHit], duration_secs: u64) -> Option<&LrclibHit> {
    if duration_secs == 0 {
        return pick_best_hit(hits, 0);
    }
    hits.iter()
        .find(|hit| has_usable_synced(hit) && duration_within(hit, duration_secs, 10.0))
        .or_else(|| {
            hits.iter()
                .find(|hit| has_usable_plain(hit) && duration_within(hit, duration_secs, 10.0))
        })
}

/// Whether the hit carries synced lyrics worth using.
fn has_usable_synced(hit: &LrclibHit) -> bool {
    hit.synced_lyrics
        .as_deref()
        .is_some_and(|lrc| !lrc.trim().is_empty())
}

/// Whether the hit carries plain lyrics worth using.
fn has_usable_plain(hit: &LrclibHit) -> bool {
    hit.plain_lyrics
        .as_deref()
        .is_some_and(|plain| !plain.trim().is_empty())
}

/// Whether the hit's reported duration agrees with the track duration
/// within `tolerance_secs`. Always false without a track duration or a
/// reported hit duration.
fn duration_within(hit: &LrclibHit, duration_secs: u64, tolerance_secs: f64) -> bool {
    duration_secs > 0
        && hit
            .duration
            .is_some_and(|secs| (secs - duration_secs as f64).abs() <= tolerance_secs)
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
            synced_lyrics: synced.map(str::to_string),
            plain_lyrics: plain.map(str::to_string),
            duration,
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
        // 4+ digits are sub-millisecond precision: truncate, don't round.
        assert_eq!(parse_time_tag("00:12.0049"), Some(12_004));
        assert_eq!(parse_time_tag("02:03.250"), Some(123_250));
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
        assert_eq!(bundle.plain.as_deref(), Some("夜に\n駆ける\n"));
    }

    #[tokio::test]
    async fn fetch_falls_back_to_search_after_get_duration_mismatch() {
        let mismatched = serde_json::json!({
            "syncedLyrics": "[00:01.000]wrong song",
            "duration": 270.0,
        });
        let matching = serde_json::json!([
            { "plainLyrics": "matched", "duration": 254.0 },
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
            { "syncedLyrics": "[00:05.000]fallback", "plainLyrics": null },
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
        let body = serde_json::json!({ "plainLyrics": "just words", "syncedLyrics": null }).to_string();
        let base = testutil::spawn(vec![(200, body)]);

        let bundle = client(&base).fetch_lyrics("id", "T", "A", 0).await.unwrap();

        assert!(!bundle.synced);
        assert!(bundle.lines.is_empty());
        assert_eq!(bundle.plain.as_deref(), Some("just words"));
        assert_eq!(bundle.source, "lrclib:get");
    }

    #[test]
    fn clean_track_title_strips_youtube_noise() {
        assert_eq!(clean_track_title("夜に駆ける (Official Music Video)"), "夜に駆ける");
        assert_eq!(clean_track_title("アイドル [Official MV]"), "アイドル");
        assert_eq!(clean_track_title("ブリブリ [MV]"), "ブリブリ");
        assert_eq!(clean_track_title("歌に形はないけれど 【公式】"), "歌に形はないけれど");
        assert_eq!(clean_track_title("Silence 【Official Music Video】"), "Silence");
        assert_eq!(clean_track_title("Rocket (OFFICIAL VIDEO)"), "Rocket");
        assert_eq!(clean_track_title("Song (Lyric Video)"), "Song");
        assert_eq!(clean_track_title("Song (Official Audio)"), "Song");
        assert_eq!(clean_track_title("Stacked (Official Video) [MV]"), "Stacked");
    }

    #[test]
    fn clean_track_title_strips_credits_first_take_and_leading_noise() {
        assert_eq!(clean_track_title("Song (feat. Someone)"), "Song");
        assert_eq!(clean_track_title("Song feat. Someone"), "Song");
        assert_eq!(clean_track_title("Song ft. Someone"), "Song");
        assert_eq!(clean_track_title("Song (prod. Beatmaker)"), "Song");
        assert_eq!(clean_track_title("メフィスト / THE FIRST TAKE"), "メフィスト");
        assert_eq!(clean_track_title("song / The First Take (Official Video)"), "song");
        assert_eq!(clean_track_title("【公式】夜に駆ける"), "夜に駆ける");
        assert_eq!(clean_track_title("【公式】夜に駆ける (Official Video)"), "夜に駆ける");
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
            hit_with(Some("[00:01.00]synced"), None, Some(305.0)),
            hit_with(Some("[00:01.00]other"), None, Some(400.0)),
        ];
        let best = pick_best_hit(&hits, 300).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]synced"));

        // Without a track duration, any synced hit still beats plain text.
        let hits = vec![
            hit_with(None, Some("plain"), None),
            hit_with(Some("[00:01.00]synced"), None, None),
        ];
        assert!(pick_best_hit(&hits, 0).unwrap().synced_lyrics.is_some());
    }

    #[test]
    fn search_ranking_falls_back_to_duration_matched_plain() {
        let hits = vec![hit_with(None, Some("plain"), Some(302.0))];
        let best = pick_best_hit(&hits, 300).unwrap();
        assert_eq!(best.plain_lyrics.as_deref(), Some("plain"));

        let hits = vec![
            hit_with(None, Some("plain"), Some(300.0)),
            hit_with(Some("[00:01.00]synced"), None, Some(315.0)),
        ];
        assert!(pick_best_hit(&hits, 300).unwrap().synced_lyrics.is_some());
    }

    #[test]
    fn search_ranking_rejects_duration_mismatches_for_synced_and_plain_hits() {
        let hits = [
            hit_with(Some("[00:01.00]synced"), None, Some(315.1)),
            hit_with(None, Some("plain"), Some(284.9)),
        ];
        assert!(pick_best_hit(&hits, 300).is_none());

        let hits = [
            hit_with(Some("[00:01.00]synced"), None, Some(999.0)),
            hit_with(None, Some("plain"), None),
        ];
        assert_eq!(
            pick_best_hit(&hits, 300).unwrap().plain_lyrics.as_deref(),
            Some("plain")
        );
    }

    #[test]
    fn title_only_hits_must_agree_on_duration() {
        let hits = vec![
            hit_with(None, Some("plain"), Some(999.0)),
            hit_with(Some("[00:01.00]synced"), None, Some(254.0)),
        ];
        let best = pick_title_only_hit(&hits, 254).unwrap();
        assert_eq!(best.synced_lyrics.as_deref(), Some("[00:01.00]synced"));

        // Nothing within ±10s: reject everything, even synced lyrics.
        let hits = vec![hit_with(Some("[00:01.00]synced"), None, Some(999.0))];
        assert!(pick_title_only_hit(&hits, 254).is_none());

        // Unknown track duration: fall back to the regular ranking.
        let hits = vec![hit_with(None, Some("plain"), None)];
        let best = pick_title_only_hit(&hits, 0).unwrap();
        assert_eq!(best.plain_lyrics.as_deref(), Some("plain"));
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
            .fetch_lyrics("id", "夜に駆ける (Official Music Video)", "YOASOBI - Topic", 0)
            .await
            .unwrap();

        assert!(bundle.synced);
        assert_eq!(bundle.source, "lrclib:get");
        assert_eq!(bundle.lines[0].text, "夜に");
    }

    #[tokio::test]
    async fn fetch_search_ranks_duration_matched_synced_first() {
        // Raw and cleaned metadata agree, so there is no second /api/get;
        // the search must rank the ±6s synced hit over the plain one.
        let search = serde_json::json!([
            { "syncedLyrics": null, "plainLyrics": "plain", "duration": 300 },
            { "syncedLyrics": "[00:01.000]synced", "plainLyrics": null, "duration": 201 },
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
        // is within ±10s may be accepted.
        let title_only = serde_json::json!([
            { "plainLyrics": "a cover of the wrong song", "duration": 999 },
            { "syncedLyrics": "[00:02.000]matched", "duration": 254 },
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
        let cleaned = serde_json::json!({ "plainLyrics": "just words", "syncedLyrics": null }).to_string();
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

        let bundle = client(&base).fetch_lyrics("id", "Song", "", 0).await.unwrap();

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
}
