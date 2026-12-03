//! LRCLIB (https://lrclib.net) lyrics client plus a self-contained `.lrc`
//! parser.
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
const USER_AGENT_VALUE: &str = concat!("RustYouTubeMusic/", env!("CARGO_PKG_VERSION"));
const GET_TIMEOUT: Duration = Duration::from_secs(6);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(8);

/// One LRCLIB hit (used by both `/api/get` and `/api/search`).
#[derive(Debug, Deserialize)]
struct LrclibHit {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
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

/// HTTP client for LRCLIB: exact `/api/get` lookup first, `/api/search` as
/// fallback, and a graceful empty bundle when nothing is found.
pub struct LyricsClient {
    http: reqwest::Client,
    base_url: String,
}

impl LyricsClient {
    /// Wrap an existing `reqwest::Client` (shared with the rest of the app).
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: LRCLIB_BASE.to_string(),
        }
    }

    /// Point the client at a different LRCLIB deployment (self-hosting, tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Fetch lyrics for a track. "Not found" (404, empty search, hit without
    /// lyrics) never fails: it degrades to an empty, unsynced bundle. Only
    /// transport failures return [`ServiceError`].
    pub async fn fetch_lyrics(
        &self,
        track_id: &str,
        title: &str,
        artist: &str,
        duration_ms: u64,
    ) -> Result<LyricsBundle> {
        // 1) Exact lookup. `duration` is sent in whole seconds, as the API
        //    expects, and omitted when unknown.
        let mut params: Vec<(&str, String)> = vec![
            ("track_name", title.to_string()),
            ("artist_name", artist.to_string()),
        ];
        let duration_secs = duration_ms / 1000;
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
                    Ok(hit) => {
                        if let Some(bundle) = bundle_from_hit(track_id, &hit, "lrclib:get") {
                            return Ok(bundle);
                        }
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "lrclib /api/get body was not a lyrics object");
                    }
                }
            }
            Ok(response) => {
                tracing::debug!(status = %response.status(), "lrclib /api/get miss");
            }
            Err(err) => {
                tracing::warn!(error = %err, "lrclib /api/get transport failure");
            }
        }

        // 2) Search fallback.
        let query = format!("{artist} {title}");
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
                    Ok(hits) => {
                        let best = hits
                            .iter()
                            .find(|hit| {
                                hit.synced_lyrics
                                    .as_deref()
                                    .is_some_and(|lrc| !lrc.trim().is_empty())
                            })
                            .or_else(|| {
                                hits.iter().find(|hit| {
                                    hit.plain_lyrics
                                        .as_deref()
                                        .is_some_and(|plain| !plain.trim().is_empty())
                                })
                            });
                        if let Some(hit) = best {
                            if let Some(bundle) = bundle_from_hit(track_id, hit, "lrclib:search") {
                                return Ok(bundle);
                            }
                        }
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "lrclib /api/search body was not a list");
                    }
                }
            }
            Ok(response) => {
                tracing::debug!(status = %response.status(), "lrclib /api/search miss");
            }
            Err(err) => {
                tracing::warn!(error = %err, "lrclib /api/search transport failure");
                return Err(ServiceError::Http(err));
            }
        }

        // 3) Graceful miss: empty unsynced bundle, never an error.
        Ok(LyricsBundle {
            track_id: track_id.to_string(),
            synced: false,
            source: "lrclib".to_string(),
            lines: Vec::new(),
            plain: None,
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn client(base: &str) -> LyricsClient {
        LyricsClient::new(reqwest::Client::new()).with_base_url(base.to_string())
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
        let base = testutil::spawn(vec![(404, String::new()), (200, "[]".to_string())]);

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
}
