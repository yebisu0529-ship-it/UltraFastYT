//! YouTube `WEB` InnerTube client (the `ryt` cinema axis).
//!
//! Compiled only with the `rustyoutube` feature. Provides WEB search with
//! shorts detection, video details with chapter extraction (description lines
//! and player overlay markers), and a clean RSS channel feed reader.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use rytm_core::{
    ChannelVideosPage, Chapter, VideoDetails, VideoItem, YouTubeComment, YouTubeHomeData,
    YouTubeSection, filter_shorts,
};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::error::{InnerTubeError, Result};
use crate::resolver::extract_captions_from_player;
use crate::util::{
    best_thumbnail_url, collect_by_keys, innertube_post, parse_hms_to_ms, runs_text, split_locale,
    value_u64, walk,
};

const API_BASE: &str = "https://www.youtube.com/youtubei/v1";
const API_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";
const CLIENT_NAME: &str = "WEB";
const CLIENT_VERSION: &str = "2.20250609.01.00";
/// InnerTube numeric client index for WEB.
const CLIENT_INDEX: &str = "1";
/// Auth / header origin for every `WEB` request.
const ORIGIN: &str = "https://www.youtube.com";
const COMMENTS_TOKEN_CACHE_CAP: usize = 16;
const COMMENTS_TOKEN_CACHE_TTL: Duration = Duration::from_secs(300);

/// YouTube `WEB` client.
#[derive(Debug, Clone)]
pub struct YouTubeClient {
    http: reqwest::Client,
    hl: String,
    gl: String,
    api_base: String,
    /// Live sign-in slot; shared with the other rytm clients when wired
    /// through [`crate::client::InnerTubeClient`].
    auth: SharedAuth,
    comments_tokens: Arc<Mutex<VecDeque<(String, String, Instant)>>>,
}

/// Curated fallback search sections when `FEwhat_to_watch` and `FEtrending`
/// return no items (e.g., signed-out `feedNudgeRenderer` responses).
const HOME_FALLBACK_QUERIES: [(&str, &str); 3] = [
    ("Music Live & 4K", "music live concert 4K"),
    ("Acoustic Sessions", "acoustic session"),
    ("Tech Documentaries", "tech documentary"),
];
const HOME_INITIAL_MIN_ITEMS: usize = 12;

impl YouTubeClient {
    /// Build a client; `locale` may be `en`, `en-US`, ...
    pub fn new(locale: &str) -> Self {
        Self::with_auth(locale, crate::auth::shared_auth(), false)
    }

    /// Build a client wired to a caller-provided live auth slot, so
    /// sign-in / sign-out takes effect immediately across clients sharing it.
    ///
    /// `loopback_only` is for tests, see [`crate::http_client_builder`].
    pub fn with_auth(locale: &str, auth: SharedAuth, loopback_only: bool) -> Self {
        Self::with_http_and_auth(
            locale,
            crate::util::build_innertube_http_client(loopback_only),
            auth,
        )
    }

    pub(crate) fn with_http_and_auth(
        locale: &str,
        http: reqwest::Client,
        auth: SharedAuth,
    ) -> Self {
        let (hl, gl) = split_locale(locale);
        Self {
            http,
            hl,
            gl,
            api_base: API_BASE.to_string(),
            auth,
            comments_tokens: Arc::new(Mutex::new(VecDeque::with_capacity(
                COMMENTS_TOKEN_CACHE_CAP,
            ))),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_string();
        self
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
        let _ = h.insert(
            "Referer",
            HeaderValue::from_static("https://www.youtube.com/"),
        );
        h
    }

    async fn post(&self, endpoint: &str, body: Value) -> Result<Value> {
        innertube_post(
            &self.http,
            &self.api_base,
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

    fn cache_comments_token(&self, video_id: &str, token: String) {
        let id = video_id.trim();
        if id.is_empty() || token.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut cache = self.comments_tokens.lock();
        cache.retain(|(vid, _, ts)| {
            now.saturating_duration_since(*ts) < COMMENTS_TOKEN_CACHE_TTL && vid != id
        });
        if cache.len() >= COMMENTS_TOKEN_CACHE_CAP {
            cache.pop_front();
        }
        cache.push_back((id.to_string(), token, now));
    }

    fn cached_comments_token(&self, video_id: &str) -> Option<String> {
        let now = Instant::now();
        let mut cache = self.comments_tokens.lock();
        cache.retain(|(_, _, ts)| now.saturating_duration_since(*ts) < COMMENTS_TOKEN_CACHE_TTL);
        cache
            .iter()
            .find(|(vid, _, _)| vid == video_id)
            .map(|(_, tok, _)| tok.clone())
    }

    fn evict_comments_token(&self, video_id: &str) {
        self.comments_tokens
            .lock()
            .retain(|(vid, _, _)| vid != video_id);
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

    /// YouTube Home feed (`FEwhat_to_watch`) with `FEtrending` and curated
    /// search fallbacks when signed out, respecting `hide_shorts`.
    ///
    /// Returns immediately in one round trip when the initial browse response
    /// already yields at least 12 items (preserving its continuation token),
    /// and only fetches up to three continuation pages when first-page
    /// filtering leaves `1..12` items.
    pub async fn home_feed(&self, hide_shorts: bool) -> Result<YouTubeHomeData> {
        let root = self
            .post("browse", json!({ "browseId": "FEwhat_to_watch" }))
            .await?;
        let mut home = parse_home_feed(&root, hide_shorts);
        let mut total_items: usize = home.sections.iter().map(|s| s.items.len()).sum();

        if total_items >= HOME_INITIAL_MIN_ITEMS {
            home.continuation = extract_continuation_token(&root);
            return Ok(home);
        }

        if total_items > 0 {
            let mut seen_ids: HashSet<String> = home
                .sections
                .iter()
                .flat_map(|s| s.items.iter().map(|i| i.id.clone()))
                .collect();
            let mut next_token = extract_continuation_token(&root);
            let mut remaining_token = next_token.clone();
            for _ in 0..3 {
                if total_items >= HOME_INITIAL_MIN_ITEMS {
                    break;
                }
                let Some(token) = next_token else {
                    remaining_token = None;
                    break;
                };
                match self.home_feed_continuation(&token, hide_shorts).await {
                    Ok((items, next)) => {
                        let fresh: Vec<VideoItem> = items
                            .into_iter()
                            .filter(|i| seen_ids.insert(i.id.clone()))
                            .collect();
                        if !fresh.is_empty() {
                            total_items += fresh.len();
                            let pos = match home.sections.iter().position(|s| s.title == "Home") {
                                Some(pos) => pos,
                                None => {
                                    home.sections.insert(
                                        0,
                                        YouTubeSection {
                                            title: "Home".to_string(),
                                            items: Vec::new(),
                                        },
                                    );
                                    0
                                }
                            };
                            home.sections[pos].items.extend(fresh);
                        }
                        remaining_token = next.clone();
                        next_token = next;
                    }
                    Err(_) => {
                        remaining_token = None;
                        break;
                    }
                }
            }
            home.continuation = remaining_token;
            return Ok(home);
        }

        if let Ok(trending_root) = self
            .post("browse", json!({ "browseId": "FEtrending" }))
            .await
        {
            let trending = parse_home_feed(&trending_root, hide_shorts);
            if trending.sections.iter().any(|s| !s.items.is_empty()) {
                return Ok(trending);
            }
        }

        let mut sections = Vec::new();
        let mut last_err = None;
        let queries = HOME_FALLBACK_QUERIES;
        let [live, acoustic, tech] =
            queries.map(|(_, query)| self.search_videos(query, hide_shorts));
        let (live, acoustic, tech) = tokio::join!(live, acoustic, tech);
        for ((section_title, _), result) in queries.into_iter().zip([live, acoustic, tech]) {
            match result {
                Ok(items) => {
                    let mut filtered = filter_shorts(items, hide_shorts);
                    filtered.truncate(20);
                    if !filtered.is_empty() {
                        sections.push(YouTubeSection {
                            title: section_title.to_string(),
                            items: filtered,
                        });
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if sections.is_empty() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(YouTubeHomeData {
            sections,
            continuation: None,
        })
    }

    /// One extra Home page for a `FEwhat_to_watch` continuation token.
    /// Returns that page's deduplicated items plus the next token, if any.
    pub async fn home_feed_continuation(
        &self,
        token: &str,
        hide_shorts: bool,
    ) -> Result<(Vec<VideoItem>, Option<String>)> {
        let root = self
            .post("browse", json!({ "continuation": token }))
            .await?;
        let mut seen_ids = HashSet::new();
        let items = parse_home_continuation(&root, hide_shorts, &mut seen_ids);
        let next = extract_continuation_token(&root);
        Ok((items, next))
    }

    /// WEB search returning videos (and shorts unless `hide_shorts`).
    pub async fn search_videos(&self, query: &str, hide_shorts: bool) -> Result<Vec<VideoItem>> {
        let root = self.post("search", json!({ "query": query })).await?;
        Ok(parse_search_response(&root, hide_shorts))
    }

    async fn player_response(&self, video_id: &str) -> Result<Value> {
        self.post(
            "player",
            json!({
                "videoId": video_id.trim(),
                "contentCheckOk": true,
                "racyCheckOk": true,
            }),
        )
        .await
    }

    /// Starting playback from a link does not require the recommendations feed.
    pub async fn video_header(&self, video_id: &str) -> Result<VideoDetails> {
        let player = self.player_response(video_id).await?;
        Ok(parse_video_details(&player, &Value::Null))
    }

    pub async fn video_details(&self, video_id: &str) -> Result<VideoDetails> {
        let id = video_id.trim();
        let (player, next) = tokio::join!(
            self.player_response(id),
            self.post("next", json!({ "videoId": id })),
        );
        let player = player?;
        let next = next.unwrap_or_default();
        if let Some(token) = extract_comments_continuation(&next) {
            self.cache_comments_token(id, token);
        }
        Ok(parse_video_details(&player, &next))
    }

    /// Channel uploads via the public RSS feed — no InnerTube needed, which
    /// makes subscriptions cheap and reliable.
    pub async fn channel_rss_feed(&self, channel_id: &str) -> Result<Vec<VideoItem>> {
        let url = format!(
            "https://www.youtube.com/feeds/videos.xml?channel_id={}",
            urlencoding::encode(channel_id.trim())
        );
        let text = self
            .http
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        Ok(parse_rss_feed(&text))
    }

    /// Channel Videos tab via InnerTube `browse` (`params: EgZ2aWRlb3PyBgQKAjoA`),
    /// falling back to the public RSS feed if `browse` fails or yields 0 items.
    pub async fn channel_videos(
        &self,
        channel_id: &str,
        hide_shorts: bool,
    ) -> Result<ChannelVideosPage> {
        let cid = channel_id.trim();
        if cid.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty channel id".into()));
        }
        let browse_res = self
            .post(
                "browse",
                json!({
                    "browseId": cid,
                    "params": "EgZ2aWRlb3PyBgQKAjoA",
                }),
            )
            .await;

        let mut page = match &browse_res {
            Ok(root) => parse_channel_videos(root, cid, hide_shorts),
            Err(_) => ChannelVideosPage {
                channel_id: cid.to_string(),
                channel_name: String::new(),
                items: Vec::new(),
            },
        };
        if !page.items.is_empty() {
            return Ok(page);
        }

        match self.channel_rss_feed(cid).await {
            Ok(rss_items) => {
                let items = filter_shorts(rss_items, hide_shorts);
                if page.channel_name.is_empty() || page.channel_name == "Unknown channel" {
                    if let Some(first) = items.first() {
                        if !first.channel.is_empty() && first.channel != "Unknown channel" {
                            page.channel_name = first.channel.clone();
                        }
                    }
                }
                if page.channel_name.is_empty() {
                    page.channel_name = "Unknown channel".to_string();
                }
                page.items = items;
                Ok(page)
            }
            Err(rss_err) => match browse_res {
                Ok(_) => {
                    if page.channel_name.is_empty() {
                        page.channel_name = "Unknown channel".to_string();
                    }
                    Ok(page)
                }
                Err(_) => Err(rss_err),
            },
        }
    }

    /// Top-level video comments fetched via `/next` continuation token from
    /// `engagement-panel-comments-section` and parsed from `commentEntityPayload`.
    pub async fn video_comments(
        &self,
        video_id: &str,
        limit: usize,
    ) -> Result<Vec<YouTubeComment>> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        if let Some(cached_token) = self.cached_comments_token(id) {
            match self
                .post("next", json!({ "continuation": cached_token }))
                .await
            {
                Ok(comments_root) => return Ok(parse_video_comments(&comments_root, limit)),
                Err(_) => {
                    self.evict_comments_token(id);
                }
            }
        }
        let next = self.post("next", json!({ "videoId": id })).await?;
        let Some(token) = extract_comments_continuation(&next) else {
            return Ok(Vec::new());
        };
        let comments_root = self.post("next", json!({ "continuation": &token })).await?;
        self.cache_comments_token(id, token);
        Ok(parse_video_comments(&comments_root, limit))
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
            if let Some(item) =
                video_item_from_reel_item(r).or_else(|| video_item_from_shorts_lockup(r))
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
    collect_by_keys(
        root,
        &["videoRenderer", "gridVideoRenderer"],
        &mut renderers,
    );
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

/// Parse a YouTube browse response (`FEwhat_to_watch` / `FEtrending`) into
/// titled sections, filtering Shorts when `hide_shorts` is enabled.
pub fn parse_home_feed(root: &Value, hide_shorts: bool) -> YouTubeHomeData {
    let mut sections: Vec<YouTubeSection> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    // 1. `richGridRenderer` (standard `FEwhat_to_watch` layout)
    let mut rich_grids = Vec::new();
    collect_by_keys(root, &["richGridRenderer"], &mut rich_grids);
    let mut top_level_items = Vec::new();
    for grid in rich_grids {
        let Some(contents) = grid.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(rich_item) = entry.get("richItemRenderer") {
                if let Some(content) = rich_item.get("content") {
                    if let Some(item) = extract_home_video_item(content) {
                        if seen_ids.insert(item.id.clone()) {
                            top_level_items.push(item);
                        }
                    }
                }
                continue;
            }
            if let Some(section_content) = walk(entry, &["richSectionRenderer", "content"]) {
                if section_content.get("feedNudgeRenderer").is_some() {
                    continue;
                }
                if let Some(reel_shelf) = section_content.get("reelShelfRenderer") {
                    if !hide_shorts {
                        let items = collect_home_items_in(reel_shelf, hide_shorts, &mut seen_ids);
                        if !items.is_empty() {
                            sections.push(YouTubeSection {
                                title: "Shorts".to_string(),
                                items,
                            });
                        }
                    }
                    continue;
                }
                if let Some(rich_shelf) = section_content.get("richShelfRenderer") {
                    let title = rich_shelf
                        .get("title")
                        .map(runs_text)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Featured".to_string());
                    let is_shorts_shelf = rich_shelf
                        .get("isShorts")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                        || title.eq_ignore_ascii_case("Shorts");
                    if hide_shorts && is_shorts_shelf {
                        continue;
                    }
                    let items = collect_home_items_in(rich_shelf, hide_shorts, &mut seen_ids);
                    if !items.is_empty() {
                        sections.push(YouTubeSection { title, items });
                    }
                }
            }
        }
    }
    let top_level_items = filter_shorts(top_level_items, hide_shorts);
    if !top_level_items.is_empty() {
        sections.insert(
            0,
            YouTubeSection {
                title: "Home".to_string(),
                items: top_level_items,
            },
        );
    }

    // 2. `shelfRenderer` (used by `FEtrending` and shelf-based browse views)
    let mut shelves = Vec::new();
    collect_by_keys(root, &["shelfRenderer"], &mut shelves);
    for shelf in shelves {
        let title = shelf
            .get("title")
            .map(runs_text)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Trending".to_string());
        if hide_shorts && title.eq_ignore_ascii_case("Shorts") {
            continue;
        }
        let items = collect_home_items_in(shelf, hide_shorts, &mut seen_ids);
        if !items.is_empty() {
            sections.push(YouTubeSection { title, items });
        }
    }

    // 3. Fallback sweep for `videoRenderer` / `gridVideoRenderer` / `richItemRenderer`
    //    outside `richGridRenderer` / `shelfRenderer`.
    if sections.is_empty() {
        let items = collect_home_items_in(root, hide_shorts, &mut seen_ids);
        if !items.is_empty() {
            sections.push(YouTubeSection {
                title: "Home".to_string(),
                items,
            });
        }
    }

    YouTubeHomeData {
        sections,
        continuation: extract_continuation_token(root),
    }
}

/// Continuation token for the next Home page: prefers
/// `continuationItemRenderer.continuationEndpoint.continuationCommand.token`
/// and also accepts a direct `continuationItemRenderer.continuationCommand.token`.
/// The Home grid's own token sits at the end of its contents, so the last
/// marker in document order wins.
pub fn extract_continuation_token(root: &Value) -> Option<String> {
    let mut markers = Vec::new();
    collect_by_keys(root, &["continuationItemRenderer"], &mut markers);
    markers.iter().rev().find_map(|marker| {
        walk(
            marker,
            &["continuationEndpoint", "continuationCommand", "token"],
        )
        .or_else(|| walk(marker, &["continuationCommand", "token"]))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
    })
}

/// Items from one Home continuation response
/// (`onResponseReceivedActions[].appendContinuationItemsAction.continuationItems`),
/// deduplicated against `seen_ids` and filtered for Shorts when
/// `hide_shorts` is enabled.
pub fn parse_home_continuation(
    root: &Value,
    hide_shorts: bool,
    seen_ids: &mut HashSet<String>,
) -> Vec<VideoItem> {
    let mut actions = Vec::new();
    collect_by_keys(root, &["appendContinuationItemsAction"], &mut actions);
    let mut items = Vec::new();
    for action in actions {
        let Some(entries) = action.get("continuationItems").and_then(Value::as_array) else {
            continue;
        };
        for entry in entries {
            let target = entry
                .get("richItemRenderer")
                .and_then(|r| r.get("content"))
                .unwrap_or(entry);
            if let Some(item) = extract_home_video_item(target) {
                if seen_ids.insert(item.id.clone()) {
                    items.push(item);
                }
            }
        }
    }
    filter_shorts(items, hide_shorts)
}

fn collect_home_items_in(
    node: &Value,
    hide_shorts: bool,
    seen_ids: &mut HashSet<String>,
) -> Vec<VideoItem> {
    let mut candidates = Vec::new();
    collect_by_keys(
        node,
        &[
            "richItemRenderer",
            "videoRenderer",
            "gridVideoRenderer",
            "lockupViewModel",
            "compactVideoRenderer",
            "reelItemRenderer",
            "shortsLockupViewModel",
        ],
        &mut candidates,
    );
    let mut items = Vec::new();
    for cand in candidates {
        let target = cand.get("content").unwrap_or(cand);
        if let Some(item) = extract_home_video_item(target) {
            if seen_ids.insert(item.id.clone()) {
                items.push(item);
            }
        }
    }
    filter_shorts(items, hide_shorts)
}

fn extract_home_video_item(node: &Value) -> Option<VideoItem> {
    if let Some(inner) = node
        .get("videoRenderer")
        .or_else(|| node.get("gridVideoRenderer"))
    {
        return video_item_from_video_renderer(inner);
    }
    if let Some(inner) = node.get("lockupViewModel") {
        return video_item_from_lockup(inner);
    }
    if let Some(inner) = node.get("reelItemRenderer") {
        return video_item_from_reel_item(inner);
    }
    if let Some(inner) = node.get("shortsLockupViewModel") {
        return video_item_from_shorts_lockup(inner);
    }
    video_item_from_video_renderer(node)
        .or_else(|| video_item_from_lockup(node))
        .or_else(|| video_item_from_compact(node))
        .or_else(|| video_item_from_reel_item(node))
        .or_else(|| video_item_from_shorts_lockup(node))
}

/// Parse a Channel Videos `browse` response (`richItemRenderer` / `lockupViewModel` /
/// `videoRenderer` / `gridVideoRenderer`), enforcing `hide_shorts`.
pub fn parse_channel_videos(
    root: &Value,
    channel_id: &str,
    hide_shorts: bool,
) -> ChannelVideosPage {
    let mut seen_ids = HashSet::new();
    let mut items = collect_home_items_in(root, hide_shorts, &mut seen_ids);

    let channel_name = non_empty_text(walk(
        root,
        &["metadata", "channelMetadataRenderer", "title"],
    ))
    .or_else(|| non_empty_text(walk(root, &["header", "c4TabbedHeaderRenderer", "title"])))
    .or_else(|| {
        non_empty_text(walk(
            root,
            &[
                "header",
                "pageHeaderRenderer",
                "content",
                "pageHeaderViewModel",
                "title",
                "dynamicTextViewModel",
                "text",
            ],
        ))
    })
    .or_else(|| non_empty_text(walk(root, &["header", "pageHeaderRenderer", "pageTitle"])))
    .or_else(|| {
        items
            .first()
            .map(|v| v.channel.clone())
            .filter(|c| !c.is_empty() && c != "Unknown channel")
    })
    .unwrap_or_else(|| "Unknown channel".to_string());

    for item in &mut items {
        if item.channel.is_empty() || item.channel == "Unknown channel" {
            item.channel = channel_name.clone();
        }
        if item.channel_id.is_none() {
            item.channel_id = Some(channel_id.to_string());
        }
    }

    ChannelVideosPage {
        channel_id: channel_id.to_string(),
        channel_name,
        items,
    }
}

/// Extract the comments continuation token from a `/next` response's
/// `engagement-panel-comments-section`.
pub fn extract_comments_continuation(next: &Value) -> Option<String> {
    let mut panels = Vec::new();
    collect_by_keys(next, &["engagementPanelSectionListRenderer"], &mut panels);
    for panel in panels {
        if panel.get("panelIdentifier").and_then(Value::as_str)
            == Some("engagement-panel-comments-section")
        {
            let mut cmds = Vec::new();
            collect_by_keys(panel, &["continuationCommand"], &mut cmds);
            if let Some(tok) = cmds
                .into_iter()
                .filter_map(|c| c.get("token").and_then(Value::as_str))
                .map(str::trim)
                .find(|s| !s.is_empty())
            {
                return Some(tok.to_string());
            }
        }
    }

    let mut sections = Vec::new();
    collect_by_keys(next, &["itemSectionRenderer"], &mut sections);
    for sec in sections {
        if sec.get("sectionIdentifier").and_then(Value::as_str) == Some("comment-item-section") {
            let mut cmds = Vec::new();
            collect_by_keys(sec, &["continuationCommand"], &mut cmds);
            if let Some(tok) = cmds
                .into_iter()
                .filter_map(|c| c.get("token").and_then(Value::as_str))
                .map(str::trim)
                .find(|s| !s.is_empty())
            {
                return Some(tok.to_string());
            }
        }
    }
    None
}

/// Parse top-level comments from a `/next` comments continuation response,
/// supporting both `frameworkUpdates.entityBatchUpdate.mutations[*].payload.commentEntityPayload`
/// and legacy `commentRenderer`.
pub fn parse_video_comments(root: &Value, limit: usize) -> Vec<YouTubeComment> {
    if limit == 0 {
        return Vec::new();
    }

    let mut by_key: HashMap<String, &Value> = HashMap::new();
    let mut ordered_payloads: Vec<&Value> = Vec::new();
    if let Some(mutations) = walk(
        root,
        &["frameworkUpdates", "entityBatchUpdate", "mutations"],
    )
    .and_then(Value::as_array)
    {
        for m in mutations {
            if let Some(payload) = walk(m, &["payload", "commentEntityPayload"]) {
                ordered_payloads.push(payload);
                if let Some(k) = payload.get("key").and_then(Value::as_str) {
                    by_key.insert(k.to_string(), payload);
                }
                if let Some(cid) =
                    walk(payload, &["properties", "commentId"]).and_then(Value::as_str)
                {
                    by_key.insert(cid.to_string(), payload);
                }
            }
        }
    }
    if ordered_payloads.is_empty() {
        collect_by_keys(root, &["commentEntityPayload"], &mut ordered_payloads);
        for payload in &ordered_payloads {
            if let Some(k) = payload.get("key").and_then(Value::as_str) {
                by_key.insert(k.to_string(), payload);
            }
            if let Some(cid) = walk(payload, &["properties", "commentId"]).and_then(Value::as_str) {
                by_key.insert(cid.to_string(), payload);
            }
        }
    }

    let mut threads = Vec::new();
    collect_by_keys(root, &["commentThreadRenderer"], &mut threads);

    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();

    for thread in threads {
        if out.len() >= limit {
            break;
        }
        if let Some(cvm) = walk(thread, &["commentViewModel", "commentViewModel"]) {
            let key = cvm.get("commentKey").and_then(Value::as_str);
            let cid = cvm.get("commentId").and_then(Value::as_str);
            if let Some(payload) = key
                .and_then(|k| by_key.get(k).copied())
                .or_else(|| cid.and_then(|id| by_key.get(id).copied()))
            {
                if let Some(comment) = comment_from_entity_payload(payload) {
                    if seen_ids.insert(comment.id.clone()) {
                        out.push(comment);
                    }
                    continue;
                }
            }
        }
        if let Some(legacy) = walk(thread, &["comment", "commentRenderer"]) {
            if let Some(comment) = comment_from_legacy_renderer(legacy) {
                if seen_ids.insert(comment.id.clone()) {
                    out.push(comment);
                }
            }
        }
    }

    if out.is_empty() {
        for payload in ordered_payloads {
            if out.len() >= limit {
                break;
            }
            if let Some(comment) = comment_from_entity_payload(payload) {
                if seen_ids.insert(comment.id.clone()) {
                    out.push(comment);
                }
            }
        }
    }

    out
}

fn comment_from_entity_payload(p: &Value) -> Option<YouTubeComment> {
    let props = p.get("properties")?;
    let id = props
        .get("commentId")
        .and_then(Value::as_str)
        .or_else(|| p.get("key").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let text = non_empty_text(props.get("content"))?;
    let published_text = props
        .get("publishedTime")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let author_obj = p.get("author");
    let author = author_obj
        .and_then(|a| a.get("displayName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown")
        .to_string();
    let author_channel_id = author_obj
        .and_then(|a| a.get("channelId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let avatar_url = author_obj
        .and_then(|a| a.get("avatarThumbnailUrl"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let is_creator = author_obj
        .and_then(|a| a.get("isCreator"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_verified = author_obj
        .and_then(|a| a.get("isVerified").and_then(Value::as_bool))
        .unwrap_or(false)
        || author_obj
            .and_then(|a| a.get("isArtist").and_then(Value::as_bool))
            .unwrap_or(false);

    let toolbar = p.get("toolbar");
    let like_count_text = toolbar
        .and_then(|t| {
            t.get("likeCountNotliked")
                .or_else(|| t.get("likeCountLiked"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let reply_count_text = toolbar
        .and_then(|t| t.get("replyCount"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0")
        .map(String::from);

    Some(YouTubeComment {
        id,
        author,
        author_channel_id,
        avatar_url,
        text,
        like_count_text,
        published_text,
        reply_count_text,
        is_creator,
        is_verified,
    })
}

fn comment_from_legacy_renderer(c: &Value) -> Option<YouTubeComment> {
    let id = c
        .get("commentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let text = non_empty_text(c.get("contentText"))?;
    let author = non_empty_text(c.get("authorText")).unwrap_or_else(|| "Unknown".to_string());
    let author_channel_id = walk(c, &["authorEndpoint", "browseEndpoint", "browseId"])
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let avatar_url = walk(c, &["authorThumbnail", "thumbnails"]).and_then(best_thumbnail_url);
    let like_count_text = non_empty_text(c.get("voteCount")).unwrap_or_default();
    let published_text = non_empty_text(c.get("publishedTimeText")).unwrap_or_default();
    let reply_count_text = c
        .get("replyCount")
        .and_then(value_u64)
        .filter(|&n| n > 0)
        .map(|n| n.to_string());
    let is_creator = c
        .get("authorIsChannelOwner")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_verified = c
        .get("authorBadges")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());

    Some(YouTubeComment {
        id,
        author,
        author_channel_id,
        avatar_url,
        text,
        like_count_text,
        published_text,
        reply_count_text,
        is_creator,
        is_verified,
    })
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
    let player_views = walk(player, &["videoDetails", "viewCount"])
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let published = walk(
        player,
        &["microformat", "playerMicroformatRenderer", "publishDate"],
    )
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
    let category = walk(
        player,
        &["microformat", "playerMicroformatRenderer", "category"],
    )
    .and_then(Value::as_str)
    .unwrap_or("");
    let captions = extract_captions_from_player(player);

    let (primary_views, like_count_text, primary_is_live) = extract_primary_info(next);
    let (desc_header_views, desc_like_text, desc_avatar) = extract_description_header_info(next);
    let (channel_avatar_owner, subscriber_count_text) = extract_owner_info(next);

    let views = primary_views.or(desc_header_views).or(player_views);
    let like_count_text = like_count_text.or(desc_like_text);
    let channel_avatar = channel_avatar_owner.or(desc_avatar);

    let is_live = walk(player, &["videoDetails", "isLive"])
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || walk(
            player,
            &[
                "microformat",
                "playerMicroformatRenderer",
                "liveBroadcastDetails",
                "isLiveNow",
            ],
        )
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || primary_is_live;

    // Chapters: player overlay markers win; description chapters fill gaps.
    let markers = chapters_from_player_response(player);
    let from_description = description
        .as_deref()
        .map(chapters_from_description)
        .unwrap_or_default();
    let chapters = merge_chapters(&markers, &from_description);

    // Shorts are effectively always <= 60s; the player page has no other signal.
    let is_short = duration_ms > 0 && duration_ms <= 60_000;

    let related_root = walk(
        next,
        &["contents", "twoColumnWatchNextResults", "secondaryResults"],
    )
    .unwrap_or(next);
    let mut raw_related = Vec::new();
    collect_by_keys(
        related_root,
        &[
            "compactVideoRenderer",
            "videoWithContextRenderer",
            "lockupViewModel",
        ],
        &mut raw_related,
    );
    let mut seen_related = HashSet::new();
    let related: Vec<VideoItem> = raw_related
        .iter()
        .filter_map(|node| video_item_from_compact(node).or_else(|| video_item_from_lockup(node)))
        .filter(|item| seen_related.insert(item.id.clone()))
        .collect();

    let video = VideoItem {
        id,
        title,
        channel,
        channel_id,
        channel_avatar,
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
        captions,
        like_count_text,
        subscriber_count_text,
        is_live,
    }
}

fn non_empty_text(v: Option<&Value>) -> Option<String> {
    v.map(runs_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_primary_info(next: &Value) -> (Option<String>, Option<String>, bool) {
    let mut primaries = Vec::new();
    collect_by_keys(next, &["videoPrimaryInfoRenderer"], &mut primaries);
    let Some(p) = primaries.first().copied() else {
        return (None, None, false);
    };
    let views = non_empty_text(walk(
        p,
        &["viewCount", "videoViewCountRenderer", "viewCount"],
    ))
    .or_else(|| non_empty_text(p.get("viewCount")));
    let is_live = walk(p, &["viewCount", "videoViewCountRenderer", "isLive"])
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let likes = extract_like_count_from_primary(p);
    (views, likes, is_live)
}

fn extract_like_count_from_primary(p: &Value) -> Option<String> {
    let buttons =
        walk(p, &["videoActions", "menuRenderer", "topLevelButtons"]).and_then(Value::as_array)?;
    for btn in buttons {
        if let Some(title) = walk(
            btn,
            &[
                "segmentedLikeDislikeButtonViewModel",
                "likeButtonViewModel",
                "likeButtonViewModel",
                "toggleButtonViewModel",
                "toggleButtonViewModel",
                "defaultButtonViewModel",
                "buttonViewModel",
                "title",
            ],
        )
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        {
            return Some(title.to_string());
        }
        if let Some(text) = non_empty_text(walk(
            btn,
            &[
                "segmentedLikeDislikeButtonRenderer",
                "likeButton",
                "toggleButtonRenderer",
                "defaultText",
            ],
        )) {
            return Some(text);
        }
        if let Some(toggle) = btn.get("toggleButtonRenderer") {
            let icon = walk(toggle, &["defaultIcon", "iconType"])
                .and_then(Value::as_str)
                .unwrap_or("");
            if icon.contains("LIKE") {
                if let Some(text) = non_empty_text(toggle.get("defaultText")) {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn extract_description_header_info(
    next: &Value,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut panels = Vec::new();
    collect_by_keys(next, &["structuredDescriptionContentRenderer"], &mut panels);
    let mut headers = Vec::new();
    for panel in &panels {
        collect_by_keys(panel, &["videoDescriptionHeaderRenderer"], &mut headers);
    }
    if headers.is_empty() {
        collect_by_keys(next, &["videoDescriptionHeaderRenderer"], &mut headers);
    }
    let Some(hdr) = headers.first().copied() else {
        return (None, None, None);
    };
    let views = non_empty_text(hdr.get("views"));
    let avatar = walk(hdr, &["channelThumbnail", "thumbnails"]).and_then(best_thumbnail_url);
    let mut likes = None;
    if let Some(factoids) = hdr.get("factoid").and_then(Value::as_array) {
        for f in factoids {
            let fr = f.get("factoidRenderer").unwrap_or(f);
            let label = non_empty_text(fr.get("label"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if label.contains("like") || label.contains("高評価") {
                if let Some(val) = non_empty_text(fr.get("value")) {
                    likes = Some(val);
                    break;
                }
            }
        }
    }
    (views, likes, avatar)
}

fn extract_owner_info(next: &Value) -> (Option<String>, Option<String>) {
    let mut secondaries = Vec::new();
    collect_by_keys(next, &["videoSecondaryInfoRenderer"], &mut secondaries);
    for s in secondaries {
        let Some(owner) = walk(s, &["owner", "videoOwnerRenderer"]) else {
            continue;
        };
        let avatar = walk(owner, &["thumbnail", "thumbnails"]).and_then(best_thumbnail_url);
        let subs = non_empty_text(owner.get("subscriberCountText"));
        if avatar.is_some() || subs.is_some() {
            return (avatar, subs);
        }
    }
    (None, None)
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

/// Heuristic shorts detection for a `videoRenderer` / `gridVideoRenderer`.
pub fn video_renderer_is_short(v: &Value) -> bool {
    let title = v
        .get("title")
        .map(runs_text)
        .unwrap_or_default()
        .to_lowercase();
    if title.contains("#shorts") {
        return true;
    }
    if walk(v, &["navigationEndpoint", "reelWatchEndpoint"]).is_some() {
        return true;
    }
    if walk(
        v,
        &[
            "navigationEndpoint",
            "commandMetadata",
            "webCommandMetadata",
            "url",
        ],
    )
    .and_then(Value::as_str)
    .is_some_and(|u| u.starts_with("/shorts/"))
    {
        return true;
    }
    if let Some(overlays) = v.get("thumbnailOverlays").and_then(Value::as_array) {
        for ov in overlays {
            if let Some(ts) = ov.get("thumbnailOverlayTimeStatusRenderer") {
                if ts
                    .get("style")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case("SHORTS"))
                {
                    return true;
                }
                if ts.get("text").is_some() {
                    return false;
                }
            }
        }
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
        .or_else(|| {
            v.get("thumbnailOverlays")?
                .as_array()?
                .iter()
                .find_map(|ov| {
                    ov.get("thumbnailOverlayTimeStatusRenderer")?
                        .get("text")
                        .map(runs_text)
                        .and_then(|s| parse_hms_to_ms(s.trim()))
                })
        })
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
        thumbnail_url: best_thumbnail_url(v).unwrap_or_else(|| {
            format!(
                "https://i.ytimg.com/vi/{}/hqdefault.jpg",
                v.get("videoId").and_then(Value::as_str).unwrap_or("")
            )
        }),
        description: None,
        is_short: true,
        chapters: Vec::new(),
    })
}

fn video_item_from_shorts_lockup(v: &Value) -> Option<VideoItem> {
    let id = walk(
        v,
        &["onTap", "innertubeCommand", "reelWatchEndpoint", "videoId"],
    )
    .or_else(|| {
        walk(
            v,
            &["onTap", "diolynxShortsWatchEndpointRenderer", "videoId"],
        )
    })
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
        .or_else(|| {
            v.get("thumbnailOverlays")?
                .as_array()?
                .iter()
                .find_map(|ov| {
                    ov.get("thumbnailOverlayTimeStatusRenderer")?
                        .get("text")
                        .map(runs_text)
                        .and_then(|s| parse_hms_to_ms(s.trim()))
                })
        })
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
        description: walk(v, &["descriptionSnippet"])
            .map(runs_text)
            .filter(|s| !s.is_empty()),
        is_short: video_renderer_is_short(v),
        chapters: Vec::new(),
    })
}

/// Map a modern InnerTube `lockupViewModel` into a `VideoItem`.
pub fn video_item_from_lockup(v: &Value) -> Option<VideoItem> {
    if let Some(ct) = v.get("contentType").and_then(Value::as_str) {
        if ct.contains("PLAYLIST") || ct.contains("CHANNEL") || ct.contains("ALBUM") {
            return None;
        }
    }
    let id = v
        .get("contentId")
        .and_then(Value::as_str)
        .or_else(|| {
            walk(
                v,
                &[
                    "rendererContext",
                    "commandContext",
                    "onTap",
                    "innertubeCommand",
                    "watchEndpoint",
                    "videoId",
                ],
            )
            .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("OLAK5uy_") && !s.starts_with("PL"))?
        .to_string();

    let meta = walk(v, &["metadata", "lockupMetadataViewModel"]);
    let title = meta
        .and_then(|m| m.get("title"))
        .map(runs_text)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let thumbnail_url = walk(
        v,
        &["contentImage", "thumbnailViewModel", "image", "sources"],
    )
    .and_then(best_thumbnail_url)
    .or_else(|| best_thumbnail_url(v))
    .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

    let mut duration_ms = 0u64;
    let mut is_short = title.to_ascii_lowercase().contains("#shorts")
        || walk(
            v,
            &[
                "rendererContext",
                "commandContext",
                "onTap",
                "innertubeCommand",
                "reelWatchEndpoint",
            ],
        )
        .is_some();

    // Duration / Shorts / LIVE badges. Modern YouTube nests them under
    // `contentImage.thumbnailViewModel.overlay.thumbnailBottomOverlayViewModel`
    // -> `badges` -> `thumbnailBadgeViewModel`, while older shapes use
    // `thumbnailOverlayBadgeViewModel.thumbnailBadges` and
    // `thumbnailOverlayTimeStatusRenderer`; walk every badge descendant so all
    // A/B shapes are covered (cards otherwise render as `0:00`).
    let mut is_live = false;
    let badge_root = v.get("contentImage").unwrap_or(v);
    let mut badge_nodes = Vec::new();
    collect_by_keys(
        badge_root,
        &[
            "thumbnailBadgeViewModel",
            "thumbnailOverlayTimeStatusRenderer",
            "badgeViewModel",
        ],
        &mut badge_nodes,
    );
    for badge in badge_nodes {
        let texts = badge_label_texts(badge);
        let style = badge
            .get("badgeStyle")
            .and_then(Value::as_str)
            .or_else(|| badge.get("style").and_then(Value::as_str))
            .unwrap_or("");
        let icon_type = walk(badge, &["icon", "iconType"])
            .and_then(Value::as_str)
            .or_else(|| badge.get("badgeIcon").and_then(Value::as_str))
            .unwrap_or("");
        if is_live_badge(&texts, style, icon_type) {
            is_live = true;
        }
        if texts.iter().any(|t| t.eq_ignore_ascii_case("SHORTS"))
            || style.contains("SHORTS")
            || icon_type.contains("SHORTS")
        {
            is_short = true;
        }
        if duration_ms == 0 {
            for text in &texts {
                if let Some(ms) = parse_hms_to_ms(text) {
                    duration_ms = ms;
                    break;
                }
            }
        }
    }
    // A LIVE badge never means a Short, even without a parsed duration.
    if is_live {
        is_short = false;
    }

    // Last resort: recover the duration from accessibility labels such as
    // `"... 12 minutes, 34 seconds 1,234 views ..."`.
    if duration_ms == 0 {
        let label = walk(v, &["rendererContext", "accessibilityContext", "label"])
            .and_then(Value::as_str)
            .or_else(|| {
                meta.and_then(|m| {
                    walk(m, &["title", "accessibility", "accessibilityData", "label"])
                })
                .and_then(Value::as_str)
            });
        if let Some(ms) = label.and_then(parse_duration_from_label) {
            duration_ms = ms;
        }
    }

    let mut channel = "Unknown channel".to_string();
    let mut view_count_text: Option<String> = None;
    let mut published_text: Option<String> = None;
    if let Some(rows) = meta
        .and_then(|m| walk(m, &["metadata", "contentMetadataViewModel", "metadataRows"]))
        .and_then(Value::as_array)
    {
        for (row_idx, row) in rows.iter().enumerate() {
            let Some(parts) = row.get("metadataParts").and_then(Value::as_array) else {
                continue;
            };
            let texts: Vec<String> = parts
                .iter()
                .filter_map(|p| non_empty_text(p.get("text")))
                .collect();
            if row_idx == 0 {
                if let Some(first) = texts.first() {
                    channel = first.clone();
                }
                continue;
            }
            for t in texts {
                let lower = t.to_ascii_lowercase();
                if view_count_text.is_none()
                    && (lower.contains("view") || lower.contains("watching") || t.contains("視聴"))
                {
                    view_count_text = Some(t);
                } else if published_text.is_none()
                    && (lower.contains("ago")
                        || lower.contains("streamed")
                        || t.contains("前")
                        || t.contains("配信"))
                {
                    published_text = Some(t);
                } else if view_count_text.is_none() {
                    view_count_text = Some(t);
                } else if published_text.is_none() {
                    published_text = Some(t);
                }
            }
        }
    }

    let channel_avatar = meta
        .and_then(|m| {
            walk(
                m,
                &[
                    "image",
                    "decoratedAvatarViewModel",
                    "avatar",
                    "avatarViewModel",
                    "image",
                    "sources",
                ],
            )
        })
        .and_then(best_thumbnail_url);

    let channel_id = meta
        .and_then(|m| {
            walk(
                m,
                &[
                    "image",
                    "decoratedAvatarViewModel",
                    "rendererContext",
                    "commandContext",
                    "onTap",
                    "innertubeCommand",
                    "browseEndpoint",
                    "browseId",
                ],
            )
        })
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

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
        description: None,
        is_short,
        chapters: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Lockup badge / accessibility-label helpers
// ---------------------------------------------------------------------------

/// Label strings a badge may carry its text in (`text`, `badgeText`, `label`,
/// `accessibilityLabel`), trimmed and de-duplicated.
fn badge_label_texts(badge: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["text", "badgeText", "label", "accessibilityLabel"] {
        let Some(v) = badge.get(key) else {
            continue;
        };
        let text = runs_text(v);
        let text = text.trim();
        if !text.is_empty() && !out.iter().any(|t| t == text) {
            out.push(text.to_string());
        }
    }
    out
}

/// True when a badge reads as a LIVE marker: `LIVE` / `ライブ` / `ライブ配信`
/// text, or a `*LIVE*` badge style / icon type.
fn is_live_badge(texts: &[String], style: &str, icon_type: &str) -> bool {
    if style.contains("LIVE") || icon_type.contains("LIVE") {
        return true;
    }
    texts.iter().any(|text| {
        let text = text.trim();
        text.eq_ignore_ascii_case("LIVE")
            || text.eq_ignore_ascii_case("LIVE NOW")
            || text.contains("ライブ")
    })
}

/// Duration units matched inside accessibility labels (longest spellings first
/// so `"minutes"` wins over `"min"`).
#[derive(Debug, Clone, Copy)]
enum LabelUnit {
    Hour,
    Minute,
    Second,
}

const LABEL_UNIT_TOKENS: &[(&str, LabelUnit)] = &[
    ("hours", LabelUnit::Hour),
    ("hour", LabelUnit::Hour),
    ("hrs", LabelUnit::Hour),
    ("hr", LabelUnit::Hour),
    ("時間", LabelUnit::Hour),
    ("minutes", LabelUnit::Minute),
    ("minute", LabelUnit::Minute),
    ("mins", LabelUnit::Minute),
    ("min", LabelUnit::Minute),
    ("分", LabelUnit::Minute),
    ("seconds", LabelUnit::Second),
    ("second", LabelUnit::Second),
    ("secs", LabelUnit::Second),
    ("sec", LabelUnit::Second),
    ("秒", LabelUnit::Second),
];

/// Match a `<number> <unit>` component at `pos`; returns the value, the unit
/// and the offset just past the matched unit word.
fn match_label_duration_component(text: &str, pos: usize) -> Option<(u64, LabelUnit, usize)> {
    let bytes = text.as_bytes();
    let start = pos.min(bytes.len());
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() && end - start < 9 {
        end += 1;
    }
    if end == start {
        return None;
    }
    let value: u64 = text[start..end].parse().ok()?;
    let mut unit_pos = end;
    while unit_pos < bytes.len() && bytes[unit_pos].is_ascii_whitespace() {
        unit_pos += 1;
    }
    let rest = bytes.get(unit_pos..)?;
    for (token, unit) in LABEL_UNIT_TOKENS {
        let token_bytes = token.as_bytes();
        if rest.len() >= token_bytes.len()
            && rest[..token_bytes.len()].eq_ignore_ascii_case(token_bytes)
        {
            return Some((value, *unit, unit_pos + token_bytes.len()));
        }
    }
    None
}

/// Parse a duration out of an accessibility label such as
/// `"12 minutes, 34 seconds"`, `"1 hour, 2 minutes, 3 seconds"`,
/// `"12 分 34 秒"` or `"1時間2分3秒"`.
///
/// Components must form one contiguous phrase (only spaces, commas and similar
/// separators between them) and the phrase must include a seconds component,
/// so published-time text (`"5 minutes ago"`, `"Streamed 3 hours ago"`) never
/// leaks in as a duration.
pub fn parse_duration_from_label(label: &str) -> Option<u64> {
    let bytes = label.as_bytes();
    let mut components: Vec<(u64, LabelUnit, usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((value, unit, end)) = match_label_duration_component(label, pos) else {
            pos += 1;
            while pos < bytes.len() && (bytes[pos] & 0xC0) == 0x80 {
                pos += 1;
            }
            continue;
        };
        components.push((value, unit, pos, end));
        pos = end;
    }

    let eval = |parts: &[(u64, LabelUnit)]| -> Option<u64> {
        if !parts
            .iter()
            .any(|(_, unit)| matches!(unit, LabelUnit::Second))
        {
            return None;
        }
        let mut ms = 0u64;
        for (value, unit) in parts {
            let mult = match unit {
                LabelUnit::Hour => 3_600_000,
                LabelUnit::Minute => 60_000,
                LabelUnit::Second => 1_000,
            };
            ms = ms.saturating_add(value.saturating_mul(mult));
        }
        Some(ms)
    };
    let is_gap_separator = |gap: &str| {
        gap.chars()
            .all(|c| c.is_whitespace() || matches!(c, ',' | '、' | '，' | '·' | '・'))
    };

    // A phrase counts as a duration only when it includes a seconds part.
    let mut phrase: Vec<(u64, LabelUnit)> = Vec::new();
    let mut phrase_end = 0usize;
    for (value, unit, start, end) in &components {
        if !phrase.is_empty() && !is_gap_separator(&label[phrase_end..*start]) {
            if let Some(ms) = eval(&phrase) {
                return Some(ms);
            }
            phrase.clear();
        }
        phrase.push((*value, *unit));
        phrase_end = *end;
    }
    eval(&phrase)
}

// ---------------------------------------------------------------------------
// Chapter helpers
// ---------------------------------------------------------------------------

fn byline_channel(v: &Value) -> (String, Option<String>) {
    for key in ["ownerText", "longBylineText", "shortBylineText"] {
        if let Some(obj) = v.get(key) {
            let name = runs_text(obj);
            if !name.is_empty() {
                let channel_id = walk(
                    obj,
                    &[
                        "runs",
                        "0",
                        "navigationEndpoint",
                        "browseEndpoint",
                        "browseId",
                    ],
                )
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
    let view_count_text =
        xml_tag_attr(entry, "media:statistics", "views").map(|v| format!("{v} views"));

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
                        if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X"))
                        {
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
        assert!(
            filtered[0]
                .description
                .as_deref()
                .is_some_and(|d| d.contains("About"))
        );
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
        let header = parse_video_details(&player, &Value::Null);
        assert_eq!(header.video.id, "v1111111111");
        assert_eq!(header.video.title, "Deep Talk");
        assert_eq!(header.video.duration_ms, 185_000);
        assert!(!header.video.chapters.is_empty());
        assert!(header.related.is_empty());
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
        assert_eq!(
            first.channel_id.as_deref(),
            Some("UCuAXFkgcl1RQn6otC_SGg_w")
        );
        assert_eq!(first.published_text.as_deref(), Some("2009-10-25"));
        assert_eq!(
            first.thumbnail_url,
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
        assert_eq!(first.view_count_text.as_deref(), Some("1500000000 views"));
        assert!(
            first
                .description
                .as_deref()
                .is_some_and(|d| d.contains("'description'") && d.contains("<tags>"))
        );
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

    #[test]
    fn parses_video_details_lockup_related_captions_and_desc_header_views() {
        let player = json!({
            "videoDetails": {
                "videoId": "main1111111",
                "title": "Live Session",
                "author": "Studio",
                "channelId": "UCstudio",
                "lengthSeconds": "420",
                "isLive": true,
                "thumbnail": { "thumbnails": [ { "url": "https://hq", "width": 480 } ] }
            },
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        { "baseUrl": "https://www.youtube.com/api/timedtext?v=main1111111&lang=ja",
                          "name": { "simpleText": "Japanese" }, "languageCode": "ja" }
                    ]
                }
            }
        });
        let next = json!({
            "contents": { "twoColumnWatchNextResults": {
                "results": { "results": { "contents": [
                    { "videoPrimaryInfoRenderer": {
                        "viewCount": { "videoViewCountRenderer": { "viewCount": { "simpleText": "" } } },
                        "videoActions": { "menuRenderer": { "topLevelButtons": [
                            { "segmentedLikeDislikeButtonViewModel": {
                                "likeButtonViewModel": { "likeButtonViewModel": {
                                    "toggleButtonViewModel": { "toggleButtonViewModel": {
                                        "defaultButtonViewModel": { "buttonViewModel": { "title": "42K" } }
                                    } }
                                } }
                            } }
                        ] } }
                    } },
                    { "videoSecondaryInfoRenderer": {
                        "owner": { "videoOwnerRenderer": {
                            "thumbnail": { "thumbnails": [ { "url": "https://avatar-owner", "width": 88 } ] },
                            "subscriberCountText": { "simpleText": "1.5M subscribers" }
                        } }
                    } }
                ] } },
                "secondaryResults": { "secondaryResults": { "results": [
                    { "lockupViewModel": {
                        "contentId": "relLockup01",
                        "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                        "metadata": { "lockupMetadataViewModel": {
                            "title": { "content": "Modern Lockup Related" },
                            "metadata": { "contentMetadataViewModel": { "metadataRows": [
                                { "metadataParts": [ { "text": { "content": "Lockup Channel" } } ] },
                                { "metadataParts": [ { "text": { "content": "88K views" } }, { "text": { "content": "1 day ago" } } ] }
                            ] } }
                        } },
                        "contentImage": { "thumbnailViewModel": {
                            "image": { "sources": [ { "url": "https://lockup-thumb", "width": 720 } ] },
                            "overlays": [ { "thumbnailOverlayBadgeViewModel": { "thumbnailBadges": [
                                { "thumbnailBadgeViewModel": { "text": "4:30" } }
                            ] } } ]
                        } }
                    } }
                ] } }
            } },
            "engagementPanels": [
                { "engagementPanelSectionListRenderer": { "content": {
                    "structuredDescriptionContentRenderer": { "items": [
                        { "videoDescriptionHeaderRenderer": {
                            "views": { "simpleText": "987,654 views" }
                        } }
                    ] }
                } } }
            ]
        });

        let details = parse_video_details(&player, &next);
        assert_eq!(
            details.video.view_count_text.as_deref(),
            Some("987,654 views")
        );
        assert_eq!(
            details.video.channel_avatar.as_deref(),
            Some("https://avatar-owner")
        );
        assert_eq!(details.like_count_text.as_deref(), Some("42K"));
        assert_eq!(
            details.subscriber_count_text.as_deref(),
            Some("1.5M subscribers")
        );
        assert!(details.is_live);
        assert_eq!(details.captions.len(), 1);
        assert_eq!(details.captions[0].lang_code, "ja");

        assert_eq!(details.related.len(), 1);
        assert_eq!(details.related[0].id, "relLockup01");
        assert_eq!(details.related[0].title, "Modern Lockup Related");
        assert_eq!(details.related[0].channel, "Lockup Channel");
        assert_eq!(details.related[0].duration_ms, 270_000);
        assert_eq!(
            details.related[0].view_count_text.as_deref(),
            Some("88K views")
        );
        assert_eq!(
            details.related[0].published_text.as_deref(),
            Some("1 day ago")
        );
        assert_eq!(details.related[0].thumbnail_url, "https://lockup-thumb");
    }

    #[test]
    fn parses_home_feed_and_enforces_hide_shorts_and_signed_out_nudge() {
        let signed_out_nudge = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "richGridRenderer": { "contents": [
                    { "richSectionRenderer": { "content": { "feedNudgeRenderer": { "title": { "runs": [ { "text": "Try searching" } ] } } } } }
                ] }
            } } } ] } }
        });
        assert!(parse_home_feed(&signed_out_nudge, true).sections.is_empty());

        let home_fixture = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "richGridRenderer": { "contents": [
                    { "richItemRenderer": { "content": { "videoRenderer": {
                        "videoId": "homeVid0001",
                        "title": { "runs": [ { "text": "4K Concert" } ] },
                        "ownerText": { "runs": [ { "text": "Live Channel" } ] },
                        "lengthText": { "simpleText": "12:00" },
                        "thumbnail": { "thumbnails": [ { "url": "https://h1", "width": 480 } ] }
                    } } } },
                    { "richItemRenderer": { "content": { "shortsLockupViewModel": {
                        "onTap": { "innertubeCommand": { "reelWatchEndpoint": { "videoId": "short000001" } } },
                        "overlayMetadata": { "primaryText": { "content": "Quick Short" } }
                    } } } },
                    { "richSectionRenderer": { "content": { "richShelfRenderer": {
                        "title": { "runs": [ { "text": "Shorts" } ] },
                        "isShorts": true,
                        "contents": [
                            { "richItemRenderer": { "content": { "reelItemRenderer": {
                                "videoId": "short000002",
                                "headline": { "simpleText": "Shelf Short" }
                            } } } }
                        ]
                    } } } },
                    { "richSectionRenderer": { "content": { "richShelfRenderer": {
                        "title": { "runs": [ { "text": "Featured Mix" } ] },
                        "contents": [
                            { "richItemRenderer": { "content": { "lockupViewModel": {
                                "contentId": "homeVid0002",
                                "metadata": { "lockupMetadataViewModel": {
                                    "title": { "content": "Acoustic Session" }
                                } },
                                "contentImage": { "thumbnailViewModel": {
                                    "image": { "sources": [ { "url": "https://h2", "width": 480 } ] }
                                } }
                            } } } }
                        ]
                    } } } }
                ] }
            } } } ] } }
        });

        let hidden = parse_home_feed(&home_fixture, true);
        assert_eq!(hidden.sections.len(), 2);
        assert_eq!(hidden.sections[0].items.len(), 1);
        assert_eq!(hidden.sections[0].items[0].id, "homeVid0001");
        assert_eq!(hidden.sections[1].title, "Featured Mix");
        assert_eq!(hidden.sections[1].items[0].id, "homeVid0002");

        let with_shorts = parse_home_feed(&home_fixture, false);
        assert_eq!(with_shorts.sections.len(), 3);
        assert_eq!(with_shorts.sections[0].items.len(), 2);
        assert!(with_shorts.sections.iter().any(|s| s.title == "Shorts"));
    }

    #[test]
    fn parses_channel_videos_lockup_and_skips_albums() {
        let browse = json!({
            "metadata": {
                "channelMetadataRenderer": {
                    "title": "Vaundy",
                    "externalId": "UC1FQWQ3y3-e8l1pCtWhJt5A"
                }
            },
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "richGridRenderer": { "contents": [
                    { "richItemRenderer": { "content": { "lockupViewModel": {
                        "contentId": "7UoPWPkK15I",
                        "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                        "metadata": { "lockupMetadataViewModel": {
                            "title": { "content": "Vaundy LIVE" },
                            "metadata": { "contentMetadataViewModel": { "metadataRows": [
                                { "metadataParts": [ { "text": { "content": "Vaundy" } } ] },
                                { "metadataParts": [ { "text": { "content": "500K views" } }, { "text": { "content": "2 weeks ago" } } ] }
                            ] } }
                        } },
                        "contentImage": { "thumbnailViewModel": {
                            "image": { "sources": [ { "url": "https://v-live", "width": 720 } ] },
                            "overlays": [ { "thumbnailOverlayBadgeViewModel": { "thumbnailBadges": [
                                { "thumbnailBadgeViewModel": { "text": "5:12" } }
                            ] } } ]
                        } }
                    } } } },
                    { "richItemRenderer": { "content": { "lockupViewModel": {
                        "contentId": "OLAK5uy_album123",
                        "contentType": "LOCKUP_CONTENT_TYPE_ALBUM",
                        "metadata": { "lockupMetadataViewModel": {
                            "title": { "content": "Topic Album" }
                        } }
                    } } } },
                    { "richItemRenderer": { "content": { "shortsLockupViewModel": {
                        "onTap": { "innertubeCommand": { "reelWatchEndpoint": { "videoId": "sh111111111" } } },
                        "overlayMetadata": { "primaryText": { "content": "Channel Short" } }
                    } } } }
                ] }
            } } } ] } }
        });

        let hidden = parse_channel_videos(&browse, "UC1FQWQ3y3-e8l1pCtWhJt5A", true);
        assert_eq!(hidden.channel_id, "UC1FQWQ3y3-e8l1pCtWhJt5A");
        assert_eq!(hidden.channel_name, "Vaundy");
        assert_eq!(hidden.items.len(), 1);
        assert_eq!(hidden.items[0].id, "7UoPWPkK15I");
        assert_eq!(hidden.items[0].channel, "Vaundy");
        assert_eq!(hidden.items[0].duration_ms, 312_000);

        let all = parse_channel_videos(&browse, "UC1FQWQ3y3-e8l1pCtWhJt5A", false);
        assert_eq!(all.items.len(), 2);
    }

    #[test]
    fn extracts_comments_continuation_and_parses_entity_payloads() {
        let next = json!({
            "engagementPanels": [
                { "engagementPanelSectionListRenderer": {
                    "panelIdentifier": "engagement-panel-structured-description",
                    "content": {}
                } },
                { "engagementPanelSectionListRenderer": {
                    "panelIdentifier": "engagement-panel-comments-section",
                    "content": { "sectionListRenderer": { "contents": [
                        { "itemSectionRenderer": { "contents": [
                            { "continuationItemRenderer": {
                                "continuationEndpoint": {
                                    "continuationCommand": { "token": "COMMENTS_CONT_TOKEN_123" }
                                }
                            } }
                        ] } }
                    ] } }
                } }
            ]
        });
        assert_eq!(
            extract_comments_continuation(&next).as_deref(),
            Some("COMMENTS_CONT_TOKEN_123")
        );

        let comments_resp = json!({
            "onResponseReceivedEndpoints": [
                { "reloadContinuationItemsCommand": { "continuationItems": [
                    { "commentThreadRenderer": {
                        "commentViewModel": { "commentViewModel": {
                            "commentKey": "KEY_1",
                            "commentId": "Ugx1"
                        } }
                    } },
                    { "commentThreadRenderer": {
                        "commentViewModel": { "commentViewModel": {
                            "commentKey": "KEY_2",
                            "commentId": "Ugx2"
                        } }
                    } }
                ] } }
            ],
            "frameworkUpdates": {
                "entityBatchUpdate": {
                    "mutations": [
                        { "payload": { "commentEntityPayload": {
                            "key": "KEY_2",
                            "properties": {
                                "commentId": "Ugx2",
                                "content": { "content": "Second thread" },
                                "publishedTime": "1 day ago"
                            },
                            "author": {
                                "channelId": "UCuser2",
                                "displayName": "@fan",
                                "avatarThumbnailUrl": "https://av2",
                                "isVerified": false,
                                "isCreator": false
                            },
                            "toolbar": {
                                "likeCountNotliked": "12",
                                "replyCount": "0"
                            }
                        } } },
                        { "payload": { "commentEntityPayload": {
                            "key": "KEY_1",
                            "properties": {
                                "commentId": "Ugx1",
                                "content": { "content": "Pinned creator note" },
                                "publishedTime": "3 年前"
                            },
                            "author": {
                                "channelId": "UCcreator",
                                "displayName": "Vaundy",
                                "avatarThumbnailUrl": "https://av1",
                                "isVerified": true,
                                "isCreator": true
                            },
                            "toolbar": {
                                "likeCountNotliked": "913",
                                "replyCount": "14"
                            }
                        } } }
                    ]
                }
            }
        });

        let comments = parse_video_comments(&comments_resp, 20);
        assert_eq!(comments.len(), 2);
        // Preserves commentThreadRenderer display order (KEY_1 then KEY_2).
        assert_eq!(comments[0].id, "Ugx1");
        assert_eq!(comments[0].author, "Vaundy");
        assert_eq!(comments[0].author_channel_id.as_deref(), Some("UCcreator"));
        assert_eq!(comments[0].avatar_url.as_deref(), Some("https://av1"));
        assert_eq!(comments[0].text, "Pinned creator note");
        assert_eq!(comments[0].like_count_text, "913");
        assert_eq!(comments[0].published_text, "3 年前");
        assert_eq!(comments[0].reply_count_text.as_deref(), Some("14"));
        assert!(comments[0].is_creator);
        assert!(comments[0].is_verified);

        assert_eq!(comments[1].id, "Ugx2");
        assert_eq!(comments[1].reply_count_text, None);
        assert!(!comments[1].is_creator);

        assert_eq!(parse_video_comments(&comments_resp, 1).len(), 1);
    }

    #[test]
    fn parses_lockup_bottom_overlay_duration_badge() {
        let lockup = json!({
            "contentId": "lockupVid0001",
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata": { "lockupMetadataViewModel": {
                "title": { "content": "Bottom Overlay Card" }
            } },
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [ { "url": "https://bo", "width": 720 } ] },
                "overlay": { "thumbnailBottomOverlayViewModel": { "badges": [
                    { "thumbnailBadgeViewModel": { "text": "14:25" } }
                ] } }
            } }
        });
        let item = video_item_from_lockup(&lockup).expect("lockup parses");
        assert_eq!(item.id, "lockupVid0001");
        // Modern nested badge path: the duration must not fall back to 0:00.
        assert_eq!(item.duration_ms, (14 * 60 + 25) * 1000);
        assert!(!item.is_short);
    }

    #[test]
    fn lockup_badges_detect_shorts_and_live() {
        let shorts = json!({
            "contentId": "lockupShort01",
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Modern Short" } } },
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [ { "url": "https://s", "width": 720 } ] },
                "overlay": { "thumbnailBottomOverlayViewModel": { "badges": [
                    { "thumbnailBadgeViewModel": {
                        "text": "Shorts",
                        "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_SHORTS",
                        "icon": { "iconType": "SHORTS" }
                    } }
                ] } } }
            }
        });
        let item = video_item_from_lockup(&shorts).expect("shorts lockup parses");
        assert!(item.is_short);

        // A LIVE badge never marks the card as a Short, even with no
        // parseable duration (the title alone would flag it here).
        let live = json!({
            "contentId": "lockupLive001",
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Live #shorts" } } },
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [ { "url": "https://l", "width": 720 } ] },
                "overlay": { "thumbnailBottomOverlayViewModel": { "badges": [
                    { "thumbnailBadgeViewModel": {
                        "text": "LIVE",
                        "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE",
                        "icon": { "iconType": "LIVE" }
                    } }
                ] } } }
            }
        });
        let item = video_item_from_lockup(&live).expect("live lockup parses");
        assert!(!item.is_short);
        assert_eq!(item.duration_ms, 0);
    }

    #[test]
    fn lockup_recovers_duration_from_accessibility_labels() {
        let via_renderer_context = json!({
            "contentId": "lockupLabel01",
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Label Fallback" } } },
            "rendererContext": {
                "accessibilityContext": {
                    "label": "Label Fallback by Channel 12 minutes, 34 seconds 1,234,567 views 2 weeks ago - play video"
                }
            },
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [ { "url": "https://lf", "width": 720 } ] }
            } }
        });
        let item = video_item_from_lockup(&via_renderer_context).expect("parses");
        assert_eq!(item.duration_ms, 754_000);

        let via_title = json!({
            "contentId": "lockupLabel02",
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata": { "lockupMetadataViewModel": {
                "title": {
                    "content": "Japanese Label Fallback",
                    "accessibility": { "accessibilityData": {
                        "label": "Japanese Label Fallback 1時間2分3秒 - 動画を再生"
                    } }
                }
            } },
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [ { "url": "https://lf2", "width": 720 } ] }
            } }
        });
        let item = video_item_from_lockup(&via_title).expect("parses");
        assert_eq!(item.duration_ms, 3_723_000);
    }

    #[test]
    fn parses_durations_from_labels() {
        assert_eq!(
            parse_duration_from_label("12 minutes, 34 seconds"),
            Some(754_000)
        );
        assert_eq!(
            parse_duration_from_label("1 hour, 2 minutes, 3 seconds"),
            Some(3_723_000)
        );
        assert_eq!(parse_duration_from_label("12 分 34 秒"), Some(754_000));
        assert_eq!(parse_duration_from_label("1時間2分3秒"), Some(3_723_000));
        assert_eq!(parse_duration_from_label("45 秒"), Some(45_000));
        // Published-time phrases never count as durations (no seconds part).
        assert_eq!(
            parse_duration_from_label("Fresh upload 5 minutes ago"),
            None
        );
        assert_eq!(parse_duration_from_label("Streamed 3 hours ago"), None);
        assert_eq!(parse_duration_from_label("1,234 views"), None);
        assert_eq!(parse_duration_from_label(""), None);
        assert_eq!(parse_duration_from_label("no numbers at all"), None);
    }

    #[test]
    fn extracts_continuation_token_and_parses_continuation_page() {
        let root = json!({
            "onResponseReceivedActions": [
                { "appendContinuationItemsAction": { "continuationItems": [
                    { "richItemRenderer": { "content": { "lockupViewModel": {
                        "contentId": "contVid00001",
                        "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                        "metadata": { "lockupMetadataViewModel": {
                            "title": { "content": "Continued One" }
                        } },
                        "contentImage": { "thumbnailViewModel": {
                            "image": { "sources": [ { "url": "https://c1", "width": 720 } ] },
                            "overlay": { "thumbnailBottomOverlayViewModel": { "badges": [
                                { "thumbnailBadgeViewModel": { "text": "3:05" } }
                            ] } }
                        } }
                    } } } },
                    { "richItemRenderer": { "content": { "videoRenderer": {
                        "videoId": "contVid00002",
                        "title": { "runs": [ { "text": "Continued Two" } ] },
                        "lengthText": { "simpleText": "10:00" },
                        "thumbnail": { "thumbnails": [ { "url": "https://c2", "width": 480 } ] }
                    } } } },
                    { "richItemRenderer": { "content": { "shortsLockupViewModel": {
                        "onTap": { "innertubeCommand": { "reelWatchEndpoint": { "videoId": "contShort001" } } },
                        "overlayMetadata": { "primaryText": { "content": "Continued Short" } }
                    } } } },
                    { "continuationItemRenderer": {
                        "continuationEndpoint": { "continuationCommand": { "token": "HOME_CONT_TOKEN_2" } }
                    } }
                ] } }
            ]
        });

        assert_eq!(
            extract_continuation_token(&root).as_deref(),
            Some("HOME_CONT_TOKEN_2")
        );
        let direct = json!({
            "continuationItemRenderer": { "continuationCommand": { "token": "DIRECT_TOKEN" } }
        });
        assert_eq!(
            extract_continuation_token(&direct).as_deref(),
            Some("DIRECT_TOKEN")
        );
        assert_eq!(extract_continuation_token(&json!({})), None);

        // hide_shorts drops the short and the pre-seen id is skipped.
        let mut seen = HashSet::from(["contVid00002".to_string()]);
        let items = parse_home_continuation(&root, true, &mut seen);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "contVid00001");
        assert_eq!(items[0].title, "Continued One");
        assert_eq!(items[0].duration_ms, 185_000);

        let mut seen_all = HashSet::new();
        let all = parse_home_continuation(&root, false, &mut seen_all);
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|i| i.id == "contShort001" && i.is_short));

        assert!(parse_home_continuation(&json!({}), true, &mut HashSet::new()).is_empty());
    }

    #[test]
    fn comments_token_cache_bounds_capacity_and_updates_existing() {
        let client = YouTubeClient::new("en-US");
        for i in 0..20 {
            client.cache_comments_token(&format!("vid-{i:02}"), format!("tok-{i:02}"));
        }
        assert_eq!(
            client.comments_tokens.lock().len(),
            COMMENTS_TOKEN_CACHE_CAP
        );
        assert_eq!(client.cached_comments_token("vid-00"), None);
        assert_eq!(client.cached_comments_token("vid-03"), None);
        assert_eq!(
            client.cached_comments_token("vid-04").as_deref(),
            Some("tok-04")
        );

        client.cache_comments_token("vid-04", "tok-04-updated".to_string());
        client.cache_comments_token("vid-20", "tok-20".to_string());
        assert_eq!(
            client.comments_tokens.lock().len(),
            COMMENTS_TOKEN_CACHE_CAP
        );
        assert_eq!(
            client.cached_comments_token("vid-04").as_deref(),
            Some("tok-04-updated")
        );
        assert_eq!(client.cached_comments_token("vid-05"), None);

        if let Some(expired) =
            Instant::now().checked_sub(COMMENTS_TOKEN_CACHE_TTL + Duration::from_secs(1))
        {
            client.comments_tokens.lock().push_back((
                "vid-expired".to_string(),
                "tok-old".to_string(),
                expired,
            ));
            assert_eq!(client.cached_comments_token("vid-expired"), None);
        }
    }

    #[tokio::test]
    async fn video_details_plus_video_comments_reuses_cached_continuation_and_falls_back_on_error()
    {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let recorded = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let recorded_srv = recorded.clone();

        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let recorded_conn = recorded_srv.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (req_line, body) = loop {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        raw.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&raw);
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let expected = head
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(str::trim)
                                        .and_then(|v| v.parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if body.len() >= expected || n == 0 {
                                let first_line = head.lines().next().unwrap_or("").to_string();
                                break (first_line, body.to_string());
                            }
                        }
                        if n == 0 {
                            break (String::new(), String::new());
                        }
                    };
                    recorded_conn.lock().push((req_line.clone(), body.clone()));

                    let (status, payload) = if req_line.starts_with("POST /player?") {
                        (
                            "200 OK",
                            json!({
                                "videoDetails": {
                                    "videoId": "vidCache001",
                                    "title": "Cached Video",
                                    "author": "Channel A",
                                    "lengthSeconds": "120"
                                }
                            }),
                        )
                    } else if body.contains("\"continuation\":\"TOK_EXPIRED\"") {
                        ("400 Bad Request", json!({}))
                    } else if body.contains("\"continuation\":\"TOK_CACHED_1\"") {
                        (
                            "200 OK",
                            json!({
                                "frameworkUpdates": { "entityBatchUpdate": { "mutations": [
                                    { "payload": { "commentEntityPayload": {
                                        "key": "K1",
                                        "properties": {
                                            "commentId": "c1",
                                            "content": { "content": "Cached path comment" },
                                            "publishedTime": "1h ago"
                                        },
                                        "author": { "displayName": "Alice" }
                                    } } }
                                ] } }
                            }),
                        )
                    } else if body.contains("\"continuation\":\"TOK_FRESH_2\"") {
                        (
                            "200 OK",
                            json!({
                                "frameworkUpdates": { "entityBatchUpdate": { "mutations": [
                                    { "payload": { "commentEntityPayload": {
                                        "key": "K2",
                                        "properties": {
                                            "commentId": "c2",
                                            "content": { "content": "Fallback comment" },
                                            "publishedTime": "just now"
                                        },
                                        "author": { "displayName": "Bob" }
                                    } } }
                                ] } }
                            }),
                        )
                    } else if body.contains("\"videoId\":\"vidStale002\"") {
                        (
                            "200 OK",
                            json!({
                                "engagementPanels": [{ "engagementPanelSectionListRenderer": {
                                    "panelIdentifier": "engagement-panel-comments-section",
                                    "content": { "continuationItemRenderer": {
                                        "continuationCommand": { "token": "TOK_FRESH_2" }
                                    } }
                                } }]
                            }),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({
                                "engagementPanels": [{ "engagementPanelSectionListRenderer": {
                                    "panelIdentifier": "engagement-panel-comments-section",
                                    "content": { "continuationItemRenderer": {
                                        "continuationCommand": { "token": "TOK_CACHED_1" }
                                    } }
                                } }]
                            }),
                        )
                    };

                    let body_str = payload.to_string();
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                        body_str.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        let client = YouTubeClient::with_auth("en-US", crate::auth::shared_auth(), true)
            .with_api_base(format!("http://127.0.0.1:{port}"));

        let details = client.video_details("vidCache001").await.expect("details");
        assert_eq!(details.video.id, "vidCache001");

        let comments = client
            .video_comments("vidCache001", 10)
            .await
            .expect("comments");
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].text, "Cached path comment");

        {
            let calls = recorded.lock();
            let next_video_id_calls = calls
                .iter()
                .filter(|(line, body)| {
                    line.starts_with("POST /next?") && body.contains("\"videoId\":\"vidCache001\"")
                })
                .count();
            assert_eq!(next_video_id_calls, 1);
        }

        client.cache_comments_token("vidStale002", "TOK_EXPIRED".to_string());
        let recovered = client
            .video_comments("vidStale002", 10)
            .await
            .expect("fallback comments");
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].text, "Fallback comment");
        assert_eq!(
            client.cached_comments_token("vidStale002").as_deref(),
            Some("TOK_FRESH_2")
        );

        server.abort();
    }

    #[tokio::test]
    async fn home_feed_returns_in_one_rtt_at_twelve_items_and_backfills_sparse_first_page() {
        use std::sync::atomic::{AtomicU8, Ordering};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        fn rich_video(id: &str) -> Value {
            json!({
                "richItemRenderer": { "content": { "videoRenderer": {
                    "videoId": id,
                    "title": { "runs": [{ "text": format!("Title {id}") }] },
                    "ownerText": { "runs": [{ "text": "Channel" }] },
                    "lengthText": { "simpleText": "10:00" },
                    "thumbnail": { "thumbnails": [{ "url": "https://thumb", "width": 480 }] }
                } } }
            })
        }

        fn rich_short(id: &str) -> Value {
            json!({
                "richItemRenderer": { "content": { "shortsLockupViewModel": {
                    "onTap": { "innertubeCommand": { "reelWatchEndpoint": { "videoId": id } } },
                    "overlayMetadata": { "primaryText": { "content": "Short" } }
                } } }
            })
        }

        fn cont_marker(token: &str) -> Value {
            json!({
                "continuationItemRenderer": {
                    "continuationEndpoint": { "continuationCommand": { "token": token } }
                }
            })
        }

        fn grid_page(mut contents: Vec<Value>, next_token: Option<&str>) -> Value {
            if let Some(tok) = next_token {
                contents.push(cont_marker(tok));
            }
            json!({
                "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
                    "content": { "richGridRenderer": { "contents": contents } }
                } }] } }
            })
        }

        fn cont_page(mut items: Vec<Value>, next_token: Option<&str>) -> Value {
            if let Some(tok) = next_token {
                items.push(cont_marker(tok));
            }
            json!({
                "onResponseReceivedActions": [{
                    "appendContinuationItemsAction": { "continuationItems": items }
                }]
            })
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let mode = Arc::new(AtomicU8::new(0));
        let mode_srv = mode.clone();
        let recorded = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let recorded_srv = recorded.clone();

        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mode_conn = mode_srv.clone();
                let recorded_conn = recorded_srv.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (req_line, body) = loop {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        raw.extend_from_slice(&chunk[..n]);
                        if let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..sep]);
                            let expected = head
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(str::trim)
                                        .and_then(|v| v.parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            let body_bytes = &raw[sep + 4..];
                            if body_bytes.len() >= expected || n == 0 {
                                let first_line = head.lines().next().unwrap_or("").to_string();
                                let body_str = String::from_utf8_lossy(
                                    &body_bytes[..body_bytes.len().min(expected)],
                                )
                                .into_owned();
                                break (first_line, body_str);
                            }
                        }
                        if n == 0 {
                            break (String::new(), String::new());
                        }
                    };
                    recorded_conn.lock().push((req_line, body.clone()));

                    let payload = match mode_conn.load(Ordering::SeqCst) {
                        0 => {
                            let items: Vec<Value> = (0..12)
                                .map(|i| rich_video(&format!("fastVid{i:04}")))
                                .collect();
                            grid_page(items, Some("CONT_FAST_NEXT"))
                        }
                        1 => {
                            if body.contains("\"continuation\":\"CONT_SPARSE_1\"") {
                                let items: Vec<Value> = (0..4)
                                    .map(|i| rich_video(&format!("cont1Vid{i:03}")))
                                    .collect();
                                cont_page(items, Some("CONT_SPARSE_2"))
                            } else if body.contains("\"continuation\":\"CONT_SPARSE_2\"") {
                                let items: Vec<Value> = (0..5)
                                    .map(|i| rich_video(&format!("cont2Vid{i:03}")))
                                    .collect();
                                cont_page(items, Some("CONT_SPARSE_3"))
                            } else {
                                let mut items: Vec<Value> = (0..5)
                                    .map(|i| rich_video(&format!("sparseVid{i:02}")))
                                    .collect();
                                for i in 0..10 {
                                    items.push(rich_short(&format!("sparseSh{i:03}")));
                                }
                                grid_page(items, Some("CONT_SPARSE_1"))
                            }
                        }
                        _ => {
                            if body.contains("\"continuation\":\"CONT_TAIL_1\"") {
                                let items: Vec<Value> = (0..3)
                                    .map(|i| rich_video(&format!("tailCont{i:03}")))
                                    .collect();
                                cont_page(items, None)
                            } else {
                                let items: Vec<Value> = (0..4)
                                    .map(|i| rich_video(&format!("tailInit{i:03}")))
                                    .collect();
                                grid_page(items, Some("CONT_TAIL_1"))
                            }
                        }
                    };

                    let body_str = payload.to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                        body_str.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        let client = YouTubeClient::with_auth("en-US", crate::auth::shared_auth(), true)
            .with_api_base(format!("http://127.0.0.1:{port}"));

        // (a) >= 12 videos on page 1: returns in 1 HTTP POST and preserves continuation token.
        let fast = client.home_feed(true).await.expect("fast home_feed");
        let fast_count: usize = fast.sections.iter().map(|s| s.items.len()).sum();
        assert_eq!(fast_count, 12);
        assert_eq!(fast.continuation.as_deref(), Some("CONT_FAST_NEXT"));
        {
            let calls = recorded.lock();
            assert_eq!(calls.len(), 1);
            assert!(calls[0].0.starts_with("POST /browse?"));
            assert!(calls[0].1.contains("\"browseId\":\"FEwhat_to_watch\""));
        }

        // (b1) < 12 non-Short videos on page 1 (5 after hide_shorts): fetches continuations
        // until reaching >= 12 items (5 + 4 + 5 = 14) and stops before CONT_SPARSE_3.
        recorded.lock().clear();
        mode.store(1, Ordering::SeqCst);
        let backfilled = client.home_feed(true).await.expect("backfilled home_feed");
        let backfilled_count: usize = backfilled.sections.iter().map(|s| s.items.len()).sum();
        assert_eq!(backfilled_count, 14);
        assert_eq!(backfilled.continuation.as_deref(), Some("CONT_SPARSE_3"));
        {
            let calls = recorded.lock();
            assert_eq!(calls.len(), 3);
            assert!(calls[0].1.contains("\"browseId\":\"FEwhat_to_watch\""));
            assert!(calls[1].1.contains("\"continuation\":\"CONT_SPARSE_1\""));
            assert!(calls[2].1.contains("\"continuation\":\"CONT_SPARSE_2\""));
        }

        // (b2) < 12 items and continuation runs out of tokens: stops cleanly with continuation = None.
        recorded.lock().clear();
        mode.store(2, Ordering::SeqCst);
        let exhausted = client.home_feed(true).await.expect("exhausted home_feed");
        let exhausted_count: usize = exhausted.sections.iter().map(|s| s.items.len()).sum();
        assert_eq!(exhausted_count, 7);
        assert_eq!(exhausted.continuation, None);
        assert_eq!(recorded.lock().len(), 2);

        server.abort();
    }
}
