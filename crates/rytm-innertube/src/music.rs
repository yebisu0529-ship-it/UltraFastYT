//! YouTube Music `WEB_REMIX` InnerTube client.
//!
//! Wraps the `https://music.youtube.com/youtubei/v1/{browse,search,next}`
//! endpoints and extracts `MusicHomeData`, `MusicChartsData`,
//! `MusicSearchResults`, radio queues and playlists with defensive,
//! panic-free JSON walkers. Every `parse_*` function is pure, so unit tests
//! exercise the parsing without network access.

use std::collections::HashSet;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rytm_core::{
    AccountStatus, MediaSource, MusicChartsData, MusicHomeData, MusicHomeSection,
    MusicSearchResults, MusicShelfPlaylist, Track,
};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::error::{InnerTubeError, Result};
use crate::util::{
    best_thumbnail_url, collect_by_keys, innertube_post, is_time_like, parse_hms_to_ms,
    runs_text, split_bullet, walk, DESKTOP_UA, split_locale,
};

const API_BASE: &str = "https://music.youtube.com/youtubei/v1";
const API_KEY: &str = "AIzaSyC9XL3ZjWddXya6X74dJoCTL-WEYFDNX30";
const CLIENT_NAME: &str = "WEB_REMIX";
const CLIENT_VERSION: &str = "1.20250609.01.00";
/// InnerTube numeric client index for WEB_REMIX.
const CLIENT_INDEX: &str = "67";
/// Auth / header origin for every `WEB_REMIX` request.
const ORIGIN: &str = "https://music.youtube.com";

/// A playlist returned by the YouTube Music browse endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePlaylist {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub cover_url: Option<String>,
    pub tracks: Vec<Track>,
}

const CURATED_MIX_QUERIES: &[&str] = &[
    "popular mix",
    "night drive mix",
    "city pop mix",
    "deep focus mix",
    "acoustic chill mix",
    "late night jazz mix",
    "indie gems mix",
    "high energy workout mix",
];

/// YouTube Music `WEB_REMIX` client.
#[derive(Debug, Clone)]
pub struct MusicClient {
    http: reqwest::Client,
    hl: String,
    gl: String,
    /// Live sign-in slot; shared with the other rytm clients when wired
    /// through [`crate::client::InnerTubeClient`].
    auth: SharedAuth,
}

impl MusicClient {
    /// Build a client; `locale` may be `en`, `en-US`, `de-AT`, ...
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
                "originalUrl": "https://music.youtube.com/",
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
        let _ = h.insert("Referer", HeaderValue::from_static("https://music.youtube.com/"));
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

    /// Home page (`browseId: FEmusic_home`).
    pub async fn home(&self) -> Result<MusicHomeData> {
        let root = self
            .post("browse", json!({ "browseId": "FEmusic_home" }))
            .await?;
        Ok(parse_home_response(&root))
    }

    /// Charts page (`browseId: FEmusic_charts`). The country is passed
    /// best-effort; the response shape decides what is actually available.
    pub async fn charts(&self, country: &str) -> Result<MusicChartsData> {
        let mut body = json!({ "browseId": "FEmusic_charts" });
        let c = country.trim();
        if !c.is_empty() {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("country".to_string(), json!(c.to_uppercase()));
            }
        }
        let root = self.post("browse", body).await?;
        Ok(parse_charts_response(&root))
    }

    /// Full search across songs, videos, albums and playlists.
    pub async fn search(&self, query: &str) -> Result<MusicSearchResults> {
        let root = self.post("search", json!({ "query": query })).await?;
        let mut out = parse_search_response(&root);
        out.query = query.to_string();
        Ok(out)
    }

    /// Start radio for a video (`/next` with the `RD` playlist id).
    pub async fn radio(&self, video_id: &str) -> Result<Vec<Track>> {
        let video_id = video_id.trim();
        let root = self
            .post(
                "next",
                json!({
                    "videoId": video_id,
                    "playlistId": format!("RD{video_id}"),
                }),
            )
            .await?;
        Ok(parse_radio_response(&root))
    }

    /// Fetch a playlist by id (`VL` browse id).
    pub async fn playlist(&self, playlist_id: &str) -> Result<RemotePlaylist> {
        let id = playlist_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty playlist id".into()));
        }
        let browse_id = if id.starts_with("VL") {
            id.to_string()
        } else {
            format!("VL{id}")
        };
        let root = self.post("browse", json!({ "browseId": browse_id })).await?;
        Ok(parse_playlist_response(&root, id))
    }

    /// Signed-in account summary from `account/account_menu`.
    ///
    /// Returns [`AccountStatus::default`] (signed out, `auth_source: "none"`)
    /// when no session is loaded or the response carries no
    /// `activeAccountHeaderRenderer`.
    pub async fn account_menu(&self) -> Result<AccountStatus> {
        if !self.is_authenticated() {
            return Ok(AccountStatus::default());
        }
        let root = self.post("account/account_menu", json!({})).await?;
        Ok(parse_account_menu(&root))
    }

    /// Tracks the signed-in user liked on YouTube Music. Tries the
    /// `FEmusic_liked_videos` library shelf first, falling back to
    /// `FEmusic_liked_playlists` and the auto-playlist `VLLM` when a source
    /// comes back empty.
    pub async fn library_liked(&self) -> Result<Vec<Track>> {
        const CANDIDATES: [&str; 3] = ["FEmusic_liked_videos", "FEmusic_liked_playlists", "VLLM"];
        let mut last_err: Option<InnerTubeError> = None;
        for browse_id in CANDIDATES {
            match self.post("browse", json!({ "browseId": browse_id })).await {
                Ok(root) => {
                    let tracks = parse_library_tracks(&root);
                    if !tracks.is_empty() {
                        return Ok(tracks);
                    }
                }
                Err(e) => {
                    tracing::warn!(browse_id, error = %e, "liked-music browse failed");
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }

    /// Playlists saved or created by the signed-in user
    /// (`browseId: FEmusic_liked_playlists`).
    pub async fn library_playlists(&self) -> Result<Vec<MusicShelfPlaylist>> {
        let root = self
            .post("browse", json!({ "browseId": "FEmusic_liked_playlists" }))
            .await?;
        Ok(parse_library_playlists(&root))
    }

    /// Recently played history for the signed-in user
    /// (`browseId: FEmusic_history`).
    pub async fn library_history(&self) -> Result<Vec<Track>> {
        let root = self
            .post("browse", json!({ "browseId": "FEmusic_history" }))
            .await?;
        Ok(parse_library_tracks(&root))
    }

    /// Like / unlike one video on the signed-in account
    /// (`like/like` or `like/removelike`).
    pub async fn set_like_status(&self, video_id: &str, liked: bool) -> Result<()> {
        let video_id = video_id.trim();
        if video_id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        self.post(endpoint, json!({ "target": { "videoId": video_id } }))
            .await?;
        Ok(())
    }

    /// Discover mix & playlist collections from `FEmusic_explore`,
    /// `FEmusic_moods_and_genres` (`FEmusic_moods_and_genres_category`), and
    /// curated mix searches, deduplicated by playlist ID.
    pub async fn explore_mixes(&self, mood: Option<&str>) -> Result<Vec<MusicShelfPlaylist>> {
        let mood_filter = mood
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(|m| m.to_ascii_lowercase());

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut any_ok = false;
        let mut last_err: Option<InnerTubeError> = None;

        if let Some(ref req_mood) = mood_filter {
            let genres_fut = self.post("browse", json!({ "browseId": "FEmusic_moods_and_genres" }));
            let search_query = if req_mood.contains("mix") {
                req_mood.clone()
            } else {
                format!("{req_mood} mix")
            };
            let search_fut = self.search(&search_query);
            let (genres_res, search_res) = tokio::join!(genres_fut, search_fut);

            if let Ok(genres_root) = genres_res {
                any_ok = true;
                let categories = parse_mood_category_endpoints(&genres_root);
                let matching: Vec<_> = categories
                    .into_iter()
                    .filter(|(label, _, _)| {
                        let l = label.to_ascii_lowercase();
                        l.contains(req_mood) || req_mood.contains(&l)
                    })
                    .take(2)
                    .collect();

                let mut cat_set = tokio::task::JoinSet::new();
                for (_, browse_id, params) in matching {
                    let client = self.clone();
                    cat_set.spawn(async move {
                        let mut body = json!({ "browseId": browse_id });
                        if let Some(p) = params {
                            if let Some(obj) = body.as_object_mut() {
                                obj.insert("params".to_string(), json!(p));
                            }
                        }
                        client.post("browse", body).await
                    });
                }
                while let Some(joined) = cat_set.join_next().await {
                    if let Ok(Ok(cat_root)) = joined {
                        any_ok = true;
                        push_unique_mixes(&mut out, &mut seen, parse_explore_mixes(&cat_root));
                    }
                }
            } else if let Err(e) = genres_res {
                last_err = Some(e);
            }

            match search_res {
                Ok(res) => {
                    any_ok = true;
                    push_unique_mixes(&mut out, &mut seen, filter_mix_playlists(res.playlists));
                }
                Err(e) => last_err = Some(e),
            }

            for q in CURATED_MIX_QUERIES {
                if q.contains(req_mood.as_str()) {
                    if let Ok(res) = self.search(q).await {
                        any_ok = true;
                        push_unique_mixes(&mut out, &mut seen, filter_mix_playlists(res.playlists));
                    }
                }
            }
        } else {
            let explore_fut = self.post("browse", json!({ "browseId": "FEmusic_explore" }));
            let moods_fut = self.post("browse", json!({ "browseId": "FEmusic_moods_and_genres" }));

            let mut search_set: tokio::task::JoinSet<(usize, Result<MusicSearchResults>)> =
                tokio::task::JoinSet::new();
            for (idx, &q) in CURATED_MIX_QUERIES.iter().enumerate() {
                let client = self.clone();
                search_set.spawn(async move { (idx, client.search(q).await) });
            }

            let (explore_res, moods_res) = tokio::join!(explore_fut, moods_fut);
            match explore_res {
                Ok(root) => {
                    any_ok = true;
                    push_unique_mixes(&mut out, &mut seen, parse_explore_mixes(&root));
                }
                Err(e) => last_err = Some(e),
            }

            // Pick a couple of mood categories when `FEmusic_moods_and_genres` succeeds.
            if let Ok(moods_root) = moods_res {
                any_ok = true;
                let cats = parse_mood_category_endpoints(&moods_root);
                let mut cat_set = tokio::task::JoinSet::new();
                for (_, browse_id, params) in cats.into_iter().take(2) {
                    let client = self.clone();
                    cat_set.spawn(async move {
                        let mut body = json!({ "browseId": browse_id });
                        if let Some(p) = params {
                            if let Some(obj) = body.as_object_mut() {
                                obj.insert("params".to_string(), json!(p));
                            }
                        }
                        client.post("browse", body).await
                    });
                }
                while let Some(joined) = cat_set.join_next().await {
                    if let Ok(Ok(cat_root)) = joined {
                        push_unique_mixes(&mut out, &mut seen, parse_explore_mixes(&cat_root));
                    }
                }
            } else if let Err(e) = moods_res {
                last_err = Some(e);
            }

            let mut ordered_results: Vec<(usize, Vec<MusicShelfPlaylist>)> = Vec::new();
            while let Some(joined) = search_set.join_next().await {
                if let Ok((idx, Ok(res))) = joined {
                    any_ok = true;
                    ordered_results.push((idx, filter_mix_playlists(res.playlists)));
                } else if let Ok((_, Err(e))) = joined {
                    last_err = Some(e);
                }
            }
            ordered_results.sort_by_key(|(idx, _)| *idx);
            for (_, pls) in ordered_results {
                push_unique_mixes(&mut out, &mut seen, pls);
            }
        }

        if !any_ok {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Pure response parsing (unit-testable without network)
// ---------------------------------------------------------------------------

/// Parse the `FEmusic_home` browse response.
pub fn parse_home_response(root: &Value) -> MusicHomeData {
    let mut data = MusicHomeData::default();
    let mut shelves = Vec::new();
    collect_by_keys(
        root,
        &["musicShelfRenderer", "musicCarouselShelfRenderer"],
        &mut shelves,
    );
    for shelf in shelves {
        let title = shelf_title(shelf);
        let lower = title.to_lowercase();
        if lower.contains("quick pick")
            || title.contains("クイック")
            || title.contains("スピード")
        {
            for item in shelf_items(shelf) {
                if let Some(t) = track_from_item(item) {
                    data.quick_picks.push(t);
                }
            }
            continue;
        }
        let mut section_tracks: Vec<Track> = Vec::new();
        for item in shelf_items(shelf) {
            if let Some(t) = track_from_item(item) {
                section_tracks.push(t);
            } else if let Some(p) = playlist_from_item(item) {
                data.featured_playlists.push(p);
            }
        }
        if !section_tracks.is_empty() {
            data.sections.push(MusicHomeSection {
                title,
                items: section_tracks,
            });
        }
    }
    if data.quick_picks.is_empty() {
        if let Some(first_sec) = data.sections.first() {
            data.quick_picks = first_sec.items.iter().take(12).cloned().collect();
        }
    }
    data
}

/// Parse the `FEmusic_charts` browse response.
pub fn parse_charts_response(root: &Value) -> MusicChartsData {
    let mut data = MusicChartsData::default();
    data.country = root
        .get("countryCode")
        .or_else(|| root.get("country"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let mut shelves = Vec::new();
    collect_by_keys(
        root,
        &["musicShelfRenderer", "musicCarouselShelfRenderer"],
        &mut shelves,
    );
    for shelf in shelves {
        let title = shelf_title(shelf);
        let lower = title.to_lowercase();
        let tracks: Vec<Track> = shelf_items(shelf).into_iter().filter_map(track_from_item).collect();
        if tracks.is_empty() {
            continue;
        }
        if lower.contains("trend")
            || lower.contains("video")
            || title.contains("急上昇")
            || title.contains("ビデオ")
            || title.contains("動画")
        {
            data.trending_videos.extend(tracks);
        } else if lower.contains("top")
            || lower.contains("song")
            || title.contains("トップ")
            || title.contains("人気")
            || title.contains("ランキング")
            || data.top_tracks.is_empty()
        {
            data.top_tracks.extend(tracks);
        }
    }

    let mut buttons = Vec::new();
    collect_by_keys(root, &["musicNavigationButtonRenderer"], &mut buttons);
    for b in buttons {
        let t = walk(b, &["buttonText", "runs", "0", "text"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !t.is_empty() && !data.genres.contains(&t) {
            data.genres.push(t);
        }
    }
    data
}

/// Parse a search response into tracks and playlists.
pub fn parse_search_response(root: &Value) -> MusicSearchResults {
    let mut out = MusicSearchResults::default();
    out.query = root
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let mut shelves = Vec::new();
    collect_by_keys(
        root,
        &[
            "musicShelfRenderer",
            "musicPlaylistShelfRenderer",
            "musicCarouselShelfRenderer",
            "musicCardShelfRenderer",
            "itemSectionRenderer",
        ],
        &mut shelves,
    );
    let mut seen_track_ids = std::collections::HashSet::new();
    let mut seen_playlist_ids = std::collections::HashSet::new();
    for shelf in shelves {
        for item in shelf_items(shelf) {
            if let Some(t) = track_from_item(item) {
                if seen_track_ids.insert(t.id.clone()) {
                    out.tracks.push(t);
                }
            } else if let Some(p) = playlist_from_item(item) {
                if seen_playlist_ids.insert(p.id.clone()) {
                    out.playlists.push(p);
                }
            }
        }
    }
    out
}

/// Parse a `/next` radio response into its queued tracks.
pub fn parse_radio_response(root: &Value) -> Vec<Track> {
    let mut renderers = Vec::new();
    collect_by_keys(root, &["playlistPanelVideoRenderer"], &mut renderers);
    renderers.into_iter().filter_map(track_from_panel_video).collect()
}

/// Parse a `VL...` playlist browse response.
pub fn parse_playlist_response(root: &Value, playlist_id: &str) -> RemotePlaylist {
    let mut out = RemotePlaylist {
        id: playlist_id.trim().to_string(),
        ..RemotePlaylist::default()
    };
    out.title = header_title(root);
    let subtitle_parts = header_subtitle_parts(root);
    out.author = subtitle_parts.get(1).cloned().filter(|s| !s.is_empty());
    out.description = playlist_description(root).filter(|s| !s.is_empty());
    out.cover_url = header_thumbnail(root);

    let mut items = Vec::new();
    collect_by_keys(root, &["musicResponsiveListItemRenderer"], &mut items);
    out.tracks = items.into_iter().filter_map(track_from_list_item).collect();
    out
}

/// Parse the `account/account_menu` response into an [`AccountStatus`].
///
/// A response without an `activeAccountHeaderRenderer` (signed out, or an
/// unexpected shape) yields the default status: `signed_in: false`,
/// `auth_source: "none"`.
pub fn parse_account_menu(root: &Value) -> AccountStatus {
    let mut headers = Vec::new();
    collect_by_keys(root, &["activeAccountHeaderRenderer"], &mut headers);
    let Some(header) = headers.first() else {
        return AccountStatus::default();
    };
    AccountStatus {
        signed_in: true,
        name: header_text(header, "accountName"),
        handle: header_text(header, "channelHandle"),
        email: header_text(header, "email"),
        avatar_url: header.get("accountPhoto").and_then(best_thumbnail_url),
        is_premium: menu_flags_premium(root),
        auth_source: "innertube".to_string(),
    }
}

/// `simpleText` / `runs` text under one named field of the account header.
fn header_text(header: &Value, field: &str) -> Option<String> {
    header
        .get(field)
        .map(runs_text)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Premium markers on the account menu; upsell phrasing that free accounts
/// also show ("Get YouTube Premium", "Try Music Premium", ...) is ignored.
fn menu_flags_premium(root: &Value) -> bool {
    const PREMIUM_MARKERS: [&str; 2] = ["YouTube Premium", "Music Premium"];
    fn scan(v: &Value) -> bool {
        match v {
            Value::Object(map) => map.iter().any(|(_, value)| {
                if let Some(text) = value.as_str() {
                    let lower = text.trim_start().to_ascii_lowercase();
                    let upsell = lower.starts_with("get ")
                        || lower.starts_with("try ")
                        || lower.starts_with("upgrade")
                        || lower.starts_with("learn more");
                    if !upsell
                        && PREMIUM_MARKERS.iter().any(|m| text.contains(m))
                    {
                        return true;
                    }
                }
                scan(value)
            }),
            Value::Array(arr) => arr.iter().any(scan),
            _ => false,
        }
    }
    scan(root)
}

/// Every track-like item in a library browse response
/// (liked music, listening history). Duplicated ids collapse.
pub fn parse_library_tracks(root: &Value) -> Vec<Track> {
    let mut items = Vec::new();
    collect_by_keys(
        root,
        &[
            "musicResponsiveListItemRenderer",
            "musicTwoRowItemRenderer",
            "musicMultiRowListItemRenderer",
        ],
        &mut items,
    );
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter_map(track_from_item)
        .filter(|t| seen.insert(t.id.clone()))
        .collect()
}

/// Every playlist-like card in a library browse response
/// (saved / created playlists). Duplicated ids collapse.
pub fn parse_library_playlists(root: &Value) -> Vec<MusicShelfPlaylist> {
    let mut items = Vec::new();
    collect_by_keys(
        root,
        &[
            "musicResponsiveListItemRenderer",
            "musicTwoRowItemRenderer",
            "musicMultiRowListItemRenderer",
        ],
        &mut items,
    );
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter_map(playlist_from_item)
        .filter(|p| seen.insert(p.id.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// Item mapping
// ---------------------------------------------------------------------------

/// Map any shelf item (two-row or responsive list) to a [`Track`].
pub fn track_from_item(v: &Value) -> Option<Track> {
    track_from_two_row(v).or_else(|| track_from_list_item(v))
}

/// Extract a `videoId` from a `musicTwoRowItemRenderer` or `musicResponsiveListItemRenderer`.
fn extract_video_id(v: &Value) -> Option<String> {
    walk(v, &["navigationEndpoint", "watchEndpoint", "videoId"])
        .or_else(|| walk(v, &["playlistItemData", "videoId"]))
        .or_else(|| {
            walk(
                v,
                &[
                    "overlay",
                    "musicItemThumbnailOverlayRenderer",
                    "content",
                    "musicPlayButtonRenderer",
                    "playNavigationEndpoint",
                    "watchEndpoint",
                    "videoId",
                ],
            )
        })
        .or_else(|| {
            walk(
                v,
                &[
                    "flexColumns",
                    "0",
                    "musicResponsiveListItemFlexColumnRenderer",
                    "text",
                    "runs",
                    "0",
                    "navigationEndpoint",
                    "watchEndpoint",
                    "videoId",
                ],
            )
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn is_noise_meta_token(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() || is_time_like(t) {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "song" | "video" | "album" | "playlist" | "episode" | "artist" | "single" | "ep"
    ) || matches!(
        t,
        "曲" | "動画" | "アルバム" | "プレイリスト" | "エピソード" | "アーティスト" | "シングル"
    ) {
        return true;
    }
    lower.ends_with("views")
        || lower.ends_with(" view")
        || lower.ends_with("plays")
        || lower.ends_with(" play")
        || t.starts_with("再生回数")
        || t.contains("万 回")
        || t.contains("億 回")
        || t.contains("回視聴")
        || t.contains("回再生")
}

fn artist_from_play_accessibility(v: &Value, title: &str) -> String {
    let label = walk(
        v,
        &[
            "overlay",
            "musicItemThumbnailOverlayRenderer",
            "content",
            "musicPlayButtonRenderer",
            "accessibilityPlayData",
            "accessibilityData",
            "label",
        ],
    )
    .and_then(Value::as_str)
    .unwrap_or("")
    .trim();
    if label.is_empty() {
        return String::new();
    }
    let no_prefix = label
        .strip_prefix("Play ")
        .or_else(|| label.strip_prefix("Resume "))
        .unwrap_or(label);
    let trimmed = no_prefix
        .strip_suffix(" を再生")
        .or_else(|| no_prefix.strip_suffix(" を一時停止"))
        .unwrap_or(no_prefix)
        .trim();
    if let Some((left, right)) = trimmed.split_once(" - ") {
        if left.trim() == title && !right.trim().is_empty() {
            return right.trim().to_string();
        }
        if !right.trim().is_empty() && left.trim().contains(title) {
            return right.trim().to_string();
        }
    }
    String::new()
}

/// Map a `musicTwoRowItemRenderer` (home / carousel card) to a [`Track`].
pub fn track_from_two_row(v: &Value) -> Option<Track> {
    let video_id = extract_video_id(v)?;
    let title = v.get("title").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let parts: Vec<String> = walk(v, &["subtitle", "runs"])
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty() && *t != "•" && *t != "·" && !is_noise_meta_token(t))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let artist = parts.first().cloned().unwrap_or_default();
    let album = parts.get(1).cloned();

    let thumb = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));

    Some(Track {
        id: video_id,
        title,
        artist,
        album,
        thumbnail_url: thumb,
        is_explicit: item_is_explicit(v),
        source: MediaSource::YouTubeMusic,
        ..Track::default()
    })
}

/// Map a `musicResponsiveListItemRenderer` (search / playlist row) to a [`Track`].
pub fn track_from_list_item(v: &Value) -> Option<Track> {
    let video_id = extract_video_id(v)?;
    let title = flex_text(v, 0);
    if title.is_empty() {
        return None;
    }

    let n_flex = flex_count(v);
    let mut meta_tokens: Vec<String> = Vec::new();
    for i in 1..n_flex {
        let col = flex_text(v, i);
        for part in col.split(['•', '·']).map(str::trim) {
            if !is_noise_meta_token(part) {
                meta_tokens.push(part.to_string());
            }
        }
    }

    let mut artist = meta_tokens
        .first()
        .cloned()
        .map(|s| s.strip_suffix(" - Topic").unwrap_or(&s).to_string())
        .unwrap_or_default();
    if artist.is_empty() {
        artist = artist_from_play_accessibility(v, &title);
    }
    let album = meta_tokens.get(1).cloned().unwrap_or_default();

    let artist_id = run_browse_id(v, 1, |id| id.starts_with("UC"));
    let album_id = run_browse_id_any(v, 1..n_flex, |id| {
        id.starts_with("MPRE") || id.starts_with("OLAK")
    });

    let thumb = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));

    Some(Track {
        id: video_id,
        title,
        artist,
        artist_id,
        album: (!album.is_empty()).then_some(album),
        album_id,
        duration_ms: duration_from_item(v),
        thumbnail_url: thumb,
        is_explicit: item_is_explicit(v),
        source: MediaSource::YouTubeMusic,
        ..Track::default()
    })
}

/// Map a `playlistPanelVideoRenderer` (radio queue entry) to a [`Track`].
pub fn track_from_panel_video(v: &Value) -> Option<Track> {
    let video_id = walk(v, &["navigationEndpoint", "watchEndpoint", "videoId"])
        .or_else(|| v.get("videoId"))
        .and_then(Value::as_str)?
        .to_string();
    let title = v.get("title").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let byline = v
        .get("longBylineText")
        .map(runs_text)
        .filter(|s| !s.is_empty())
        .or_else(|| v.get("shortBylineText").map(runs_text).filter(|s| !s.is_empty()))
        .unwrap_or_default();
    let (artist, _album) = split_bullet(&byline);
    let duration_ms = v
        .get("lengthText")
        .map(runs_text)
        .and_then(|s| parse_hms_to_ms(s.trim()))
        .unwrap_or(0);
    let thumb = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));

    Some(Track {
        id: video_id,
        title,
        artist,
        duration_ms,
        thumbnail_url: thumb,
        is_explicit: item_is_explicit(v),
        source: MediaSource::YouTubeMusic,
        ..Track::default()
    })
}

/// Parse `FEmusic_explore` / `FEmusic_moods_and_genres_category` responses
/// into playable mix/playlist cards (`VL`/`PL`/`RD`/`OLAK` IDs).
pub fn parse_explore_mixes(root: &Value) -> Vec<MusicShelfPlaylist> {
    let mut items = Vec::new();
    collect_by_keys(
        root,
        &["musicTwoRowItemRenderer", "musicResponsiveListItemRenderer"],
        &mut items,
    );
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if let Some(pl) = mix_playlist_from_item(item) {
            let key = normalize_playlist_dedup_key(&pl.id);
            if seen.insert(key) {
                out.push(pl);
            }
        }
    }
    out
}

/// Extract `(label, browseId, params)` mood/genre tiles from
/// `FEmusic_moods_and_genres` (`musicNavigationButtonRenderer`).
pub fn parse_mood_category_endpoints(root: &Value) -> Vec<(String, String, Option<String>)> {
    let mut buttons = Vec::new();
    collect_by_keys(root, &["musicNavigationButtonRenderer"], &mut buttons);
    let mut out = Vec::new();
    for btn in buttons {
        let label = btn
            .get("buttonText")
            .map(runs_text)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let Some(browse_id) = walk(btn, &["clickCommand", "browseEndpoint", "browseId"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let params = walk(btn, &["clickCommand", "browseEndpoint", "params"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        if !label.is_empty() {
            out.push((label, browse_id.to_string(), params));
        }
    }
    out
}

fn is_playable_mix_id(id: &str) -> bool {
    id.starts_with("VL") || id.starts_with("PL") || id.starts_with("RD") || id.starts_with("OLAK")
}

fn normalize_playlist_dedup_key(id: &str) -> String {
    id.strip_prefix("VL").unwrap_or(id).to_string()
}

fn filter_mix_playlists(playlists: Vec<MusicShelfPlaylist>) -> Vec<MusicShelfPlaylist> {
    playlists
        .into_iter()
        .filter(|p| is_playable_mix_id(&p.id))
        .collect()
}

fn push_unique_mixes(
    out: &mut Vec<MusicShelfPlaylist>,
    seen: &mut HashSet<String>,
    items: Vec<MusicShelfPlaylist>,
) {
    for item in items {
        if item.id.trim().is_empty() || item.title.trim().is_empty() {
            continue;
        }
        let key = normalize_playlist_dedup_key(&item.id);
        if seen.insert(key) {
            out.push(item);
        }
    }
}

fn mix_playlist_from_item(v: &Value) -> Option<MusicShelfPlaylist> {
    if let Some(id) = walk(v, &["navigationEndpoint", "browseEndpoint", "browseId"])
        .or_else(|| walk(v, &["navigationEndpoint", "watchPlaylistEndpoint", "playlistId"]))
        .and_then(Value::as_str)
        .filter(|id| is_playable_mix_id(id))
    {
        let title = v
            .get("title")
            .map(runs_text)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| flex_text(v, 0));
        if title.trim().is_empty() {
            return None;
        }
        let subtitle = v
            .get("subtitle")
            .map(runs_text)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let f = flex_text(v, 1);
                (!f.trim().is_empty()).then_some(f)
            });
        return Some(MusicShelfPlaylist {
            id: id.to_string(),
            title: title.trim().to_string(),
            subtitle,
            thumbnail_url: best_thumbnail_url(v).unwrap_or_default(),
        });
    }
    playlist_from_list_item(v).filter(|p| is_playable_mix_id(&p.id))
}

/// Map any shelf item to a playlist / album card.
pub fn playlist_from_item(v: &Value) -> Option<MusicShelfPlaylist> {
    playlist_from_two_row(v).or_else(|| playlist_from_list_item(v))
}

fn playlist_from_two_row(v: &Value) -> Option<MusicShelfPlaylist> {
    let browse_id = walk(v, &["navigationEndpoint", "browseEndpoint", "browseId"])
        .and_then(Value::as_str)?;
    if browse_id.starts_with("UC") {
        return None;
    }
    let title = v.get("title").map(runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let subtitle = walk(v, &["subtitle", "runs", "0", "text"])
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(MusicShelfPlaylist {
        id: browse_id.to_string(),
        title,
        subtitle: (!subtitle.is_empty()).then_some(subtitle),
        thumbnail_url: best_thumbnail_url(v).unwrap_or_default(),
    })
}

fn playlist_from_list_item(v: &Value) -> Option<MusicShelfPlaylist> {
    let browse_id = walk(v, &["navigationEndpoint", "browseEndpoint", "browseId"])
        .or_else(|| {
            walk(
                v,
                &[
                    "flexColumns",
                    "0",
                    "musicResponsiveListItemFlexColumnRenderer",
                    "text",
                    "runs",
                    "0",
                    "navigationEndpoint",
                    "browseEndpoint",
                    "browseId",
                ],
            )
        })
        .and_then(Value::as_str)?;
    if browse_id.starts_with("UC") {
        return None;
    }
    let title = flex_text(v, 0);
    if title.is_empty() {
        return None;
    }
    let subtitle = flex_text(v, 1);
    Some(MusicShelfPlaylist {
        id: browse_id.to_string(),
        title,
        subtitle: (!subtitle.is_empty()).then_some(subtitle),
        thumbnail_url: best_thumbnail_url(v).unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn shelf_title(shelf: &Value) -> String {
    const PATHS: &[&[&str]] = &[
        &["header", "musicCarouselShelfBasicHeaderRenderer", "title"],
        &["header", "musicResponsiveHeaderRenderer", "title"],
        &["header", "musicDetailHeaderRenderer", "title"],
        &["title"],
    ];
    for p in PATHS {
        if let Some(v) = walk(shelf, p) {
            let t = runs_text(v);
            if !t.is_empty() {
                return t;
            }
        }
    }
    String::new()
}

fn shelf_items<'a>(shelf: &'a Value) -> Vec<&'a Value> {
    let mut items = Vec::new();
    collect_by_keys(
        shelf,
        &[
            "musicResponsiveListItemRenderer",
            "musicTwoRowItemRenderer",
            "musicMultiRowListItemRenderer",
        ],
        &mut items,
    );
    items
}

fn header_title(root: &Value) -> String {
    const PATHS: &[&[&str]] = &[
        &["header", "musicDetailHeaderRenderer", "title"],
        &["header", "musicImmersiveHeaderRenderer", "title"],
        &["header", "musicResponsiveHeaderRenderer", "title"],
    ];
    for p in PATHS {
        if let Some(v) = walk(root, p) {
            let t = runs_text(v);
            if !t.is_empty() {
                return t;
            }
        }
    }
    String::new()
}

fn header_subtitle_parts(root: &Value) -> Vec<String> {
    for key in ["musicDetailHeaderRenderer", "musicImmersiveHeaderRenderer"] {
        if let Some(runs) = walk(root, &["header", key, "subtitle", "runs"])
            .and_then(Value::as_array)
        {
            let parts: Vec<String> = runs
                .iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty() && *t != "•" && *t != "·")
                .map(str::to_string)
                .collect();
            if !parts.is_empty() {
                return parts;
            }
        }
    }
    Vec::new()
}

fn playlist_description(root: &Value) -> Option<String> {
    if let Some(v) = walk(
        root,
        &[
            "header",
            "musicDetailHeaderRenderer",
            "description",
            "musicDescriptionShelfRenderer",
            "description",
        ],
    ) {
        let t = runs_text(v);
        if !t.is_empty() {
            return Some(t);
        }
    }
    root.pointer("/microformat/microformatDataRenderer/description")
        .and_then(Value::as_str)
        .map(String::from)
}

fn header_thumbnail(root: &Value) -> Option<String> {
    for key in [
        "musicDetailHeaderRenderer",
        "musicImmersiveHeaderRenderer",
        "musicResponsiveHeaderRenderer",
    ] {
        if let Some(v) = walk(
            root,
            &["header", key, "thumbnail", "musicThumbnailRenderer", "thumbnail", "thumbnails"],
        ) {
            if let Some(u) = best_thumbnail_url(v) {
                return Some(u);
            }
        }
    }
    None
}

fn flex_count(v: &Value) -> usize {
    v.get("flexColumns")
        .and_then(Value::as_array)
        .map_or(0, |a| a.len())
}

fn flex_text(item: &Value, idx: usize) -> String {
    let Some(cols) = item.get("flexColumns").and_then(Value::as_array) else {
        return String::new();
    };
    let Some(col) = cols.get(idx) else {
        return String::new();
    };
    let Some(text) = walk(col, &["musicResponsiveListItemFlexColumnRenderer", "text"]) else {
        return String::new();
    };
    runs_text(text)
}

fn fixed_text(item: &Value, idx: usize) -> Option<String> {
    let cols = item.get("fixedColumns")?.as_array()?;
    let col = cols.get(idx)?;
    let text = walk(col, &["musicResponsiveListItemFixedColumnRenderer", "text"])?;
    Some(runs_text(text))
}

/// Duration from the fixed column, falling back to the last time-like flex token.
fn duration_from_item(v: &Value) -> u64 {
    if let Some(ms) = fixed_text(v, 0).and_then(|t| parse_hms_to_ms(&t)) {
        return ms;
    }
    let n = flex_count(v);
    for i in (0..n).rev() {
        let t = flex_text(v, i);
        for part in t.split(['•', '·']).rev().map(str::trim) {
            if is_time_like(part) {
                if let Some(ms) = parse_hms_to_ms(part) {
                    return ms;
                }
            }
        }
    }
    0
}

fn run_browse_id(
    item: &Value,
    flex_idx: usize,
    predicate: impl Fn(&str) -> bool,
) -> Option<String> {
    let cols = item.get("flexColumns")?.as_array()?;
    let col = cols.get(flex_idx)?;
    let runs = walk(col, &["musicResponsiveListItemFlexColumnRenderer", "text", "runs"])?
        .as_array()?;
    for run in runs {
        if let Some(id) = walk(run, &["navigationEndpoint", "browseEndpoint", "browseId"])
            .and_then(Value::as_str)
            .filter(|id| predicate(id))
        {
            return Some(id.to_string());
        }
    }
    None
}

fn run_browse_id_any(
    item: &Value,
    range: std::ops::Range<usize>,
    predicate: impl Fn(&str) -> bool,
) -> Option<String> {
    for idx in range {
        if let Some(found) = run_browse_id(item, idx, &predicate) {
            return Some(found);
        }
    }
    None
}

fn item_is_explicit(v: &Value) -> bool {
    let Some(arr) = v.get("badges").and_then(Value::as_array) else {
        return false;
    };
    arr.iter().any(|b| {
        walk(b, &["musicInlineBadgeRenderer", "icon", "iconType"])
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("EXPLICIT"))
            || walk(b, &["iconBadgeRenderer", "icon", "iconType"])
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("EXPLICIT"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_song_results() {
        let root = json!({
            "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Songs" } ] },
                        "contents": [
                            { "musicResponsiveListItemRenderer": {
                                "navigationEndpoint": { "watchEndpoint": { "videoId": "dQw4w9WgXcQ" } },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Never Gonna Give You Up" } ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Rick Astley" } ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Whenever You Need Somebody" } ] } } }
                                ],
                                "fixedColumns": [
                                    { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [ { "text": "3:33" } ] } } }
                                ],
                                "badges": [ { "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } } ],
                                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                                    { "url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/sddefault.jpg", "width": 640 },
                                    { "url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/maxresdefault.jpg", "width": 1280 }
                                ] } } }
                            } }
                        ]
                    } }
                ] } } } } ] } }
        });
        let out = parse_search_response(&root);
        assert_eq!(out.tracks.len(), 1);
        let t = &out.tracks[0];
        assert_eq!(t.id, "dQw4w9WgXcQ");
        assert_eq!(t.title, "Never Gonna Give You Up");
        assert_eq!(t.artist, "Rick Astley");
        assert_eq!(t.album.as_deref(), Some("Whenever You Need Somebody"));
        assert_eq!(t.duration_ms, 213_000);
        assert!(t.is_explicit);
        assert_eq!(
            t.thumbnail_url,
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/maxresdefault.jpg"
        );
        assert_eq!(t.source, MediaSource::YouTubeMusic);
    }

    #[test]
    fn parses_playlist_results() {
        let root = json!({
            "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Community playlists" } ] },
                        "contents": [
                            { "musicResponsiveListItemRenderer": {
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLrAXtmErZgOeiKm4sgNOknGvNjby966df" } },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Hits of the 80s" } ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Various Artists" } ] } } }
                                ],
                                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                                    { "url": "https://cover", "width": 256 }
                                ] } } }
                            } }
                        ]
                    } }
                ] } } } } ] } }
        });
        let out = parse_search_response(&root);
        assert!(out.tracks.is_empty());
        assert_eq!(out.playlists.len(), 1);
        let p = &out.playlists[0];
        assert_eq!(p.id, "VLPLrAXtmErZgOeiKm4sgNOknGvNjby966df");
        assert_eq!(p.title, "Hits of the 80s");
        assert_eq!(p.subtitle.as_deref(), Some("Various Artists"));
        assert_eq!(p.thumbnail_url, "https://cover");
    }

    #[test]
    fn parses_radio_queue() {
        let root = json!({
            "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
                "watchNextTabbedResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                    "musicQueueRenderer": { "content": { "playlistPanelRenderer": { "contents": [
                        { "playlistPanelVideoRenderer": {
                            "title": { "runs": [ { "text": "Song A" } ] },
                            "longBylineText": { "runs": [ { "text": "Artist A" } ] },
                            "lengthText": { "runs": [ { "text": "3:21" } ] },
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "aaaaaaaaaaa" } },
                            "thumbnailRenderer": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                                { "url": "https://thumb-a", "width": 200 }
                            ] } } }
                        } },
                        { "playlistPanelVideoRenderer": {
                            "title": { "runs": [ { "text": "Song B" } ] },
                            "shortBylineText": { "runs": [ { "text": "Artist B - Topic" } ] },
                            "lengthText": { "runs": [ { "text": "1:02:03" } ] },
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "bbbbbbbbbbb" } }
                        } }
                    ] } } }
                } } } ] } } } }
        });
        let tracks = parse_radio_response(&root);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].id, "aaaaaaaaaaa");
        assert_eq!(tracks[0].title, "Song A");
        assert_eq!(tracks[0].artist, "Artist A");
        assert_eq!(tracks[0].duration_ms, 201_000);
        assert_eq!(tracks[1].id, "bbbbbbbbbbb");
        assert_eq!(tracks[1].artist, "Artist B");
        assert_eq!(tracks[1].duration_ms, 3_723_000);
    }

    #[test]
    fn parses_playlist_browse() {
        let root = json!({
            "header": { "musicDetailHeaderRenderer": {
                "title": { "runs": [ { "text": "Daily Mix 1" } ] },
                "subtitle": { "runs": [
                    { "text": "Playlist" }, { "text": " • " },
                    { "text": "Mixed for you" }, { "text": " • " },
                    { "text": "30 songs" }
                ] },
                "description": { "musicDescriptionShelfRenderer": { "description": { "runs": [ { "text": "A mix of what you like" } ] } } },
                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://cover-xl", "width": 1200 }
                ] } } }
            } },
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicPlaylistShelfRenderer": { "contents": [
                        { "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "ccccccccccc" } },
                            "flexColumns": [
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Track C" } ] } } },
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Artist C • Album C" } ] } } }
                            ],
                            "fixedColumns": [
                                { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [ { "text": "4:10" } ] } } }
                            ]
                        } }
                    ] } }
                ] } } } } ] } }
        });
        let out = parse_playlist_response(&root, "RDAMVMccccccccccc");
        assert_eq!(out.id, "RDAMVMccccccccccc");
        assert_eq!(out.title, "Daily Mix 1");
        assert_eq!(out.author.as_deref(), Some("Mixed for you"));
        assert_eq!(out.description.as_deref(), Some("A mix of what you like"));
        assert_eq!(out.cover_url.as_deref(), Some("https://cover-xl"));
        assert_eq!(out.tracks.len(), 1);
        assert_eq!(out.tracks[0].title, "Track C");
        assert_eq!(out.tracks[0].artist, "Artist C");
        assert_eq!(out.tracks[0].album.as_deref(), Some("Album C"));
        assert_eq!(out.tracks[0].duration_ms, 250_000);
    }

    #[test]
    fn parses_home_shelves() {
        let two_row_song = json!({
            "musicTwoRowItemRenderer": {
                "title": { "runs": [ { "text": "Quick Song" } ] },
                "subtitle": { "runs": [ { "text": "Artist Q" }, { "text": " • " }, { "text": "Album Q" } ] },
                "navigationEndpoint": { "watchEndpoint": { "videoId": "qqqqqqqqqqq" } },
                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://quick", "width": 200 }
                ] } } }
            }
        });
        let two_row_playlist = json!({
            "musicTwoRowItemRenderer": {
                "title": { "runs": [ { "text": "Chill Mix" } ] },
                "subtitle": { "runs": [ { "text": "Playlist" } ] },
                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLchill123456" } },
                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://chill", "width": 200 }
                ] } } }
            }
        });
        let root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Quick picks" } ] },
                        "contents": [ two_row_song ]
                    } },
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "Featured playlists" } ] }
                        } },
                        "contents": [ two_row_playlist ]
                    } }
                ] } } } } ] } }
        });
        let data = parse_home_response(&root);
        assert_eq!(data.quick_picks.len(), 1);
        assert_eq!(data.quick_picks[0].id, "qqqqqqqqqqq");
        assert_eq!(data.quick_picks[0].artist, "Artist Q");
        assert_eq!(data.quick_picks[0].album.as_deref(), Some("Album Q"));
        assert!(data.sections.is_empty());
        assert_eq!(data.featured_playlists.len(), 1);
        assert_eq!(data.featured_playlists[0].title, "Chill Mix");
    }

    #[test]
    fn parses_home_sections() {
        let root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "Listen again" } ] }
                        } },
                        "contents": [ { "musicTwoRowItemRenderer": {
                            "title": { "runs": [ { "text": "Again Song" } ] },
                            "subtitle": { "runs": [ { "text": "Again Artist" } ] },
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "rrrrrrrrrrr" } }
                        } } ]
                    } }
                ] } } } } ] } }
        });
        let data = parse_home_response(&root);
        assert_eq!(data.sections.len(), 1);
        assert_eq!(data.sections[0].title, "Listen again");
        assert_eq!(data.sections[0].items.len(), 1);
        assert_eq!(data.sections[0].items[0].title, "Again Song");
    }

    #[test]
    fn parses_charts() {
        let root = json!({
            "countryCode": "US",
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Top songs" } ] },
                        "contents": [ { "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "ttttttttttt" } },
                            "flexColumns": [
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Top Hit" } ] } } },
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Top Artist" } ] } } }
                            ]
                        } } ]
                    } },
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Trending videos" } ] },
                        "contents": [ { "musicTwoRowItemRenderer": {
                            "title": { "runs": [ { "text": "Trend Clip" } ] },
                            "subtitle": { "runs": [ { "text": "Trend Artist" } ] },
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "vvvvvvvvvvv" } }
                        } } ]
                    } },
                    { "musicCarouselShelfRenderer": {
                        "contents": [ { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "Pop" } ] }
                        } }, { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "Rock" } ] }
                        } } ]
                    } }
                ] } } } } ] } }
        });
        let data = parse_charts_response(&root);
        assert_eq!(data.country, "US");
        assert_eq!(data.top_tracks.len(), 1);
        assert_eq!(data.top_tracks[0].id, "ttttttttttt");
        assert_eq!(data.trending_videos.len(), 1);
        assert_eq!(data.trending_videos[0].id, "vvvvvvvvvvv");
        assert_eq!(data.genres, vec!["Pop".to_string(), "Rock".to_string()]);
    }

    #[test]
    fn parses_live_web_remix_search_shapes() {
        let root = json!({
            "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "曲" } ] },
                        "contents": [
                            { "musicResponsiveListItemRenderer": {
                                "playlistItemData": { "videoId": "xCCkZCdxfDA" },
                                "overlay": { "musicItemThumbnailOverlayRenderer": {
                                    "content": { "musicPlayButtonRenderer": {
                                        "playNavigationEndpoint": { "watchEndpoint": { "videoId": "xCCkZCdxfDA" } },
                                        "accessibilityPlayData": { "accessibilityData": { "label": "KILLA - YOASOBI を再生" } }
                                    } }
                                } },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                        { "text": "KILLA", "navigationEndpoint": { "watchEndpoint": { "videoId": "xCCkZCdxfDA" } } }
                                    ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                        { "text": "曲" }, { "text": " • " }, { "text": "3:05" }
                                    ] } } }
                                ]
                            } },
                            { "musicResponsiveListItemRenderer": {
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                        { "text": "アイドル (Live)", "navigationEndpoint": { "watchEndpoint": { "videoId": "RzXTe-QfWTw" } } }
                                    ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                        { "text": "YOASOBI", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCI6B8NkZKqlFWoiC_xE-hzA" } } },
                                        { "text": " • " }, { "text": "1億回視聴" }, { "text": " • " }, { "text": "4:53" }
                                    ] } } }
                                ]
                            } }
                        ]
                    } }
                ] } } } } ] } }
        });
        let out = parse_search_response(&root);
        assert_eq!(out.tracks.len(), 2);
        assert_eq!(out.tracks[0].id, "xCCkZCdxfDA");
        assert_eq!(out.tracks[0].title, "KILLA");
        assert_eq!(out.tracks[0].artist, "YOASOBI");
        assert_eq!(out.tracks[0].duration_ms, 185_000);
        assert_eq!(out.tracks[1].id, "RzXTe-QfWTw");
        assert_eq!(out.tracks[1].artist, "YOASOBI");
        assert_eq!(out.tracks[1].artist_id.as_deref(), Some("UCI6B8NkZKqlFWoiC_xE-hzA"));
        assert_eq!(out.tracks[1].duration_ms, 293_000);
    }

    #[test]
    fn never_panics_on_garbage() {
        assert_eq!(parse_search_response(&json!({})).tracks.len(), 0);
        assert_eq!(parse_search_response(&json!(null)).tracks.len(), 0);
        assert_eq!(parse_radio_response(&json!({})).len(), 0);
        assert_eq!(parse_home_response(&json!({})).quick_picks.len(), 0);
        assert_eq!(parse_charts_response(&json!({})).top_tracks.len(), 0);
        let out = parse_playlist_response(&json!({}), "PL1234567890");
        assert_eq!(out.id, "PL1234567890");
        assert!(out.tracks.is_empty());

        let weird = json!({
            "contents": [ null, 3, "x", {
                "musicShelfRenderer": { "contents": [
                    null,
                    { "musicResponsiveListItemRenderer": {
                        "navigationEndpoint": { "watchEndpoint": { "videoId": "dQw4w9WgXcQ" } },
                        "flexColumns": []
                    } }
                ] }
            } ]
        });
        // No title -> item is skipped, but nothing panics.
        assert_eq!(parse_search_response(&weird).tracks.len(), 0);
    }

    fn account_menu_root(active_header: Value, extra_contents: Value) -> Value {
        json!({
            "actions": [{ "openPopupAction": { "popup": { "multiPageMenuRenderer": {
                "sections": [{ "accountSectionRenderer": {
                    "contents": [extra_contents, { "activeAccountHeaderRenderer": active_header }]
                } } ]
            } } } }]
        })
    }

    fn active_account_header() -> Value {
        json!({
            "accountName": { "simpleText": "Taro Yamada" },
            "accountPhoto": { "thumbnails": [
                { "url": "https://lh3.googleusercontent.com/a/small", "width": 64 },
                { "url": "https://lh3.googleusercontent.com/a/big", "width": 256 }
            ] },
            "channelHandle": { "simpleText": "@taro-codes" },
            "email": { "runs": [ { "text": "taro@example.com" } ] },
            "manageAccountTitle": { "simpleText": "Manage your Google Account" }
        })
    }

    #[test]
    fn parses_account_menu_signed_in() {
        let root = account_menu_root(
            active_account_header(),
            json!({ "accountItemSectionRenderer": { "contents": [
                { "accountItem": {
                    "title": { "runs": [ { "text": "taro@example.com" } ] },
                    "serviceEndpoint": {}
                } }
            ] } }),
        );
        let status = parse_account_menu(&root);
        assert!(status.signed_in);
        assert_eq!(status.name.as_deref(), Some("Taro Yamada"));
        assert_eq!(status.handle.as_deref(), Some("@taro-codes"));
        assert_eq!(status.email.as_deref(), Some("taro@example.com"));
        assert_eq!(
            status.avatar_url.as_deref(),
            Some("https://lh3.googleusercontent.com/a/big")
        );
        assert_eq!(status.auth_source, "innertube");
        assert!(!status.is_premium);
    }

    #[test]
    fn parses_account_menu_premium_badge() {
        let root = account_menu_root(
            active_account_header(),
            json!({ "accountItemSectionRenderer": { "contents": [
                { "accountItem": { "title": { "runs": [ { "text": "YouTube Premium" } ] } } },
                { "accountItem": { "title": { "runs": [ { "text": "Settings" } ] } } }
            ] } }),
        );
        let status = parse_account_menu(&root);
        assert!(status.signed_in);
        assert!(status.is_premium);

        // "Music Premium" wording marks premium too.
        let music_premium = account_menu_root(
            active_account_header(),
            json!({ "accountItem": { "title": { "simpleText": "Music Premium" } } }),
        );
        assert!(parse_account_menu(&music_premium).is_premium);
    }

    #[test]
    fn account_menu_upsell_is_not_premium() {
        let root = account_menu_root(
            active_account_header(),
            json!({ "accountItem": { "title": { "runs": [ { "text": "Get YouTube Premium" } ] } } }),
        );
        let status = parse_account_menu(&root);
        assert!(status.signed_in);
        assert!(!status.is_premium);
    }

    #[test]
    fn parses_account_menu_signed_out() {
        assert_eq!(parse_account_menu(&json!({})), AccountStatus::default());
        assert_eq!(parse_account_menu(&json!(null)), AccountStatus::default());

        let sign_in_only = json!({
            "actions": [{ "openPopupAction": { "popup": { "multiPageMenuRenderer": {
                "sections": [{ "multiPageMenuSectionRenderer": {
                    "items": [ { "compactLinkRenderer": {
                        "title": { "simpleText": "Sign in" }
                    } } ]
                } } ]
            } } } }]
        });
        assert_eq!(parse_account_menu(&sign_in_only), AccountStatus::default());
    }

    #[test]
    fn parses_library_liked_fixture() {
        let root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "title": { "runs": [ { "text": "Liked songs" } ] },
                        "contents": [
                            { "musicResponsiveListItemRenderer": {
                                "navigationEndpoint": { "watchEndpoint": { "videoId": "liked111111" } },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Liked Song" } ] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Liked Artist" } ] } } }
                                ],
                                "fixedColumns": [
                                    { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [ { "text": "3:00" } ] } } }
                                ]
                            } },
                            { "musicResponsiveListItemRenderer": {
                                "navigationEndpoint": { "watchEndpoint": { "videoId": "liked111111" } },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Liked Song" } ] } } }
                                ]
                            } }
                        ]
                    } }
                ] } } } } ] } }
        });
        let tracks = parse_library_tracks(&root);
        assert_eq!(tracks.len(), 1, "duplicate ids collapse");
        assert_eq!(tracks[0].id, "liked111111");
        assert_eq!(tracks[0].title, "Liked Song");
        assert_eq!(tracks[0].artist, "Liked Artist");
        assert_eq!(tracks[0].duration_ms, 180_000);
        assert_eq!(tracks[0].source, MediaSource::YouTubeMusic);
    }

    #[test]
    fn parses_library_playlists_fixture() {
        let root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": {
                        "contents": [
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "My Mix" } ] },
                                "subtitle": { "runs": [ { "text": "Playlist" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLmine123" } },
                                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                                    { "url": "https://mine", "width": 200 }
                                ] } } }
                            } },
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "Someone else" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "UCartist" } }
                            } }
                        ]
                    } }
                ] } } } } ] } }
        });
        let playlists = parse_library_playlists(&root);
        assert_eq!(playlists.len(), 1, "UC channels are not playlists");
        assert_eq!(playlists[0].id, "VLPLmine123");
        assert_eq!(playlists[0].title, "My Mix");
        assert_eq!(playlists[0].subtitle.as_deref(), Some("Playlist"));
        assert_eq!(playlists[0].thumbnail_url, "https://mine");
    }

    #[test]
    fn library_parsers_are_garbage_safe() {
        assert!(parse_library_tracks(&json!({})).is_empty());
        assert!(parse_library_tracks(&json!(null)).is_empty());
        assert!(parse_library_playlists(&json!({})).is_empty());
    }

    #[test]
    fn parses_explore_mixes_and_mood_category_endpoints_from_live_shapes() {
        let explore = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "Mood Mixes" } ] }
                        } },
                        "contents": [
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "Night Drive Mix" } ] },
                                "subtitle": { "runs": [ { "text": "YouTube Music" }, { "text": " • 60 曲" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLRDCLAK5uy_night1" } },
                                "thumbnailRenderer": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                                    { "url": "https://mix1", "width": 544 }
                                ] } } }
                            } },
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "Album Only" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_album1" } }
                            } },
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "Duplicate Night Drive" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "RDCLAK5uy_night1" } }
                            } }
                        ]
                    } }
                ] }
            } } } ] } }
        });
        let mixes = parse_explore_mixes(&explore);
        assert_eq!(mixes.len(), 1);
        assert_eq!(mixes[0].id, "VLRDCLAK5uy_night1");
        assert_eq!(mixes[0].title, "Night Drive Mix");
        assert_eq!(mixes[0].subtitle.as_deref(), Some("YouTube Music • 60 曲"));
        assert_eq!(mixes[0].thumbnail_url, "https://mix1");

        let moods = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [
                    { "gridRenderer": { "items": [
                        { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "Chill" } ] },
                            "clickCommand": { "browseEndpoint": {
                                "browseId": "FEmusic_moods_and_genres_category",
                                "params": "ggMPOg1uX1hOSERQSk00VWpo"
                            } }
                        } }
                    ] } }
                ] }
            } } } ] } }
        });
        let cats = parse_mood_category_endpoints(&moods);
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].0, "Chill");
        assert_eq!(cats[0].1, "FEmusic_moods_and_genres_category");
        assert_eq!(cats[0].2.as_deref(), Some("ggMPOg1uX1hOSERQSk00VWpo"));
    }
}
