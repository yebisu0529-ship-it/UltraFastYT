//! YouTube `WEB` InnerTube client (the `ryt` cinema axis).
//!
//! Compiled only with the `rustyoutube` feature. Provides WEB search with
//! shorts detection, video details with chapter extraction (description lines
//! and player overlay markers), and a clean RSS channel feed reader.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{json, Value};

use rytm_core::{Chapter, VideoDetails, VideoItem};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::error::Result;
use crate::util::{
    best_thumbnail_url, collect_by_keys, innertube_post, parse_hms_to_ms, runs_text, value_u64,
    walk, DESKTOP_UA, split_locale,
};

const API_BASE: &str = "https://www.youtube.com/youtubei/v1";
const API_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";
const CLIENT_NAME: &str = "WEB";
const CLIENT_VERSION: &str = "2.20250609.01.00";
/// InnerTube numeric client index for WEB.
const CLIENT_INDEX: &str = "1";
/// Auth / header origin for every `WEB` request.
const ORIGIN: &str = "https://www.youtube.com";

/// YouTube `WEB` client.
#[derive(Debug, Clone)]
pub struct YouTubeClient {
    http: reqwest::Client,
    hl: String,
    gl: String,
    /// Live sign-in slot; shared with the other rytm clients when wired
    /// through [`crate::client::InnerTubeClient`].
    auth: SharedAuth,
}

impl YouTubeClient {
    /// Build a client; `locale` may be `en`, `en-US`, ...
    pub fn new(locale: &str) -> Self {
        Self::with_auth(locale, crate::auth::shared_auth())
    }

    /// Build a client wired to a caller-provided live auth slot, so
    /// sign-in / sign-out takes effect immediately across clients sharing it.
    pub fn with_auth(locale: &str, auth: SharedAuth) -> Self {
        let (hl, gl) = split_locale(locale);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(DESKTOP_UA)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http, hl, gl, auth }
    }

    /// Replace the live auth session (sign-in / sign-out).
    pub fn set_auth(&self, session: Option<YouTubeAuthSession>) {
        *self.auth.write() = session;
    }

    /// True while a signed-in session is currently loaded.
    pub fn is_authenticated(&self) -> bool {
        self.auth
            .read()
            .as_ref()
            .is_some_and(YouTubeAuthSession::is_authenticated)
    }

    /// Snapshot of the current session, filtered to authenticated ones.
    fn auth_snapshot(&self) -> Option<YouTubeAuthSession> {
        self.auth
            .read()
            .clone()
            .filter(YouTubeAuthSession::is_authenticated)
    }

    /// The shared auth slot handle (for [`crate::client::InnerTubeClient`]).
    pub(crate) fn auth_handle(&self) -> &SharedAuth {
        &self.auth
    }

    fn context(&self) -> Value {
        json!({
            "client": {
                "clientName": CLIENT_NAME,
                "clientVersion": CLIENT_VERSION,
                "hl": self.hl,
                "gl": self.gl,
                "platform": "DESKTOP",
            }
        })
    }

    fn headers(&self) -> HeaderMap {
        let mut h = HeaderMap::new();
        let _ = h.insert(
            "X-YouTube-Client-Name",
            HeaderValue::from_static(CLIENT_INDEX),
        );
        let _ = h.insert(
            "X-YouTube-Client-Version",
            HeaderValue::from_static(CLIENT_VERSION),
        );
        let _ = h.insert("X-Origin", HeaderValue::from_static(ORIGIN));
        let _ = h.insert("Referer", HeaderValue::from_static("https://www.youtube.com/"));
        h
    }

    async fn post(&self, endpoint: &str, body: Value) -> Result<Value> {
        innertube_post(
            &self.http,
            API_BASE,
            API_KEY,
            &self.headers(),
            endpoint,
            body,
            self.context(),
            self.auth_snapshot().as_ref(),
            ORIGIN,
        )
        .await
    }

    /// Subscriptions feed for the signed-in account
    /// (`browseId: FEsubscriptions`).
    pub async fn subscriptions_feed_authenticated(&self) -> Result<Vec<VideoItem>> {
        let root = self
            .post("browse", json!({ "browseId": "FEsubscriptions" }))
            .await?;
        Ok(parse_authenticated_feed(&root))
    }

    /// The signed-in account's Watch Later playlist (`browseId: VLWL`).
    pub async fn watch_later_authenticated(&self) -> Result<Vec<VideoItem>> {
        let root = self.post("browse", json!({ "browseId": "VLWL" })).await?;
        Ok(parse_authenticated_feed(&root))
    }

    /// WEB search returning videos (and shorts unless `hide_shorts`).
    pub async fn search_videos(&self, query: &str, hide_shorts: bool) -> Result<Vec<VideoItem>> {
        let root = self.post("search", json!({ "query": query })).await?;
        Ok(parse_search_response(&root, hide_shorts))
    }

    /// Video details via `/player` (title, description, chapters) and
    /// `/next` (related videos).
    pub async fn video_details(&self, video_id: &str) -> Result<VideoDetails> {
        let player = self
            .post(
                "player",
                json!({
                    "videoId": video_id.trim(),
                    "contentCheckOk": true,
                    "racyCheckOk": true,
                }),
            )
            .await?;
        let next = self
            .post("next", json!({ "videoId": video_id.trim() }))
            .await?;
        Ok(parse_video_details(&player, &next))
    }

    /// Channel uploads via the public RSS feed — no InnerTube needed, which
    /// makes subscriptions cheap and reliable.
    pub async fn channel_rss_feed(&self, channel_id: &str) -> Result<Vec<VideoItem>> {
        let url = format!(
            "https://www.youtube.com/feeds/videos.xml?channel_id={}",
            urlencoding::encode(channel_id.trim())
        );
        let text = self.http.get(&url).send().await?.error_for_status()?.text().await?;
        Ok(parse_rss_feed(&text))
    }
}

// ---------------------------------------------------------------------------
// Pure response parsing (unit-testable without network)
// ---------------------------------------------------------------------------

/// Parse a WEB search response; `hide_shorts` drops every short.
pub fn parse_search_response(root: &Value, hide_shorts: bool) -> Vec<VideoItem> {
    let mut renderers = Vec::new();
    collect_by_keys(root, &["videoRenderer"], &mut renderers);
    let mut reels = Vec::new();
    collect_by_keys(
        root,
        &["reelItemRenderer", "shortsLockupViewModel"],
        &mut reels,
    );

    let mut out = Vec::new();
    for r in renderers {
        if hide_shorts && video_renderer_is_short(r) {
            continue;
        }
        if let Some(item) = video_item_from_video_renderer(r) {
            out.push(item);
        }
    }
    if !hide_shorts {
        for r in reels {
            if let Some(item) = video_item_from_reel_item(r)
                .or_else(|| video_item_from_shorts_lockup(r))
            {
                out.push(item);
            }
        }
    }
    out
}

/// Video items from an authenticated browse response (subscriptions feed,
/// Watch Later). Accepts every renderer shape those pages use and collapses
/// duplicated ids.
pub fn parse_authenticated_feed(root: &Value) -> Vec<VideoItem> {
    let mut renderers = Vec::new();
    collect_by_keys(root, &["videoRenderer", "gridVideoRenderer"], &mut renderers);
    let mut compact = Vec::new();
    collect_by_keys(
        root,
        &["compactVideoRenderer", "videoWithContextRenderer"],
        &mut compact,
    );

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for r in renderers {
        if let Some(item) = video_item_from_video_renderer(r) {
            if seen.insert(item.id.clone()) {
                out.push(item);
            }
        }
    }
    for c in compact {
        if let Some(item) = video_item_from_compact(c) {
            if seen.insert(item.id.clone()) {
                out.push(item);
            }
        }
    }
    out
}

/// Parse a `/player` + `/next` pair into full video details.
pub fn parse_video_details(player: &Value, next: &Value) -> VideoDetails {
    let id = walk(player, &["videoDetails", "videoId"])
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = walk(player, &["videoDetails", "title"])
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let channel = walk(player, &["videoDetails", "author"])
        .and_then(Value::as_str)
        .unwrap_or("Unknown channel")
        .to_string();
    let channel_id = walk(player, &["videoDetails", "channelId"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let duration_ms = walk(player, &["videoDetails", "lengthSeconds"])
        .and_then(value_u64)
        .unwrap_or(0)
        .saturating_mul(1000);
    let views = walk(player, &["videoDetails", "viewCount"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let published = walk(player, &["microformat", "playerMicroformatRenderer", "publishDate"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let thumbnail_url = walk(player, &["videoDetails", "thumbnail", "thumbnails"])
        .and_then(best_thumbnail_url)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
    let description = walk(player, &["videoDetails", "shortDescription"])
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let category = walk(player, &["microformat", "playerMicroformatRenderer", "category"])
        .and_then(Value::as_str)
        .unwrap_or("");

    // Chapters: player overlay markers win; description chapters fill gaps.
    let markers = chapters_from_player_response(player);
    let from_description = description
        .as_deref()
        .map(chapters_from_description)
        .unwrap_or_default();
    let chapters = merge_chapters(&markers, &from_description);

    // Shorts are effectively always <= 60s; the player page has no other signal.
    let is_short = duration_ms > 0 && duration_ms <= 60_000;

    let mut compact = Vec::new();
    collect_by_keys(
        next,
        &["compactVideoRenderer", "videoWithContextRenderer"],
        &mut compact,
    );
    let related: Vec<VideoItem> = compact.iter().filter_map(|c| video_item_from_compact(c)).collect();

    let video = VideoItem {
        id,
        title,
        channel,
        channel_id,
        channel_avatar: None,
        duration_ms,
        view_count_text: views,
        published_text: published,
        thumbnail_url,
        description,
        is_short,
        chapters,
    };

    VideoDetails {
        video,
        related,
        has_music_counterpart: category == "Music",
    }
}

/// Chapters from description lines like `00:00 Intro` or `1:02:03 Deep dive`.
pub fn chapters_from_description(description: &str) -> Vec<Chapter> {
    let mut raw: Vec<(u64, String)> = Vec::new();
    for line in description.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Only lines *starting* with a clock token are chapters.
        let (tok, rest) = match line.split_once(char::is_whitespace) {
            Some((t, r)) => (t, r.trim()),
            None => (line, ""),
        };
        if !tok.contains(':') {
            continue;
        }
        let Some(ms) = parse_hms_to_ms(tok) else {
            continue;
        };
        let title = clean_chapter_title(rest);
        if title.is_empty() {
            continue;
        }
        raw.push((ms, title));
    }
    raw.sort_by_key(|(ms, _)| *ms);
    raw.dedup_by(|a, b| a.0 == b.0);
    to_chapters(raw)
}

/// Chapters from player overlay markers (`markersMap[].value.chapters`).
pub fn chapters_from_player_response(player: &Value) -> Vec<Chapter> {
    let mut raw: Vec<(u64, String)> = Vec::new();
    let Some(map) = walk(
        player,
        &[
            "playerOverlays",
            "playerOverlayRenderer",
            "decoratedPlayerBarRenderer",
            "decoratedPlayerBarRenderer",
            "playerBar",
            "multiMarkersPlayerBarRenderer",
            "markersMap",
        ],
    )
    .and_then(Value::as_array) else {
        return Vec::new();
    };
    for entry in map {
        let Some(chapters) = walk(entry, &["value", "chapters"]).and_then(Value::as_array) else {
            continue;
        };
        for ch in chapters {
            let title = walk(ch, &["chapterRenderer", "title"]).map(runs_text);
            let ms = walk(ch, &["chapterRenderer", "timeRangeStartMillis"])
                .and_then(value_u64)
                .unwrap_or(0);
            if let Some(t) = title {
                if !t.is_empty() {
                    raw.push((ms, t));
                }
            }
        }
    }
    raw.sort_by_key(|(ms, _)| *ms);
    raw.dedup_by(|a, b| a.0 == b.0);
    to_chapters(raw)
}

/// Parse the public RSS channel feed XML into video items.
pub fn parse_rss_feed(xml: &str) -> Vec<VideoItem> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(found) = xml[pos..].find("<entry>") {
        let start = pos + found;
        let tail = &xml[start..];
        let end = tail
            .find("</entry>")
            .map_or(tail.len(), |e| e + "</entry>".len());
        let block = &tail[..end];
        if let Some(item) = entry_to_video(block) {
            out.push(item);
        }
        pos = start + end;
    }
    out
}

// ---------------------------------------------------------------------------
// Shorts detection
// ---------------------------------------------------------------------------

/// Heuristic shorts detection for a `videoRenderer`.
pub fn video_renderer_is_short(v: &Value) -> bool {
    let title = v.get("title").map(runs_text).unwrap_or_default().to_lowercase();
    if title.contains("#shorts") {
        return true;
    }
    // A videoRenderer without a length text is either a short or a live
    // stream; the LIVE badge disambiguates.
    if v.get("lengthText").is_some() {
        return false;
    }
    !has_live_badge(v)
}

fn has_live_badge(v: &Value) -> bool {
    for key in ["badges", "thumbnailBadges"] {
        let Some(arr) = v.get(key).and_then(Value::as_array) else {
            continue;
        };
        for b in arr {
            if walk(b, &["metadataBadgeRenderer", "style"])
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("LIVE"))
            {
                return true;
            }
            if walk(b, &["thumbnailBadgeRenderer", "icon", "iconType"])
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("LIVE"))
            {
                return true;
            }
            if walk(b, &["metadataBadgeRenderer", "label"])
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("LIVE"))
            {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Item mapping
// ---------------------------------------------------------------------------

fn video_item_from_video_renderer(v: &Value) -> Option<VideoItem> {
    let id = walk(v, &["navigationEndpoint", "watchEndpoint", "videoId"])
        .or_else(|| v.get("videoId"))
        .and_then(Value::as_str)?
        .to_string();
    let title = v.get("title").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let (channel, channel_id) = byline_channel(v);
    let channel_avatar = walk(
        v,
        &[
            "channelThumbnailSupportedRenderers",
            "channelThumbnailWithLinkRenderer",
            "thumbnail",
            "thumbnails",
        ],
    )
    .and_then(best_thumbnail_url)
    .or_else(|| walk(v, &["channelThumbnail", "thumbnails"]).and_then(best_thumbnail_url));
    let duration_ms = v
        .get("lengthText")
        .map(runs_text)
        .and_then(|s| parse_hms_to_ms(s.trim()))
        .unwrap_or(0);
    let view_count_text = v
        .get("viewCountText")
        .map(runs_text)
        .filter(|s| !s.is_empty());
    let published_text = v
        .get("publishedTimeText")
        .map(runs_text)
        .filter(|s| !s.is_empty());
    let thumbnail_url = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
    let description = walk(v, &["detailedMetadataSnippets", "0", "snippetText"])
        .map(runs_text)
        .filter(|s| !s.is_empty());

    Some(VideoItem {
        id,
        title,
        channel,
        channel_id,
        channel_avatar,
        duration_ms,
        view_count_text,
        published_text,
        thumbnail_url,
        description,
        is_short: video_renderer_is_short(v),
        chapters: Vec::new(),
    })
}

fn video_item_from_reel_item(v: &Value) -> Option<VideoItem> {
    let id = v.get("videoId").and_then(Value::as_str)?.to_string();
    let title = v.get("headline").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    Some(VideoItem {
        id,
        title,
        channel: "Unknown channel".to_string(),
        channel_id: None,
        channel_avatar: None,
        duration_ms: 0,
        view_count_text: v
            .get("viewCountText")
            .map(runs_text)
            .filter(|s| !s.is_empty()),
        published_text: None,
        thumbnail_url: best_thumbnail_url(v)
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", v.get("videoId").and_then(Value::as_str).unwrap_or(""))),
        description: None,
        is_short: true,
        chapters: Vec::new(),
    })
}

fn video_item_from_shorts_lockup(v: &Value) -> Option<VideoItem> {
    let id = walk(v, &["onTap", "innertubeCommand", "reelWatchEndpoint", "videoId"])
        .or_else(|| walk(v, &["onTap", "diolynxShortsWatchEndpointRenderer", "videoId"]))
        .and_then(Value::as_str)?
        .to_string();
    let title = walk(v, &["overlayMetadata", "primaryText", "content"])
        .and_then(Value::as_str)?
        .to_string();
    Some(VideoItem {
        id,
        title,
        channel: "Unknown channel".to_string(),
        channel_id: None,
        channel_avatar: None,
        duration_ms: 0,
        view_count_text: walk(v, &["overlayMetadata", "secondaryText", "content"])
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from),
        published_text: None,
        thumbnail_url: walk(v, &["thumbnail", "sources"])
            .and_then(best_thumbnail_url)
            .unwrap_or_default(),
        description: None,
        is_short: true,
        chapters: Vec::new(),
    })
}

/// Map a `compactVideoRenderer` / `videoWithContextRenderer` (related videos).
pub fn video_item_from_compact(v: &Value) -> Option<VideoItem> {
    let id = walk(v, &["navigationEndpoint", "watchEndpoint", "videoId"])
        .or_else(|| v.get("videoId"))
        .and_then(Value::as_str)?
        .to_string();
    let title = v.get("title").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let (channel, channel_id) = byline_channel(v);
    let channel_avatar = walk(v, &["channelThumbnail", "thumbnails"]).and_then(best_thumbnail_url);
    let duration_ms = v
        .get("lengthText")
        .map(runs_text)
        .and_then(|s| parse_hms_to_ms(s.trim()))
        .unwrap_or(0);
    let fallback_thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
    Some(VideoItem {
        id,
        title,
        channel,
        channel_id,
        channel_avatar,
        duration_ms,
        view_count_text: v
            .get("viewCountText")
            .map(runs_text)
            .filter(|s| !s.is_empty()),
        published_text: v
            .get("publishedTimeText")
            .map(runs_text)
            .filter(|s| !s.is_empty()),
        thumbnail_url: best_thumbnail_url(v).unwrap_or(fallback_thumb),
        description: walk(v, &["descriptionSnippet"]).map(runs_text).filter(|s| !s.is_empty()),
        is_short: video_renderer_is_short(v),
        chapters: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Chapter helpers
// ---------------------------------------------------------------------------

fn byline_channel(v: &Value) -> (String, Option<String>) {
    for key in ["ownerText", "longBylineText", "shortBylineText"] {
        if let Some(obj) = v.get(key) {
            let name = runs_text(obj);
            if !name.is_empty() {
                let channel_id = walk(obj, &["runs", "0", "navigationEndpoint", "browseEndpoint", "browseId"])
                    .and_then(Value::as_str)
                    .map(str::to_string);
                return (name, channel_id);
            }
        }
    }
    ("Unknown channel".to_string(), None)
}

fn merge_chapters(preferred: &[Chapter], fallback: &[Chapter]) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = preferred.to_vec();
    for c in fallback {
        if !out.iter().any(|x| x.start_ms == c.start_ms) {
            out.push(c.clone());
        }
    }
    out.sort_by_key(|c| c.start_ms);
    out.dedup_by(|a, b| a.start_ms == b.start_ms);
    for i in 0..out.len() {
        let next_start = out.get(i + 1).and_then(|n| {
            if n.start_ms > out[i].start_ms {
                Some(n.start_ms)
            } else {
                None
            }
        });
        out[i].end_ms = next_start;
    }
    out
}

fn clean_chapter_title(s: &str) -> String {
    s.trim()
        .trim_start_matches(['-', '\u{2013}', '\u{2014}', ':', ' ', '\u{200b}'])
        .trim()
        .to_string()
}

fn to_chapters(raw: Vec<(u64, String)>) -> Vec<Chapter> {
    let starts: Vec<u64> = raw.iter().map(|(m, _)| *m).collect();
    raw.into_iter()
        .enumerate()
        .map(|(i, (ms, title))| Chapter {
            title,
            start_ms: ms,
            end_ms: starts.get(i + 1).copied().filter(|n| *n > ms),
            thumbnail_url: None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// RSS feed helpers
// ---------------------------------------------------------------------------

fn entry_to_video(entry: &str) -> Option<VideoItem> {
    let id = xml_tag_text(entry, "yt:videoId")?;
    let title = xml_tag_text(entry, "title").unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let channel = xml_tag_text(entry, "name").unwrap_or_else(|| "Unknown channel".to_string());
    let channel_id = xml_tag_text(entry, "yt:channelId");
    let published_text = xml_tag_text(entry, "published").and_then(normalise_rfc3339);
    let description = xml_tag_text(entry, "media:description");
    let thumbnail_url = rss_thumbnail(entry)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
    let view_count_text = xml_tag_attr(entry, "media:statistics", "views")
        .map(|v| format!("{v} views"));

    Some(VideoItem {
        id,
        title,
        channel,
        channel_id,
        channel_avatar: None,
        duration_ms: 0,
        view_count_text,
        published_text,
        thumbnail_url,
        description,
        is_short: false,
        chapters: Vec::new(),
    })
}

fn rss_thumbnail(entry: &str) -> Option<String> {
    let mut best: Option<(u64, String)> = None;
    let mut rest = entry;
    while let Some(i) = rest.find("<media:thumbnail") {
        let tail = &rest[i..];
        let Some(gt) = tail.find('>') else { break };
        let tag = &tail[..=gt];
        if let Some(url) = xml_attr_in(tag, "url") {
            let width = xml_attr_in(tag, "width")
                .and_then(|w| w.trim().parse::<u64>().ok())
                .unwrap_or(0);
            if best.as_ref().is_none_or(|(w, _)| width > *w) {
                best = Some((width, url));
            }
        }
        rest = &tail[gt + 1..];
    }
    best.map(|(_, url)| url)
}

fn normalise_rfc3339(raw: String) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .ok()
        .or(Some(raw.trim().to_string()))
}

/// Text content of the first `<tag ...>text</tag>` occurrence.
fn xml_tag_text(hay: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = hay.find(&open)?;
    let after = &hay[start + open.len()..];
    let gt = after.find('>')?;
    if after[..gt].ends_with('/') {
        return None; // self-closing: no text
    }
    let inner = &after[gt + 1..];
    let close = format!("</{tag}>");
    let end = inner.find(&close)?;
    Some(xml_unescape(&inner[..end]))
}

/// Attribute value of the first `<tag attr="...">` occurrence.
fn xml_tag_attr(hay: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = hay.find(&open)?;
    let after = &hay[start + open.len()..];
    let gt = after.find('>')?;
    xml_attr_in(&after[..gt], attr)
}

fn xml_attr_in(tag_text: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let idx = tag_text.find(&needle)?;
    let rest = &tag_text[idx + needle.len()..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let end = rest[1..].find(quote)?;
    Some(xml_unescape(&rest[1..1 + end]))
}

/// Unescape the five XML entities plus numeric character references.
fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let decoded = match tail.find(';').filter(|j| *j <= 10) {
            Some(semi) => {
                let ent = &tail[1..semi];
                match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => {
                        if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                        } else if let Some(dec) = ent.strip_prefix('#') {
                            dec.parse::<u32>().ok().and_then(char::from_u32)
                        } else {
                            None
                        }
                    }
                }
                .map(|c| (semi, c.to_string()))
            }
            None => None,
        };
        match decoded {
            Some((semi, text)) => {
                out.push_str(&text);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_description_chapters() {
        let desc = "Intro talk before the timestamps\n\
                    00:00 Welcome\n\
                    2:30 Setup & tools\n\
                    01:02:03 Deep dive\n\
                    Check 9:45 out mid-sentence\n\
                    1:23 - Outro with - dashes\n";
        let ch = chapters_from_description(desc);
        assert_eq!(ch.len(), 4);
        assert_eq!(ch[0].title, "Welcome");
        assert_eq!(ch[0].start_ms, 0);
        assert_eq!(ch[0].end_ms, Some(83_000));
        assert_eq!(ch[1].title, "Outro with - dashes");
        assert_eq!(ch[1].start_ms, 83_000);
        assert_eq!(ch[2].title, "Setup & tools");
        assert_eq!(ch[2].start_ms, 150_000);
        assert_eq!(ch[3].title, "Deep dive");
        assert_eq!(ch[3].start_ms, 3_723_000);
        assert_eq!(ch[3].end_ms, None);
    }

    #[test]
    fn ignores_non_chapter_lines() {
        let desc = "no timestamp line\n99:99 ends weird but fine\n1.5x not a time\n";
        let ch = chapters_from_description(desc);
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].start_ms, 6_039_000);
        assert!(chapters_from_description("").is_empty());
        assert!(chapters_from_description("nothing here").is_empty());
    }

    #[test]
    fn parses_player_overlay_chapters() {
        let player = json!({
            "playerOverlays": { "playerOverlayRenderer": { "decoratedPlayerBarRenderer": {
                "decoratedPlayerBarRenderer": { "playerBar": { "multiMarkersPlayerBarRenderer": {
                    "markersMap": [
                        { "key": "DESCRIPTION_CHAPTERS", "value": { "chapters": [
                            { "chapterRenderer": { "title": { "simpleText": "Chap A" }, "timeRangeStartMillis": "0" } },
                            { "chapterRenderer": { "title": { "simpleText": "Chap B" }, "timeRangeStartMillis": "90000" } }
                        ] } }
                    ] } } } } } }
        });
        let ch = chapters_from_player_response(&player);
        assert_eq!(ch.len(), 2);
        assert_eq!(ch[0].title, "Chap A");
        assert_eq!(ch[0].end_ms, Some(90_000));
        assert_eq!(ch[1].start_ms, 90_000);
        assert_eq!(ch[1].end_ms, None);
        assert!(chapters_from_player_response(&json!({})).is_empty());
    }

    #[test]
    fn parses_search_videos_and_filters_shorts() {
        let root = json!({
            "contents": { "twoColumnSearchResultsRenderer": { "primaryContents": { "sectionListRenderer": { "contents": [
                { "itemSectionRenderer": { "contents": [
                    { "videoRenderer": {
                        "videoId": "v1111111111",
                        "title": { "runs": [ { "text": "Normal Video" } ] },
                        "ownerText": { "runs": [ { "text": "Channel One",
                            "navigationEndpoint": { "browseEndpoint": { "browseId": "UCchannel11111" } } } ] },
                        "lengthText": { "simpleText": "3:45" },
                        "viewCountText": { "simpleText": "1,234 views" },
                        "publishedTimeText": { "simpleText": "2 days ago" },
                        "thumbnail": { "thumbnails": [ { "url": "https://t", "width": 100 } ] },
                        "detailedMetadataSnippets": [ { "snippetText": { "runs": [ { "text": "About this" } ] } } ]
                    } },
                    { "videoRenderer": {
                        "videoId": "s1111111111",
                        "title": { "runs": [ { "text": "Cool #shorts" } ] },
                        "ownerText": { "runs": [ { "text": "Channel One" } ] },
                        "thumbnail": { "thumbnails": [ { "url": "https://s", "width": 100 } ] }
                    } }
                ] } },
                { "itemSectionRenderer": { "contents": [
                    { "reelShelfRenderer": { "shelfItems": [
                        { "reelItemRenderer": {
                            "videoId": "r1111111111",
                            "headline": { "simpleText": "Reel One" },
                            "viewCountText": { "simpleText": "9 views" },
                            "thumbnail": { "thumbnails": [ { "url": "https://r", "width": 100 } ] }
                        } }
                    ] } }
                ] } }
            ] } } } }
        });

        let all = parse_search_response(&root, false);
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|v| v.id == "r1111111111" && v.is_short));

        let filtered = parse_search_response(&root, true);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "v1111111111");
        assert_eq!(filtered[0].duration_ms, 225_000);
        assert_eq!(filtered[0].channel, "Channel One");
        assert_eq!(filtered[0].channel_id.as_deref(), Some("UCchannel11111"));
        assert_eq!(filtered[0].view_count_text.as_deref(), Some("1,234 views"));
        assert_eq!(filtered[0].published_text.as_deref(), Some("2 days ago"));
        assert!(filtered[0].description.as_deref().is_some_and(|d| d.contains("About")));
        assert!(!filtered[0].is_short);
    }

    #[test]
    fn detects_shorts_variants() {
        let shortish = json!({
            "videoId": "s1111111111",
            "title": { "runs": [ { "text": "no length text" } ] }
        });
        assert!(video_renderer_is_short(&shortish));

        let live = json!({
            "videoId": "l1111111111",
            "title": { "runs": [ { "text": "Live now" } ] },
            "badges": [ { "metadataBadgeRenderer": { "style": "BADGE_STYLE_TYPE_LIVE_NOW" } } ]
        });
        assert!(!video_renderer_is_short(&live));

        let normal = json!({
            "videoId": "n1111111111",
            "title": { "runs": [ { "text": "Normal" } ] },
            "lengthText": { "simpleText": "10:00" }
        });
        assert!(!video_renderer_is_short(&normal));
    }

    #[test]
    fn parses_video_details() {
        let player = json!({
            "videoDetails": {
                "videoId": "v1111111111",
                "title": "Deep Talk",
                "author": "Channel One",
                "channelId": "UCchannel11111",
                "lengthSeconds": "185",
                "viewCount": "123456",
                "shortDescription": "Line one\n0:00 Intro\n1:00 Main",
                "thumbnail": { "thumbnails": [ { "url": "https://hq", "width": 480 } ] }
            },
            "microformat": { "playerMicroformatRenderer": { "category": "Music", "publishDate": "2020-01-02" } },
            "playabilityStatus": { "status": "OK" },
            "playerOverlays": { "playerOverlayRenderer": { "decoratedPlayerBarRenderer": {
                "decoratedPlayerBarRenderer": { "playerBar": { "multiMarkersPlayerBarRenderer": {
                    "markersMap": [
                        { "key": "DESCRIPTION_CHAPTERS", "value": { "chapters": [
                            { "chapterRenderer": { "title": { "simpleText": "Chap A" }, "timeRangeStartMillis": "0" } },
                            { "chapterRenderer": { "title": { "simpleText": "Chap B" }, "timeRangeStartMillis": "90000" } }
                        ] } }
                    ] } } } } } }
        });
        let next = json!({
            "contents": { "twoColumnWatchNextResults": { "secondaryResults": { "secondaryResults": { "results": [
                { "compactVideoRenderer": {
                    "videoId": "v2222222222",
                    "title": { "runs": [ { "text": "Related One" } ] },
                    "longBylineText": { "runs": [ { "text": "Chan" } ] },
                    "lengthText": { "simpleText": "2:00" }
                } }
            ] } } } }
        });

        let details = parse_video_details(&player, &next);
        assert_eq!(details.video.title, "Deep Talk");
        assert_eq!(details.video.duration_ms, 185_000);
        assert_eq!(details.video.view_count_text.as_deref(), Some("123456"));
        assert_eq!(details.video.published_text.as_deref(), Some("2020-01-02"));
        assert!(details.has_music_counterpart);
        // Markers win at duplicate starts; description chapters fill the rest.
        assert_eq!(details.video.chapters.len(), 3);
        assert_eq!(details.video.chapters[0].title, "Chap A");
        assert_eq!(details.video.chapters[1].title, "Main");
        assert_eq!(details.video.chapters[1].start_ms, 60_000);
        assert_eq!(details.video.chapters[2].title, "Chap B");
        assert!(!details.video.is_short);
        assert_eq!(details.related.len(), 1);
        assert_eq!(details.related[0].title, "Related One");
        assert_eq!(details.related[0].duration_ms, 120_000);
    }

    #[test]
    fn parses_rss_feed() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns:media="http://search.yahoo.com/mrss/">
  <entry>
    <yt:videoId>dQw4w9WgXcQ</yt:videoId>
    <yt:channelId>UCuAXFkgcl1RQn6otC_SGg_w</yt:channelId>
    <title>Rick &amp; roll — &quot;Never&quot;</title>
    <published>2009-10-25T06:57:33+00:00</published>
    <author><name>Rick Astley</name></author>
    <media:community>
      <media:thumbnail url="https://i.ytimg.com/vi/dQw4w9WgXcQ/default.jpg" width="120"/>
      <media:thumbnail url="https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg" width="480"/>
      <media:description>Multi-line &#39;description&#39; with &lt;tags&gt;</media:description>
      <media:statistics views="1500000000"/>
    </media:community>
  </entry>
  <entry>
    <yt:videoId>aaaaaaaaaaa</yt:videoId>
    <title>Second clip</title>
    <published>2024-01-01T00:00:00+00:00</published>
    <author><name>Channel Two</name></author>
  </entry>
</feed>"#;
        let items = parse_rss_feed(xml);
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert_eq!(first.id, "dQw4w9WgXcQ");
        assert_eq!(first.title, "Rick & roll — \"Never\"");
        assert_eq!(first.channel, "Rick Astley");
        assert_eq!(first.channel_id.as_deref(), Some("UCuAXFkgcl1RQn6otC_SGg_w"));
        assert_eq!(first.published_text.as_deref(), Some("2009-10-25"));
        assert_eq!(first.thumbnail_url, "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg");
        assert_eq!(first.view_count_text.as_deref(), Some("1500000000 views"));
        assert!(first
            .description
            .as_deref()
            .is_some_and(|d| d.contains("'description'") && d.contains("<tags>")));
        assert_eq!(items[1].title, "Second clip");
        assert_eq!(items[1].channel, "Channel Two");
    }

    #[test]
    fn rss_garbage_is_safe() {
        assert!(parse_rss_feed("").is_empty());
        assert!(parse_rss_feed("<entry><title>no id</title></entry>").is_empty());
        assert!(parse_rss_feed("<entry>unterminated").is_empty());
    }

    #[test]
    fn parses_authenticated_feed_fixture() {
        let root = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "itemSectionRenderer": { "contents": [
                        { "shelfRenderer": { "content": { "gridRenderer": { "items": [
                            { "gridVideoRenderer": {
                                "videoId": "subs1111111",
                                "title": { "runs": [ { "text": "Subscribed Upload" } ] },
                                "ownerText": { "runs": [ { "text": "Channel One",
                                    "navigationEndpoint": { "browseEndpoint": { "browseId": "UCchannel11111" } } } ] },
                                "lengthText": { "simpleText": "8:15" },
                                "publishedTimeText": { "simpleText": "3 hours ago" },
                                "viewCountText": { "simpleText": "12,345 views" },
                                "thumbnail": { "thumbnails": [ { "url": "https://subs", "width": 360 } ] }
                            } }
                        ] } } } }
                    ] } }
                ] } } } } ] } }
        });
        let items = parse_authenticated_feed(&root);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "subs1111111");
        assert_eq!(items[0].title, "Subscribed Upload");
        assert_eq!(items[0].channel, "Channel One");
        assert_eq!(items[0].channel_id.as_deref(), Some("UCchannel11111"));
        assert_eq!(items[0].duration_ms, 495_000);
        assert_eq!(items[0].published_text.as_deref(), Some("3 hours ago"));
        assert!(!items[0].is_short);
    }

    #[test]
    fn authenticated_feed_garbage_is_safe() {
        assert!(parse_authenticated_feed(&json!({})).is_empty());
        assert!(parse_authenticated_feed(&json!(null)).is_empty());
    }
}
