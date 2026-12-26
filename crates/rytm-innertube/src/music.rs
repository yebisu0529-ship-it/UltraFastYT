//! YouTube Music `WEB_REMIX` InnerTube client.
//!
//! Wraps the `https://music.youtube.com/youtubei/v1/{browse,search,next}`
//! endpoints and extracts `MusicHomeData`, `MusicChartsData`,
//! `MusicSearchResults`, radio queues and playlists with defensive,
//! panic-free JSON walkers. Every `parse_*` function is pure, so unit tests
//! exercise the parsing without network access.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use rytm_core::{
    AccountStatus, LyricLine, LyricsBundle, MediaSource, MusicChartsData, MusicGenreChip,
    MusicHomeData, MusicHomeSection, MusicSearchResults, MusicSearchTop, MusicShelfPlaylist, Track,
};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::cards::{self, byline, item_meta, segments};
use crate::error::{InnerTubeError, Result};
pub use crate::search::parse_search_response;
use crate::util::{
    best_thumbnail_url, collect_by_keys, innertube_post, is_time_like, parse_hms_to_ms, runs_text,
    split_locale, value_u64, walk,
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

/// Pages of a long playlist fetched before giving up (about 2,000 tracks).
const MAX_PLAYLIST_PAGES: usize = 20;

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
    api_base: String,
    /// Live sign-in slot; shared with the other rytm clients when wired
    /// through [`crate::client::InnerTubeClient`].
    auth: SharedAuth,
    /// Premium flag for the loaded account; `account_menu` refreshes it and
    /// it starts `false`, so Premium-only filtering stays on until proven.
    is_premium: Arc<AtomicBool>,
}

impl MusicClient {
    /// Build a client; `locale` may be `en`, `en-US`, `de-AT`, ...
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
            is_premium: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Send requests somewhere else, such as a local server standing in for
    /// YouTube Music in tests.
    pub fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_string();
        self
    }

    /// Replace the live auth session (sign-in / sign-out). Signing out also
    /// clears the premium flag.
    pub fn set_auth(&self, session: Option<YouTubeAuthSession>) {
        let clear_premium = session.is_none();
        *self.auth.write() = session;
        if clear_premium {
            self.set_premium(false);
        }
    }

    /// This client with the account that is signed in now. Later sign-ins and sign-outs do not
    /// reach it.
    pub fn for_this_account(&self) -> Self {
        let auth = crate::auth::shared_auth();
        *auth.write() = self.auth_snapshot();
        Self {
            auth,
            ..self.clone()
        }
    }

    /// Record whether the loaded account holds Music / YouTube Premium
    /// ([`MusicClient::account_menu`] refreshes this automatically).
    pub fn set_premium(&self, v: bool) {
        self.is_premium.store(v, Ordering::Relaxed);
    }

    /// True while the latest account check marked the account as premium.
    pub fn is_premium(&self) -> bool {
        self.is_premium.load(Ordering::Relaxed)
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
        let _ = h.insert(
            "Referer",
            HeaderValue::from_static("https://music.youtube.com/"),
        );
        h
    }

    pub(crate) async fn post(&self, endpoint: &str, body: Value) -> Result<Value> {
        self.post_with_gl(endpoint, body, None).await
    }

    /// The browse page after `token`. A list only advances when the request names the
    /// visitor its first page was served to (see [`visitor_of`]); without it YouTube
    /// Music sends mostly the same rows again.
    pub(crate) async fn post_continuation(
        &self,
        token: &str,
        visitor: Option<&str>,
    ) -> Result<Value> {
        let mut context = self.context();
        let mut headers = self.headers();
        if let Some(visitor) = visitor {
            context["client"]["visitorData"] = json!(visitor);
            if let Ok(value) = HeaderValue::from_str(visitor) {
                headers.insert("X-Goog-Visitor-Id", value);
            }
        }
        innertube_post(
            &self.http,
            &self.api_base,
            API_KEY,
            &headers,
            "browse",
            json!({ "continuation": token }),
            context,
            self.auth_snapshot().as_ref(),
            ORIGIN,
        )
        .await
    }

    /// InnerTube context with `hl` / `gl` overrides, so charts / explore
    /// requests pin one country and account requests pin one language.
    fn context_with_locale(&self, gl_override: Option<&str>, hl_override: Option<&str>) -> Value {
        json!({
            "client": {
                "clientName": CLIENT_NAME,
                "clientVersion": CLIENT_VERSION,
                "hl": hl_override.unwrap_or(&self.hl),
                "gl": gl_override.unwrap_or(&self.gl),
                "platform": "DESKTOP",
                "originalUrl": "https://music.youtube.com/",
            }
        })
    }

    /// [`MusicClient::post`] with an optional `gl` override stamped into the
    /// request context.
    async fn post_with_gl(
        &self,
        endpoint: &str,
        body: Value,
        gl_override: Option<&str>,
    ) -> Result<Value> {
        self.post_with_locale(endpoint, body, gl_override, None)
            .await
    }

    /// [`MusicClient::post_with_gl`] with an optional `hl` override, so
    /// locale-sensitive account responses can be pinned to one language.
    async fn post_with_locale(
        &self,
        endpoint: &str,
        body: Value,
        gl_override: Option<&str>,
        hl_override: Option<&str>,
    ) -> Result<Value> {
        let context = match (gl_override, hl_override) {
            (Some(gl), Some(hl)) => self.context_with_locale(Some(gl), Some(hl)),
            (Some(gl), None) => self.context_with_locale(Some(gl), None),
            (None, Some(hl)) => self.context_with_locale(None, Some(hl)),
            (None, None) => self.context(),
        };
        innertube_post(
            &self.http,
            &self.api_base,
            API_KEY,
            &self.headers(),
            endpoint,
            body,
            context,
            self.auth_snapshot().as_ref(),
            ORIGIN,
        )
        .await
    }

    fn require_auth(&self) -> Result<()> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::NotConfigured(
                "YouTube Music authentication".into(),
            ));
        }
        Ok(())
    }

    async fn post_auth(&self, endpoint: &str, body: Value) -> Result<Value> {
        self.require_auth()?;
        self.post(endpoint, body).await
    }

    /// Home page (`browseId: FEmusic_home`).
    pub async fn home(&self) -> Result<MusicHomeData> {
        let root = self
            .post("browse", json!({ "browseId": "FEmusic_home" }))
            .await?;
        let mut data = parse_home_response(&root);
        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out cards.
            let locked = locked_video_ids(&root);
            data.quick_picks.retain(|t| !locked.contains(&t.id));
            for section in &mut data.sections {
                section.items.retain(|t| !locked.contains(&t.id));
            }
            data.sections.retain(|s| !s.items.is_empty());
        }
        Ok(data)
    }

    /// Charts page (`browseId: FEmusic_charts`) for `country` (ISO code,
    /// e.g. `US`, `JP`).
    ///
    /// Both the charts and the explore browse requests pin `gl` to the
    /// requested country and run concurrently. When the charts response
    /// carries no inline track shelves, the "Top songs" / "Trending"
    /// playlist cards on the page are hydrated instead, so Explore Top
    /// Tracks never comes back empty. Genre chips from the explore response
    /// top up a sparse charts response.
    pub async fn charts(&self, country: &str) -> Result<MusicChartsData> {
        let cc = country.trim().to_ascii_uppercase();
        let cc = if cc.is_empty() { "US".to_string() } else { cc };

        let charts_fut = self.post_with_gl(
            "browse",
            json!({
                "browseId": "FEmusic_charts",
                "formData": { "selectedValues": [cc.clone()] }
            }),
            Some(&cc),
        );
        let explore_fut = self.post_with_gl(
            "browse",
            json!({ "browseId": "FEmusic_explore" }),
            Some(&cc),
        );
        let (charts_res, explore_res) = tokio::join!(charts_fut, explore_fut);

        let mut last_err: Option<InnerTubeError> = None;
        let charts_root = match charts_res {
            Ok(root) => Some(root),
            Err(e) => {
                last_err = Some(e);
                None
            }
        };
        let explore_root = match explore_res {
            Ok(root) => Some(root),
            Err(e) => {
                last_err = last_err.or(Some(e));
                None
            }
        };
        if charts_root.is_none() && explore_root.is_none() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }

        let mut data = MusicChartsData::default();
        data.country = cc.clone();

        let mut top_pid: Option<String> = None;
        let mut trending_pid: Option<String> = None;
        if let Some(root) = charts_root.as_ref() {
            data = parse_charts_response(root);
            if data.country.is_empty() {
                data.country = cc.clone();
            }
            let (top, trend) = extract_chart_playlist_ids(root);
            top_pid = top;
            trending_pid = trend;
        }
        if let Some(explore) = explore_root.as_ref() {
            let explore_chips = extract_genre_chips(explore);
            if data.genres.len() < SPARSE_GENRE_LIMIT {
                merge_genre_chips(&mut data.genres, &mut data.genre_items, &explore_chips);
            } else {
                enrich_genre_item_params(&mut data.genre_items, &explore_chips);
            }
        }

        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out cards.
            let locked = charts_root
                .as_ref()
                .map(locked_video_ids)
                .unwrap_or_default();
            data.top_tracks.retain(|t| !locked.contains(&t.id));
            data.trending_videos.retain(|t| !locked.contains(&t.id));
        }

        // Hydrate the chart playlists when the inline shelves came back empty.
        let top_pid = if data.top_tracks.is_empty() {
            top_pid.clone().or_else(|| {
                trending_pid
                    .clone()
                    .filter(|_| data.trending_videos.is_empty())
            })
        } else {
            None
        };
        let trending_pid = if data.trending_videos.is_empty() {
            trending_pid
        } else {
            None
        };

        let (top_extra, trending_extra) = match (top_pid, trending_pid) {
            (Some(tp), Some(tpp)) if tp == tpp => {
                let tracks = fetch_chart_playlist_tracks(self, &tp).await;
                let trending = tracks.clone();
                (tracks, trending)
            }
            (Some(tp), Some(tpp)) => {
                let (tracks, trending) = tokio::join!(
                    fetch_chart_playlist_tracks(self, &tp),
                    fetch_chart_playlist_tracks(self, &tpp)
                );
                (tracks, trending)
            }
            (Some(tp), None) => (fetch_chart_playlist_tracks(self, &tp).await, Vec::new()),
            (None, Some(tpp)) => (Vec::new(), fetch_chart_playlist_tracks(self, &tpp).await),
            (None, None) => (Vec::new(), Vec::new()),
        };

        let mut seen_top = HashSet::new();
        data.top_tracks.retain(|t| seen_top.insert(t.id.clone()));
        for t in top_extra {
            if seen_top.insert(t.id.clone()) {
                data.top_tracks.push(t);
            }
        }
        data.top_tracks.truncate(60);

        let mut seen_trending = HashSet::new();
        data.trending_videos
            .retain(|t| seen_trending.insert(t.id.clone()));
        for t in trending_extra {
            if seen_trending.insert(t.id.clone()) {
                data.trending_videos.push(t);
            }
        }
        data.trending_videos.truncate(24);

        Ok(data)
    }

    /// Genre / mood ranking page (`FEmusic_moods_and_genres_category` +
    /// top playlist hydration and search fallback).
    pub async fn genre_charts(
        &self,
        country: &str,
        genre: &str,
        genre_params: Option<&str>,
    ) -> Result<MusicChartsData> {
        let cc = country.trim().to_ascii_uppercase();
        let cc = if cc.is_empty() { "US".to_string() } else { cc };
        let genre_clean = genre.trim();
        if genre_clean.is_empty() {
            return self.charts(&cc).await;
        }

        let explicit_params = genre_params
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        let endpoint = if let Some(p) = explicit_params {
            Some((
                genre_clean.to_string(),
                "FEmusic_moods_and_genres_category".to_string(),
                Some(p),
            ))
        } else {
            let mut found = None;
            if let Ok(explore_root) = self
                .post_with_gl(
                    "browse",
                    json!({ "browseId": "FEmusic_explore" }),
                    Some(&cc),
                )
                .await
            {
                let cats = parse_mood_category_endpoints(&explore_root);
                found = match_genre_category_endpoint(&cats, genre_clean);
            }
            if found.is_none() {
                if let Ok(moods_root) = self
                    .post_with_gl(
                        "browse",
                        json!({ "browseId": "FEmusic_moods_and_genres" }),
                        Some(&cc),
                    )
                    .await
                {
                    let cats = parse_mood_category_endpoints(&moods_root);
                    found = match_genre_category_endpoint(&cats, genre_clean);
                }
            }
            found
        };

        let mut data = MusicChartsData {
            country: cc.clone(),
            genre: Some(genre_clean.to_string()),
            ..Default::default()
        };
        let mut playlist_candidates: Vec<String> = Vec::new();
        let mut last_err: Option<InnerTubeError> = None;

        if let Some((_, browse_id, params)) = endpoint {
            let mut body = json!({ "browseId": browse_id });
            if let Some(p) = params {
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("params".to_string(), json!(p));
                }
            }
            match self.post_with_gl("browse", body, Some(&cc)).await {
                Ok(cat_root) => {
                    let (mut parsed, pl_ids) =
                        parse_genre_category_charts(&cat_root, &cc, genre_clean);
                    if !self.is_premium() {
                        let locked = locked_video_ids(&cat_root);
                        parsed.top_tracks.retain(|t| !locked.contains(&t.id));
                        parsed.trending_videos.retain(|t| !locked.contains(&t.id));
                    }
                    data = parsed;
                    playlist_candidates = pl_ids;
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        if data.top_tracks.len() < 30 && !playlist_candidates.is_empty() {
            let mut pl_set: tokio::task::JoinSet<(usize, Vec<Track>)> = tokio::task::JoinSet::new();
            for (idx, pid) in playlist_candidates.into_iter().take(2).enumerate() {
                let client = self.clone();
                pl_set
                    .spawn(async move { (idx, fetch_chart_playlist_tracks(&client, &pid).await) });
            }
            let mut batches = Vec::new();
            while let Some(joined) = pl_set.join_next().await {
                if let Ok(item) = joined {
                    batches.push(item);
                }
            }
            batches.sort_by_key(|(idx, _)| *idx);
            let mut seen = HashSet::new();
            data.top_tracks.retain(|t| seen.insert(t.id.clone()));
            for (_, batch) in batches {
                for tr in batch {
                    if seen.insert(tr.id.clone()) {
                        data.top_tracks.push(tr);
                    }
                }
            }
        }

        if data.top_tracks.is_empty() {
            match self.search(&format!("{genre_clean} top hits")).await {
                Ok(search_res) => {
                    data.top_tracks = search_res.tracks;
                }
                Err(e) => {
                    if last_err.is_some() && data.trending_videos.is_empty() {
                        return Err(e);
                    }
                }
            }
        }

        let mut seen_top = HashSet::new();
        data.top_tracks.retain(|t| seen_top.insert(t.id.clone()));
        data.top_tracks.truncate(60);

        let mut seen_trending = HashSet::new();
        data.trending_videos
            .retain(|t| seen_trending.insert(t.id.clone()));
        data.trending_videos.truncate(24);

        data.country = cc;
        data.genre = Some(genre_clean.to_string());
        Ok(data)
    }

    /// Full search across songs, videos, albums, artists and playlists.
    pub async fn search(&self, query: &str) -> Result<MusicSearchResults> {
        self.search_request(query, json!({ "query": query })).await
    }

    /// One kind of result only; `params` is a filter such as
    /// [`crate::search::ALBUMS_FILTER`].
    pub async fn search_filtered(&self, query: &str, params: &str) -> Result<MusicSearchResults> {
        self.search_request(query, json!({ "query": query, "params": params }))
            .await
    }

    async fn search_request(&self, query: &str, body: Value) -> Result<MusicSearchResults> {
        let root = self.post("search", body).await?;
        let mut out = parse_search_response(&root);
        out.query = query.to_string();
        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out cards.
            let locked = locked_video_ids(&root);
            out.tracks.retain(|t| !locked.contains(&t.id));
            if let Some(MusicSearchTop::Track(track)) = &out.top
                && locked.contains(&track.id)
            {
                out.top = None;
            }
        }
        Ok(out)
    }

    pub async fn track_details(&self, video_id: &str) -> Result<Option<Track>> {
        let response = self
            .post("music/get_queue", json!({"videoIds": [video_id]}))
            .await?;
        Ok(linked_track(&response, video_id))
    }

    /// Start radio for a video (`/next` with the `RD` playlist id), or for an
    /// artist or album radio id (`RDEM…`, `RDAMPL…`).
    pub async fn radio(&self, id: &str) -> Result<Vec<Track>> {
        let id = id.trim();
        let body = if id.starts_with("RD") && id.len() != 11 {
            json!({ "playlistId": id, "params": "wAEB" })
        } else {
            json!({ "videoId": id, "playlistId": format!("RD{id}") })
        };
        let root = self.post("next", body).await?;
        let mut tracks = parse_radio_response(&root);
        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out cards.
            let locked = locked_video_ids(&root);
            tracks.retain(|t| !locked.contains(&t.id));
        }
        Ok(tracks)
    }

    /// Fetch a playlist by id (`VL` browse id), all of its pages.
    pub async fn playlist(&self, playlist_id: &str) -> Result<RemotePlaylist> {
        self.playlist_pages(playlist_id, MAX_PLAYLIST_PAGES).await
    }

    /// Only the first page (about 100 tracks) of a playlist, for previews.
    pub async fn playlist_first_page(&self, playlist_id: &str) -> Result<RemotePlaylist> {
        self.playlist_pages(playlist_id, 1).await
    }

    async fn playlist_pages(&self, playlist_id: &str, max_pages: usize) -> Result<RemotePlaylist> {
        let id = playlist_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty playlist id".into()));
        }
        let browse_id = if id.starts_with("VL") {
            id.to_string()
        } else {
            format!("VL{id}")
        };
        let pages = self.list_pages(&browse_id, max_pages).await?;
        let root = &pages[0];
        if root.get("contents").is_none() && playlist_header(root).is_none() {
            return Err(InnerTubeError::NotFound(format!("playlist {id}")));
        }
        let mut out = parse_playlist_response(root, id);
        for page in &pages[1..] {
            let rows = playlist_rows(page).0;
            out.tracks
                .extend(rows.into_iter().filter_map(track_from_list_item));
        }
        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out cards.
            let locked: HashSet<String> = pages.iter().flat_map(locked_video_ids).collect();
            out.tracks.retain(|t| !locked.contains(&t.id));
        }
        Ok(out)
    }

    /// A list page (`browseId`) and the pages that continue it, at most `max_pages` in all.
    /// A later page that fails ends the list early.
    pub(crate) async fn list_pages(&self, browse_id: &str, max_pages: usize) -> Result<Vec<Value>> {
        let mut pages = vec![
            self.post("browse", json!({ "browseId": browse_id }))
                .await?,
        ];
        let visitor = visitor_of(&pages[0]);
        let mut seen = HashSet::new();
        while pages.len() < max_pages {
            let Some(token) = pages.last().and_then(|page| playlist_rows(page).1) else {
                break;
            };
            if !seen.insert(token.clone()) {
                break;
            }
            match self.post_continuation(&token, visitor.as_deref()).await {
                Ok(page) => pages.push(page),
                Err(error) => {
                    tracing::warn!(browse_id, %error, "list continuation failed");
                    break;
                }
            }
        }
        Ok(pages)
    }

    /// Native YouTube Music lyrics for one video. The `/next` response is
    /// scanned for the lyrics tab (`MPLYt...` browse id), which is then
    /// browsed for timed (`timedLyricsModel`) or plain
    /// (`musicDescriptionShelfRenderer`) lyrics.
    ///
    /// Returns `Ok(None)` when the track has no lyrics tab or the browse
    /// response carries no lyrics content.
    pub async fn lyrics(&self, video_id: &str) -> Result<Option<LyricsBundle>> {
        let video_id = video_id.trim();
        if video_id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let next_root = self
            .post("next", json!({ "videoId": video_id, "isAudioOnly": true }))
            .await?;
        let Some(browse_id) = find_lyrics_browse_id(&next_root) else {
            return Ok(None);
        };
        let root = self
            .post("browse", json!({ "browseId": browse_id }))
            .await?;
        Ok(parse_ytmusic_lyrics(video_id, &root))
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
        // `hl: "en"` pins the menu wording, and `menu_flags_premium` rejects
        // upsell phrasing on top, so free accounts never flag as premium.
        let root = self
            .post_with_locale("account/account_menu", json!({}), None, Some("en"))
            .await?;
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
    /// (`browseId: FEmusic_liked_playlists`), following continuation tokens with
    /// deduplication and cycle/page bounds.
    pub async fn library_playlists(&self) -> Result<Vec<MusicShelfPlaylist>> {
        const MAX_PLAYLIST_PAGES: usize = 20;
        let first = self
            .post("browse", json!({ "browseId": "FEmusic_liked_playlists" }))
            .await?;
        let visitor = visitor_of(&first);
        let (mut playlists, mut next_token) = parse_library_playlists_page(&first);

        let mut seen_ids: std::collections::HashSet<String> =
            playlists.iter().map(|p| p.id.clone()).collect();
        let mut seen_tokens = std::collections::HashSet::new();

        for _ in 1..MAX_PLAYLIST_PAGES {
            let Some(token) = next_token.take() else {
                break;
            };
            if !seen_tokens.insert(token.clone()) {
                break;
            }
            let page = self.post_continuation(&token, visitor.as_deref()).await?;
            let (page_items, cont) = parse_library_playlists_page(&page);
            let mut added = 0usize;
            for pl in page_items {
                if seen_ids.insert(pl.id.clone()) {
                    playlists.push(pl);
                    added += 1;
                }
            }
            if added == 0 {
                break;
            }
            next_token = cont;
        }
        Ok(playlists)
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
        let endpoint = if liked {
            "like/like"
        } else {
            "like/removelike"
        };
        self.post(endpoint, json!({ "target": { "videoId": video_id } }))
            .await?;
        Ok(())
    }

    /// Create a cloud playlist on the signed-in YouTube Music account (`playlist/create`).
    pub async fn create_cloud_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
        video_ids: &[String],
    ) -> Result<String> {
        self.require_auth()?;
        if title.trim().is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty playlist title".into()));
        }
        let body = build_create_playlist_body(title, description, privacy, video_ids);
        let root = self.post_auth("playlist/create", body).await?;
        extract_created_playlist_id(&root).ok_or_else(|| {
            InnerTubeError::Json(serde::de::Error::custom(
                "missing playlistId in playlist/create response",
            ))
        })
    }

    /// Add one or more tracks to a signed-in cloud playlist (`browse/edit_playlist`).
    pub async fn add_tracks_to_cloud_playlist(
        &self,
        playlist_id: &str,
        video_ids: &[String],
    ) -> Result<usize> {
        self.require_auth()?;
        if strip_playlist_prefix(playlist_id).is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty playlist id".into()));
        }
        let body = build_edit_playlist_add_body(playlist_id, video_ids);
        let added = body
            .get("actions")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if added == 0 {
            return Ok(0);
        }
        self.post_auth("browse/edit_playlist", body).await?;
        Ok(added)
    }

    /// Remove one track from a signed-in cloud playlist (`browse/edit_playlist`).
    pub async fn remove_track_from_cloud_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
        set_video_id: Option<&str>,
    ) -> Result<()> {
        self.require_auth()?;
        if strip_playlist_prefix(playlist_id).is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty playlist id".into()));
        }
        if video_id.trim().is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let body = build_edit_playlist_remove_body(playlist_id, video_id, set_video_id);
        self.post_auth("browse/edit_playlist", body).await?;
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
        if lower.contains("quick pick") || title.contains("クイック") || title.contains("スピード")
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
        let tracks: Vec<Track> = shelf_items(shelf)
            .into_iter()
            .filter_map(track_from_item)
            .collect();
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

    let chips = extract_genre_chips(root);
    for chip in chips {
        if !data.genres.contains(&chip.label) {
            data.genres.push(chip.label.clone());
            data.genre_items.push(chip);
        }
    }
    data
}

/// Extract genre/mood chips (`MusicGenreChip`) from a browse response,
/// skipping top navigation tabs (`New releases`, `Charts`, etc.) and duplicates.
pub fn extract_genre_chips(root: &Value) -> Vec<MusicGenreChip> {
    let mut buttons = Vec::new();
    collect_by_keys(root, &["musicNavigationButtonRenderer"], &mut buttons);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for button in buttons {
        let label = button
            .get("buttonText")
            .map(runs_text)
            .unwrap_or_default()
            .trim()
            .to_string();
        if label.is_empty() || is_top_nav_tab(&label) || !seen.insert(label.clone()) {
            continue;
        }
        let params = walk(button, &["clickCommand", "browseEndpoint", "params"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        out.push(MusicGenreChip { label, params });
    }
    out
}

fn merge_genre_chips(
    genres: &mut Vec<String>,
    genre_items: &mut Vec<MusicGenreChip>,
    chips: &[MusicGenreChip],
) {
    enrich_genre_item_params(genre_items, chips);
    for chip in chips {
        if !genres.contains(&chip.label) {
            genres.push(chip.label.clone());
            genre_items.push(chip.clone());
        }
    }
}

fn enrich_genre_item_params(genre_items: &mut [MusicGenreChip], chips: &[MusicGenreChip]) {
    for existing in genre_items.iter_mut() {
        if existing.params.is_some() {
            continue;
        }
        if let Some(matched) = chips
            .iter()
            .find(|c| c.params.is_some() && c.label.eq_ignore_ascii_case(&existing.label))
        {
            existing.params = matched.params.clone();
        }
    }
}

fn match_genre_category_endpoint(
    categories: &[(String, String, Option<String>)],
    genre: &str,
) -> Option<(String, String, Option<String>)> {
    let target = genre.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    if let Some(exact) = categories
        .iter()
        .find(|(label, _, _)| label.trim().to_lowercase() == target)
    {
        return Some(exact.clone());
    }
    categories
        .iter()
        .find(|(label, _, _)| {
            let lower = label.trim().to_lowercase();
            lower.contains(&target) || target.contains(&lower)
        })
        .cloned()
}

/// Parse an `FEmusic_moods_and_genres_category` response into inline ranked
/// tracks/videos plus prioritized playlist browse IDs (`VLRDCLAK` / `VLPL` / `VLOLAK`).
pub fn parse_genre_category_charts(
    root: &Value,
    country: &str,
    genre: &str,
) -> (MusicChartsData, Vec<String>) {
    let mut data = MusicChartsData {
        country: country.trim().to_ascii_uppercase(),
        genre: Some(genre.trim().to_string()),
        ..Default::default()
    };
    let mut priority_playlists: Vec<String> = Vec::new();
    let mut regular_playlists: Vec<String> = Vec::new();
    let mut seen_pl: HashSet<String> = HashSet::new();

    const PRIORITY_HINTS: [&str; 9] = [
        "hit",
        "hotlist",
        "top",
        "best",
        "chart",
        "ヒット",
        "トップ",
        "人気",
        "ベスト",
    ];

    let mut shelves = Vec::new();
    collect_by_keys(
        root,
        &["musicShelfRenderer", "musicCarouselShelfRenderer"],
        &mut shelves,
    );
    for shelf in shelves {
        let title = shelf_title(shelf);
        let lower = title.to_lowercase();
        let is_video_shelf = lower.contains("video")
            || lower.contains("trend")
            || title.contains("ビデオ")
            || title.contains("動画")
            || title.contains("急上昇");

        for item in shelf_items(shelf) {
            if let Some(track) = track_from_item(item) {
                if is_video_shelf {
                    data.trending_videos.push(track);
                } else {
                    data.top_tracks.push(track);
                }
                continue;
            }
            if let Some(pl) = playlist_from_item(item) {
                if is_playable_mix_id(&pl.id) && seen_pl.insert(pl.id.clone()) {
                    let pl_lower = pl.title.to_lowercase();
                    if PRIORITY_HINTS.iter().any(|h| pl_lower.contains(h))
                        || pl.id.starts_with("VLRDCLAK")
                    {
                        priority_playlists.push(pl.id);
                    } else {
                        regular_playlists.push(pl.id);
                    }
                }
            }
        }
    }

    priority_playlists.extend(regular_playlists);
    (data, priority_playlists)
}

/// Genre chips below this count count as sparse, so the `FEmusic_explore`
/// response may top them up.
const SPARSE_GENRE_LIMIT: usize = 4;

/// True for the top navigation tabs on `FEmusic_explore`, which are not
/// genre chips.
fn is_top_nav_tab(label: &str) -> bool {
    const TABS: [&str; 8] = [
        "new releases",
        "charts",
        "moods & genres",
        "podcasts",
        "ニューリリース",
        "チャート",
        "ムードとジャンル",
        "ポッドキャスト",
    ];
    let lower = label.trim().to_ascii_lowercase();
    TABS.contains(&lower.as_str())
}

/// Merge the genre chips (`musicNavigationButtonRenderer`) of an
/// `FEmusic_explore` response into `genres`, skipping top navigation tabs
/// and labels already present.
#[cfg(test)]
fn merge_explore_genre_chips(genres: &mut Vec<String>, explore_root: &Value) {
    let mut buttons = Vec::new();
    collect_by_keys(
        explore_root,
        &["musicNavigationButtonRenderer"],
        &mut buttons,
    );
    for button in buttons {
        let label = walk(button, &["buttonText", "runs", "0", "text"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if label.is_empty() || is_top_nav_tab(&label) || genres.contains(&label) {
            continue;
        }
        genres.push(label);
    }
}

/// Detect the "Top songs" / "Trending" playlist cards on an
/// `FEmusic_charts` response, so charts without inline track shelves can be
/// hydrated from the playlists they link to.
///
/// Returns `(top_songs_pl, trending_pl)`. General "Top 100" / "Daily Top" /
/// "Top Songs" titles win, then `VLPL` / `VLOLAK` playlist ids, with
/// live-only lists as a last resort; the trending pick is never the same
/// playlist as the top pick. `None` entries mean the page had no match.
pub fn extract_chart_playlist_ids(root: &Value) -> (Option<String>, Option<String>) {
    const TOP_HINTS: [&str; 6] = [
        "top 100",
        "top songs",
        "トップ 100",
        "トップ100",
        "デイリー トップ",
        "トップソング",
    ];
    const TRENDING_HINTS: [&str; 3] = ["trending", "人気上昇中", "viral"];

    let mut items = Vec::new();
    collect_by_keys(root, &["musicTwoRowItemRenderer"], &mut items);

    let mut top_keyword: Vec<String> = Vec::new();
    let mut top_prefix: Vec<String> = Vec::new();
    let mut top_live: Vec<String> = Vec::new();
    let mut trending: Vec<String> = Vec::new();

    for item in items {
        let Some(id) = walk(item, &["navigationEndpoint", "browseEndpoint", "browseId"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let id = id.to_string();
        let title = item.get("title").map(runs_text).unwrap_or_default();
        let lower = title.to_lowercase();
        let live_only = lower.contains("live") || title.contains("ライブ");

        if TOP_HINTS.iter().any(|hint| lower.contains(hint)) {
            if live_only {
                top_live.push(id);
            } else {
                top_keyword.push(id);
            }
        } else if TRENDING_HINTS.iter().any(|hint| lower.contains(hint)) {
            trending.push(id);
        } else if id.starts_with("VLPL") || id.starts_with("VLOLAK") {
            if live_only {
                top_live.push(id);
            } else {
                top_prefix.push(id);
            }
        }
    }

    let top_songs = top_keyword
        .first()
        .cloned()
        .or_else(|| top_prefix.first().cloned())
        .or_else(|| top_live.first().cloned());

    let mut trending_pl = trending.first().cloned();
    if trending_pl.is_some() && trending_pl == top_songs {
        trending_pl = trending.get(1).cloned();
    }
    (top_songs, trending_pl)
}

/// Parse a `MPLYt...` lyrics browse response into a [`LyricsBundle`].
///
/// Supports both shapes YouTube Music ships: synced
/// `timedLyricsModel.lyricsData.timedLyricsData[]` cues
/// (`cueRange.startTimeMilliseconds` / `endTimeMilliseconds` / `lyricLine`)
/// and a plain `musicDescriptionShelfRenderer.description` shelf. `None`
/// when neither is present.
pub fn parse_ytmusic_lyrics(video_id: &str, root: &Value) -> Option<LyricsBundle> {
    let track_id = video_id.trim().to_string();

    let mut models = Vec::new();
    collect_by_keys(root, &["timedLyricsModel"], &mut models);
    if models.is_empty() {
        collect_by_keys(root, &["lyricsData"], &mut models);
    }
    let mut lines: Vec<LyricLine> = Vec::new();
    for model in &models {
        let Some(cues) = walk(model, &["lyricsData", "timedLyricsData"])
            .or_else(|| walk(model, &["timedLyricsData"]))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for cue in cues {
            let text = cue
                .get("lyricLine")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let time_ms = walk(cue, &["cueRange", "startTimeMilliseconds"])
                .and_then(value_u64)
                .unwrap_or(0);
            let end_ms = walk(cue, &["cueRange", "endTimeMilliseconds"]).and_then(value_u64);
            lines.push(LyricLine {
                time_ms,
                end_ms,
                text,
                translation: None,
                words: Vec::new(),
                vocal_curve_ms: Vec::new(),
            });
        }
    }
    if !lines.is_empty() {
        lines.sort_by_key(|line| line.time_ms);
        let plain = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut bundle = LyricsBundle {
            track_id,
            synced: true,
            instrumental: false,
            source: "ytmusic".to_string(),
            lines,
            plain: Some(plain),
        };
        bundle.sanitize();
        return Some(bundle);
    }

    let mut shelves = Vec::new();
    collect_by_keys(root, &["musicDescriptionShelfRenderer"], &mut shelves);
    let plain = shelves
        .first()
        .and_then(|shelf| shelf.get("description"))
        .map(runs_text)
        .unwrap_or_default()
        .trim()
        .to_string();
    if plain.is_empty() {
        return None;
    }
    let mut bundle = LyricsBundle {
        track_id,
        synced: false,
        instrumental: false,
        source: "ytmusic".to_string(),
        lines: Vec::new(),
        plain: Some(plain),
    };
    bundle.sanitize();
    Some(bundle)
}

/// Find the lyrics tab browse id (`MPLYt...`) on a `/next` response.
/// Description tabs (`MPLYt_descriptions...`) are not lyrics.
fn find_lyrics_browse_id(root: &Value) -> Option<String> {
    let mut tabs = Vec::new();
    collect_by_keys(root, &["tabRenderer"], &mut tabs);
    tabs.into_iter().find_map(|tab| {
        walk(tab, &["endpoint", "browseEndpoint", "browseId"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| id.starts_with("MPLYt") && !id.contains("descriptions"))
            .map(String::from)
    })
}

fn linked_track(root: &Value, id: &str) -> Option<Track> {
    let mut items = Vec::new();
    collect_by_keys(root, &["playlistPanelVideoRenderer"], &mut items);
    items
        .into_iter()
        .filter_map(track_from_panel_video)
        .find(|t| t.id == id)
}

/// The visitor id a response was served to.
pub(crate) fn visitor_of(response: &Value) -> Option<String> {
    response
        .pointer("/responseContext/visitorData")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Parse a `/next` radio response into its queued tracks.
pub fn parse_radio_response(root: &Value) -> Vec<Track> {
    let mut renderers = Vec::new();
    queued_videos(root, &mut renderers);
    renderers
        .into_iter()
        .filter_map(track_from_panel_video)
        .collect()
}

/// The queue's rows in order. A wrapped row also carries the song's video (or audio)
/// counterpart, which is the same recording and must not be queued twice.
fn queued_videos<'a>(node: &'a Value, out: &mut Vec<&'a Value>) {
    match node {
        Value::Object(map) => {
            for (key, value) in map {
                match key.as_str() {
                    "playlistPanelVideoRenderer" if value.is_object() => out.push(value),
                    "playlistPanelVideoWrapperRenderer" => {
                        if let Some(primary) = value.get("primaryRenderer") {
                            queued_videos(primary, out);
                        }
                    }
                    _ => queued_videos(value, out),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                queued_videos(item, out);
            }
        }
        _ => {}
    }
}

/// Parse a `VL...` playlist browse response (its first page).
pub fn parse_playlist_response(root: &Value, playlist_id: &str) -> RemotePlaylist {
    let mut out = RemotePlaylist {
        id: playlist_id.trim().to_string(),
        ..RemotePlaylist::default()
    };
    out.tracks = playlist_rows(root)
        .0
        .into_iter()
        .filter_map(track_from_list_item)
        .collect();
    let Some(header) = playlist_header(root) else {
        // `VLOLAK…` (album) lists have no header; their rows name the album.
        out.title = shared_album_name(&out.tracks).unwrap_or_default();
        out.cover_url = out
            .tracks
            .first()
            .map(|t| t.thumbnail_url.clone())
            .filter(|_| !out.title.is_empty());
        return out;
    };
    out.title = header.get("title").map(runs_text).unwrap_or_default();
    out.author = playlist_owner(header);
    out.description = playlist_description(root, header).filter(|s| !s.is_empty());
    out.cover_url = best_thumbnail_url(header);
    out
}

fn shared_album_name(tracks: &[Track]) -> Option<String> {
    let first = tracks.first()?;
    let id = first.album_id.as_deref()?;
    tracks
        .iter()
        .all(|t| t.album_id.as_deref() == Some(id))
        .then(|| first.album.clone())
        .flatten()
}

/// The header of a playlist or album page. Older pages keep it at the top level; current
/// ones put it inside the tabs, and your own playlists wrap it in an editable header.
pub(crate) fn playlist_header(root: &Value) -> Option<&Value> {
    let mut found = Vec::new();
    for key in [
        "musicResponsiveHeaderRenderer",
        "musicDetailHeaderRenderer",
        "musicImmersiveHeaderRenderer",
    ] {
        collect_by_keys(root, &[key], &mut found);
        if let Some(header) = found.first() {
            return Some(header);
        }
    }
    None
}

fn playlist_owner(header: &Value) -> Option<String> {
    let named = header
        .pointer("/facepile/avatarStackViewModel/text")
        .or_else(|| header.get("straplineTextOne"))
        .map(runs_text)
        .filter(|s| !s.trim().is_empty());
    named.or_else(|| {
        // `Playlist • owner • 30 songs`
        let parts = header.get("subtitle").map(segments)?;
        (parts.len() > 2)
            .then(|| cards::segment_text(&parts[1]))
            .filter(|s| !s.is_empty())
    })
}

/// The rows of a playlist page or continuation, with the token of the next page.
pub(crate) fn playlist_rows(root: &Value) -> (Vec<&Value>, Option<String>) {
    let mut lists = Vec::new();
    for key in [
        "appendContinuationItemsAction",
        "musicPlaylistShelfContinuation",
    ] {
        collect_by_keys(root, &[key], &mut lists);
    }
    if lists.is_empty() {
        collect_by_keys(root, &["musicPlaylistShelfRenderer"], &mut lists);
    }
    if lists.is_empty() {
        // Some pages list the songs in a plain shelf. One with a heading holds suggestions,
        // which is all there is on the page of an empty playlist.
        collect_by_keys(root, &["musicShelfRenderer"], &mut lists);
        lists.retain(|shelf| shelf.get("title").is_none());
    }
    let Some(list) = lists.first() else {
        return (Vec::new(), None);
    };
    let items = list
        .get("contents")
        .or_else(|| list.get("continuationItems"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let rows = items
        .iter()
        .filter_map(|item| item.get("musicResponsiveListItemRenderer"))
        .collect();
    (rows, cards::next_page(list, items))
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
/// also show ("Get Music Premium", "Upgrade", "無料トライアル", ...) is
/// rejected before matching, so free accounts in English and Japanese never
/// flip `is_premium`.
fn menu_flags_premium(root: &Value) -> bool {
    const PREMIUM_MARKERS: [&str; 2] = ["YouTube Premium", "Music Premium"];
    const UPSELL_PHRASES: [&str; 9] = [
        "get music premium",
        "get youtube premium",
        "upgrade",
        "try it free",
        "登録",
        "無料",
        "トライアル",
        "アップグレード",
        "メンバーシップを取得",
    ];
    fn scan(v: &Value) -> bool {
        match v {
            Value::Object(map) => map.iter().any(|(_, value)| {
                if let Some(text) = value.as_str() {
                    let lower = text.trim_start().to_lowercase();
                    let upsell = lower.starts_with("get ")
                        || lower.starts_with("try ")
                        || lower.starts_with("upgrade")
                        || lower.starts_with("learn more")
                        || UPSELL_PHRASES.iter().any(|p| lower.contains(p));
                    if !upsell && PREMIUM_MARKERS.iter().any(|m| text.contains(m)) {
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

/// Parse one library playlists browse/continuation page together with its next
/// continuation token (if any).
pub fn parse_library_playlists_page(root: &Value) -> (Vec<MusicShelfPlaylist>, Option<String>) {
    (
        parse_library_playlists(root),
        extract_continuation_token(root),
    )
}

fn extract_continuation_token(root: &Value) -> Option<String> {
    let mut nodes = Vec::new();
    collect_by_keys(
        root,
        &["nextContinuationData", "continuationCommand"],
        &mut nodes,
    );
    nodes.into_iter().find_map(|v| {
        v.get("continuation")
            .or_else(|| v.get("token"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

/// Normalize a caller privacy label into InnerTube's `PUBLIC` / `UNLISTED` / `PRIVATE`.
pub fn normalize_privacy_status(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("public") {
        "PUBLIC"
    } else if trimmed.eq_ignore_ascii_case("unlisted") {
        "UNLISTED"
    } else {
        "PRIVATE"
    }
}

/// Strip a leading `"VL"` browse prefix from a playlist id if present.
pub fn strip_playlist_prefix(id: &str) -> &str {
    let trimmed = id.trim();
    trimmed.strip_prefix("VL").unwrap_or(trimmed)
}

/// Build the request JSON body for `playlist/create`.
pub fn build_create_playlist_body(
    title: &str,
    description: &str,
    privacy: &str,
    video_ids: &[String],
) -> Value {
    let cleaned_ids: Vec<&str> = video_ids
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect();
    json!({
        "title": title.trim(),
        "description": description.trim(),
        "privacyStatus": normalize_privacy_status(privacy),
        "videoIds": cleaned_ids,
    })
}

/// Extract the newly created `"playlistId"` from a `playlist/create` response.
pub fn extract_created_playlist_id(root: &Value) -> Option<String> {
    root.get("playlistId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(String::from)
}

/// Build the request JSON body for adding tracks via `browse/edit_playlist`.
pub fn build_edit_playlist_add_body(playlist_id: &str, video_ids: &[String]) -> Value {
    let actions: Vec<Value> = video_ids
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|vid| !vid.is_empty())
        .map(|vid| {
            json!({
                "action": "ACTION_ADD_VIDEO",
                "addedVideoId": vid,
            })
        })
        .collect();
    json!({
        "playlistId": strip_playlist_prefix(playlist_id),
        "actions": actions,
    })
}

/// Build the request JSON body for removing a track via `browse/edit_playlist`.
pub fn build_edit_playlist_remove_body(
    playlist_id: &str,
    video_id: &str,
    set_video_id: Option<&str>,
) -> Value {
    let vid = video_id.trim();
    let action = match set_video_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(set_id) => json!({
            "action": "ACTION_REMOVE_VIDEO",
            "removedVideoId": vid,
            "setVideoId": set_id,
        }),
        None => json!({
            "action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID",
            "removedVideoId": vid,
        }),
    };
    json!({
        "playlistId": strip_playlist_prefix(playlist_id),
        "actions": [action],
    })
}

// ---------------------------------------------------------------------------
// Item mapping
// ---------------------------------------------------------------------------

/// Map any shelf item (two-row or responsive list) to a [`Track`].
pub fn track_from_item(v: &Value) -> Option<Track> {
    track_from_two_row(v).or_else(|| track_from_list_item(v))
}

/// Extract a `videoId` from a `musicTwoRowItemRenderer` or `musicResponsiveListItemRenderer`.
pub(crate) fn extract_video_id(v: &Value) -> Option<String> {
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

pub(crate) fn is_noise_meta_token(token: &str) -> bool {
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
        // A live stream shows how many people are there instead of a play count.
        || t.ends_with("人が視聴中")
        || t.ends_with("人が待機中")
        || lower.ends_with(" watching")
        || lower.ends_with(" waiting")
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

    let subtitle = v.get("subtitle").map(segments).unwrap_or_default();
    let meta = byline(&subtitle);

    let thumb = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));

    Some(Track {
        id: video_id,
        title,
        artist_id: meta.artist_id(),
        artist: meta.artist,
        artists: meta.artists,
        album: meta.album,
        album_id: meta.album_id,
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

    let meta = byline(&item_meta(v));
    let artist = if meta.artist.is_empty() {
        artist_from_play_accessibility(v, &title)
    } else {
        meta.artist.clone()
    };

    let thumb = best_thumbnail_url(v)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));

    Some(Track {
        id: video_id,
        title,
        artist,
        artist_id: meta.artist_id(),
        artists: meta.artists,
        album: meta.album,
        album_id: meta.album_id,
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
    let text = v
        .get("longBylineText")
        .filter(|s| !runs_text(s).is_empty())
        .or_else(|| v.get("shortBylineText"));
    let meta = byline(&text.map(segments).unwrap_or_default());
    // Only a linked album counts: the other segments are view and like counts.
    let album = meta.album.clone().filter(|_| meta.album_id.is_some());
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
        artist_id: meta.artist_id(),
        artist: meta.artist,
        artists: meta.artists,
        album,
        album_id: meta.album_id,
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
        .or_else(|| {
            walk(
                v,
                &["navigationEndpoint", "watchPlaylistEndpoint", "playlistId"],
            )
        })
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
    let browse_id =
        walk(v, &["navigationEndpoint", "browseEndpoint", "browseId"]).and_then(Value::as_str)?;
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

pub(crate) fn shelf_items(shelf: &Value) -> Vec<&Value> {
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

fn playlist_description(root: &Value, header: &Value) -> Option<String> {
    header
        .get("description")
        .and_then(|d| {
            walk(d, &["musicDescriptionShelfRenderer", "description"])
                .map(runs_text)
                .or_else(|| Some(runs_text(d)))
        })
        .filter(|t| !t.is_empty())
        .or_else(|| {
            root.pointer("/microformat/microformatDataRenderer/description")
                .and_then(Value::as_str)
                .map(String::from)
        })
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

pub(crate) fn item_is_explicit(v: &Value) -> bool {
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

/// InnerTube icon-type markers that flag a track as Premium-only,
/// members-only or otherwise unplayable for a signed-out user.
const LOCKED_ICON_MARKERS: [&str; 5] = [
    "MUSIC_PREMIUM",
    "MEMBERS_ONLY",
    "LOCK",
    "UNAVAILABLE",
    "OFFLINE",
];

/// True for InnerTube icon types that signal a locked / unplayable item.
fn icon_type_is_locked(icon_type: &str) -> bool {
    let upper = icon_type.to_ascii_uppercase();
    LOCKED_ICON_MARKERS
        .iter()
        .any(|marker| upper.contains(marker))
}

/// True when a shelf item is greyed out, Premium-only, members-only or
/// otherwise unplayable, so a signed-out user should never see it as a
/// playable card. Fixtures that omit badges / display policies safely
/// return `false`.
pub fn item_is_unplayable_or_premium_locked(item: &Value) -> bool {
    if item
        .get("musicItemRendererDisplayPolicy")
        .and_then(Value::as_str)
        .is_some_and(|policy| policy.contains("GREY_OUT"))
    {
        return true;
    }
    scan_locked_markers(item)
}

/// Recursively scan badge icon types and accessibility labels / reasons for
/// locked-item markers (`MUSIC_PREMIUM`, `MEMBERS_ONLY`, ..., "Music
/// Premium", "Members only", "unavailable").
fn scan_locked_markers(v: &Value) -> bool {
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                match key.as_str() {
                    "iconType" => {
                        if value.as_str().is_some_and(icon_type_is_locked) {
                            return true;
                        }
                    }
                    "label" | "reason" => {
                        if let Some(text) = value.as_str() {
                            let lower = text.to_ascii_lowercase();
                            if lower.contains("music premium")
                                || lower.contains("members only")
                                || lower.contains("unavailable")
                            {
                                return true;
                            }
                        }
                    }
                    _ => {}
                }
                if scan_locked_markers(value) {
                    return true;
                }
            }
            false
        }
        Value::Array(arr) => arr.iter().any(scan_locked_markers),
        _ => false,
    }
}

/// Video ids of every locked / unplayable shelf item in a browse / next /
/// search response, used to filter tracks for signed-out users and free
/// accounts.
pub(crate) fn locked_video_ids(root: &Value) -> HashSet<String> {
    let mut items = Vec::new();
    collect_by_keys(
        root,
        &[
            "musicResponsiveListItemRenderer",
            "musicTwoRowItemRenderer",
            "musicMultiRowListItemRenderer",
            "playlistPanelVideoRenderer",
        ],
        &mut items,
    );
    let mut out = HashSet::new();
    for item in items {
        if !item_is_unplayable_or_premium_locked(item) {
            continue;
        }
        if let Some(id) = extract_video_id(item) {
            out.insert(id);
        } else if let Some(id) = item.get("videoId").and_then(Value::as_str) {
            let id = id.trim();
            if !id.is_empty() {
                out.insert(id.to_string());
            }
        }
    }
    out
}

/// Best-effort playlist hydration for the charts fallback; failures log a
/// warning and yield no tracks.
async fn fetch_chart_playlist_tracks(client: &MusicClient, playlist_id: &str) -> Vec<Track> {
    match client.playlist_first_page(playlist_id).await {
        Ok(pl) => pl.tracks,
        Err(e) => {
            tracing::warn!(playlist_id, error = %e, "chart playlist hydration failed");
            Vec::new()
        }
    }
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
    fn linked_song_ignores_other_versions_in_queue_details() {
        let root = json!({"queueDatas":[{"content":{
            "playlistPanelVideoRenderer":{"videoId":"BbcDeF12345","title":{"simpleText":"Live"}}
        }},{"content":{"playlistPanelVideoWrapperRenderer":{"primaryRenderer":{
            "playlistPanelVideoRenderer":{
                "videoId":"AbcDeF12345","title":{"simpleText":"夜の虹"},
                "shortBylineText":{"runs":[{"text":"窓辺"}]},"lengthText":{"simpleText":"2:31"}
            }
        }}}}]});
        let track = linked_track(&root, "AbcDeF12345").unwrap();
        assert_eq!(track.title, "夜の虹");
        assert_eq!(track.artist, "窓辺");
        assert_eq!(track.duration_ms, 151_000);
        assert!(linked_track(&root, "abcDeF12345").is_none());
    }

    fn radio_fixture() -> Value {
        serde_json::from_str(include_str!("../fixtures/next_artist_radio_ja.json")).unwrap()
    }

    #[test]
    fn radio_rows_link_every_credited_artist_and_their_album() {
        let tracks = parse_radio_response(&radio_fixture());

        assert_eq!(tracks.len(), 3);
        assert_eq!(
            tracks[0].artist_id.as_deref(),
            Some("UCC_OGcKdYY-aWFvVMFVGbzw")
        );
        assert_eq!(tracks[0].album.as_deref(), Some("YANKEE"));
        assert_eq!(tracks[0].album_id.as_deref(), Some("MPREb_NnSQrGZDyMk"));
        assert_eq!(tracks[1].album, None);
        assert_eq!(tracks[2].artist, "なとり、imase");
        let names: Vec<_> = tracks[2].artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["なとり", "imase"]);
        assert!(tracks[2].artists.iter().all(|a| a.id.is_some()));
    }

    #[test]
    fn radio_queues_a_wrapped_song_once_hand_built_from_next_artist_radio_ja() {
        let mut root = radio_fixture();
        let contents = root
            .pointer_mut(
                "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer\
                 /watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer\
                 /content/playlistPanelRenderer/contents",
            )
            .and_then(Value::as_array_mut)
            .unwrap();
        let song = contents[0]["playlistPanelVideoRenderer"].clone();
        let mut video = song.clone();
        video["videoId"] = json!("videoVersn1");
        video["navigationEndpoint"]["watchEndpoint"]["videoId"] = json!("videoVersn1");
        contents[0] = json!({ "playlistPanelVideoWrapperRenderer": {
            "primaryRenderer": { "playlistPanelVideoRenderer": song },
            "counterpart": [ { "counterpartRenderer": { "playlistPanelVideoRenderer": video } } ]
        } });

        let ids: Vec<_> = parse_radio_response(&root)
            .into_iter()
            .map(|t| t.id)
            .collect();

        assert_eq!(ids, ["kvvpD5ol4jM", "k1d3E1zeVzI", "vxPmk8ueQ1c"]);
    }

    #[test]
    fn a_card_with_two_artists_keeps_both_and_invents_no_album() {
        let card = json!({ "title": { "runs": [ { "text": "JANE DOE" } ] },
            "subtitle": { "runs": [
                { "text": "米津玄師", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCa" } } },
                { "text": "、" },
                { "text": "宇多田ヒカル" },
                { "text": " • " }, { "text": "1億回視聴" }
            ] },
            "navigationEndpoint": { "watchEndpoint": { "videoId": "sPLqsLsooJY" } } });

        let track = track_from_two_row(&card).unwrap();

        assert_eq!(track.artist, "米津玄師、宇多田ヒカル");
        assert_eq!(track.album, None);
        assert_eq!(track.artist_id.as_deref(), Some("UCa"));
        let names: Vec<_> = track.artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["米津玄師", "宇多田ヒカル"]);
    }

    #[test]
    fn a_playlist_header_inside_the_tabs_gives_name_cover_and_owner() {
        let root = json!({ "contents": { "twoColumnBrowseResultsRenderer": {
            "tabs": [ { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "musicResponsiveHeaderRenderer": {
                    "title": { "runs": [ { "text": "R&B クリスマス" } ] },
                    "subtitle": { "runs": [ { "text": "プレイリスト" }, { "text": " • " }, { "text": "2026" } ] },
                    "facepile": { "avatarStackViewModel": { "text": { "content": "YouTube Music" } } },
                    "description": { "musicDescriptionShelfRenderer": { "description": { "runs": [ { "text": "冬の R&B" } ] } } },
                    "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                        { "url": "https://cover", "width": 544 } ] } } }
                } }
            ] } } } } ],
            "secondaryContents": { "sectionListRenderer": { "contents": [
                { "musicPlaylistShelfRenderer": { "contents": [] } }
            ] } }
        } } });

        let out = parse_playlist_response(&root, "VLRDCLAK5uy_x");

        assert_eq!(out.title, "R&B クリスマス");
        assert_eq!(out.author.as_deref(), Some("YouTube Music"));
        assert_eq!(out.description.as_deref(), Some("冬の R&B"));
        assert_eq!(out.cover_url.as_deref(), Some("https://cover"));
    }

    /// YouTube fills the page of an empty playlist with songs it suggests.
    #[test]
    fn suggestions_are_not_the_songs_of_a_playlist() {
        let row = |id: &str| {
            json!({ "musicResponsiveListItemRenderer": {
                "flexColumns": [ { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                    { "text": "Song", "navigationEndpoint": { "watchEndpoint": { "videoId": id } } }
                ] } } } ],
                "playlistItemData": { "videoId": id }
            } })
        };
        let page = |shelf: Value| {
            json!({
                "header": { "musicDetailHeaderRenderer": { "title": { "runs": [ { "text": "Mine" } ] } } },
                "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                    "sectionListRenderer": { "contents": [ shelf ] }
                } } } ] } }
            })
        };
        let suggested = page(json!({ "musicShelfRenderer": {
            "title": { "runs": [ { "text": "おすすめ" } ] },
            "contents": [ row("aaaaaaaaaaa") ]
        } }));
        let empty = parse_playlist_response(&suggested, "PLmine");
        assert_eq!(empty.title, "Mine");
        assert!(empty.tracks.is_empty(), "{:?}", empty.tracks);

        // A list without a heading is the playlist itself.
        let plain = page(json!({ "musicShelfRenderer": { "contents": [ row("bbbbbbbbbbb") ] } }));
        assert_eq!(parse_playlist_response(&plain, "PLmine").tracks.len(), 1);
    }

    #[test]
    fn a_headerless_album_list_is_named_after_its_album() {
        let root =
            serde_json::from_str(include_str!("../fixtures/album_en_as_vlolak_playlist.json"))
                .unwrap();

        let out = parse_playlist_response(&root, "VLOLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ");

        assert_eq!(
            out.title,
            "Black Panther The Album Music From And Inspired By"
        );
        assert_eq!(out.tracks.len(), 4);
        assert_eq!(
            out.cover_url.as_deref(),
            Some(out.tracks[0].thumbnail_url.as_str())
        );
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
        assert_eq!(
            out.tracks[1].artist_id.as_deref(),
            Some("UCI6B8NkZKqlFWoiC_xE-hzA")
        );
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
    fn account_menu_japanese_upsell_is_not_premium() {
        let root = account_menu_root(
            active_account_header(),
            json!({ "accountItem": { "title": { "runs": [
                { "text": "YouTube Premium を無料で試す" }
            ] } } }),
        );
        let status = parse_account_menu(&root);
        assert!(status.signed_in);
        assert!(!status.is_premium);
    }

    #[test]
    fn menu_flags_premium_rejects_upsell_and_accepts_membership() {
        let upsell = [
            "Get Music Premium",
            "Get YouTube Premium",
            "Upgrade",
            "Try it free",
            "Music Premium に登録",
            "YouTube Premium を無料で試す",
            "アップグレード",
            "メンバーシップを取得",
        ];
        for text in upsell {
            assert!(
                !menu_flags_premium(&json!({ "label": { "simpleText": text } })),
                "`{text}` is upsell wording and must not flag premium"
            );
        }
        for text in ["Music Premium", "YouTube Premium", "Music Premium メンバー"] {
            assert!(
                menu_flags_premium(&json!({ "label": { "simpleText": text } })),
                "`{text}` is a membership badge"
            );
        }
    }

    #[test]
    fn premium_flag_starts_false_and_resets_on_sign_out() {
        let client = MusicClient::new("en");
        assert!(!client.is_premium());
        client.set_premium(true);
        assert!(client.is_premium());

        // Signing out clears the premium flag along with the session.
        client.set_auth(None);
        assert!(!client.is_premium());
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

    fn chart_card(title: &str, browse_id: &str) -> Value {
        json!({
            "musicTwoRowItemRenderer": {
                "title": { "runs": [ { "text": title } ] },
                "navigationEndpoint": { "browseEndpoint": { "browseId": browse_id } }
            }
        })
    }

    #[test]
    fn extracts_chart_playlist_ids() {
        let root = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
            { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "musicCarouselShelfRenderer": { "contents": [
                    chart_card("トップ 100 ソング", "VLPLdaily-top-jp"),
                    chart_card("人気上昇中", "VLRDtrending-jp")
                ] } },
                { "musicCarouselShelfRenderer": { "contents": [
                    chart_card("Top 100 Songs Global", "VLPLtop-global"),
                    chart_card("Top songs live from the studio", "VLPLlive-only")
                ] } }
            ] } } } } ] } } });
        let (top, trending) = extract_chart_playlist_ids(&root);
        assert_eq!(
            top.as_deref(),
            Some("VLPLdaily-top-jp"),
            "first keyword hit wins"
        );
        assert_eq!(trending.as_deref(), Some("VLRDtrending-jp"));
    }

    #[test]
    fn chart_playlist_ids_skip_live_only_when_general_exists() {
        let root = json!({ "contents": [
            chart_card("Live Top 100", "VLPLlive"),
            chart_card("デイリー トップソング", "VLPLdaily")
        ] });
        let (top, trending) = extract_chart_playlist_ids(&root);
        assert_eq!(top.as_deref(), Some("VLPLdaily"));
        assert_eq!(trending, None);

        // With no general list, a live-only one is still the last resort.
        let live_only = json!({ "contents": [chart_card("Live Top 100", "VLPLlive")] });
        let (top, _) = extract_chart_playlist_ids(&live_only);
        assert_eq!(top.as_deref(), Some("VLPLlive"));

        // `VLPL` / `VLOLAK` ids match when the title gives no hint.
        let prefix_only = json!({ "contents": [chart_card("Great Hits", "VLOLAK5uy_prefix")] });
        let (top, _) = extract_chart_playlist_ids(&prefix_only);
        assert_eq!(top.as_deref(), Some("VLOLAK5uy_prefix"));

        assert_eq!(extract_chart_playlist_ids(&json!({})), (None, None));
    }

    #[test]
    fn chart_trending_pick_is_distinct_from_top() {
        let root = json!({ "contents": [
            chart_card("Top 100", "VLRDtop"),
            chart_card("Trending", "VLRDtop"),
            chart_card("Viral", "VLRDviral")
        ] });
        let (top, trending) = extract_chart_playlist_ids(&root);
        assert_eq!(top.as_deref(), Some("VLRDtop"));
        assert_eq!(
            trending.as_deref(),
            Some("VLRDviral"),
            "trending skips the top id"
        );

        // A title hitting both hint sets counts as top, not trending.
        let both = json!({ "contents": [
            chart_card("Top 100 Trending", "VLRDhot1"),
            chart_card("Viral Hits", "VLRDhot2")
        ] });
        let (top, trending) = extract_chart_playlist_ids(&both);
        assert_eq!(top.as_deref(), Some("VLRDhot1"));
        assert_eq!(trending.as_deref(), Some("VLRDhot2"));
    }

    #[test]
    fn parses_timed_ytmusic_lyrics() {
        let root = json!({
            "frameworkUpdates": { "entityBatchUpdate": { "mutations": [
                { "payload": { "timedLyricsModel": { "lyricsData": { "timedLyricsData": [
                    { "lyricLine": "Second line", "cueRange": {
                        "startTimeMilliseconds": 4000, "endTimeMilliseconds": 8000
                    } },
                    { "lyricLine": "First line", "cueRange": {
                        "startTimeMilliseconds": "1000", "endTimeMilliseconds": "4000"
                    } }
                ] } } } }
            ] } }
        });
        let bundle = parse_ytmusic_lyrics("v1234567890", &root).expect("timed lyrics parsed");
        assert_eq!(bundle.track_id, "v1234567890");
        assert!(bundle.synced);
        assert_eq!(bundle.source, "ytmusic");
        assert_eq!(bundle.lines.len(), 2);
        assert_eq!(bundle.lines[0].time_ms, 1000);
        assert_eq!(bundle.lines[0].end_ms, Some(4000));
        assert_eq!(bundle.lines[0].text, "First line");
        assert_eq!(bundle.lines[1].time_ms, 4000);
        assert_eq!(bundle.plain.as_deref(), Some("First line\nSecond line"));
    }

    #[test]
    fn parses_plain_ytmusic_lyrics() {
        let root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
                { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                    { "musicDescriptionShelfRenderer": {
                        "description": { "runs": [ { "text": "Line one\n" }, { "text": "Line two" } ] },
                        "footer": { "runs": [ { "text": "Lyrics provided by" } ] }
                    } }
                ] } } } } ] } }
        });
        let bundle = parse_ytmusic_lyrics("v1234567890", &root).expect("plain lyrics parsed");
        assert_eq!(bundle.track_id, "v1234567890");
        assert!(!bundle.synced);
        assert_eq!(bundle.source, "ytmusic");
        assert!(bundle.lines.is_empty());
        assert_eq!(bundle.plain.as_deref(), Some("Line one\nLine two"));
    }

    #[test]
    fn ytmusic_lyrics_missing_is_none() {
        assert_eq!(parse_ytmusic_lyrics("v1234567890", &json!({})), None);
        assert_eq!(parse_ytmusic_lyrics("v1234567890", &json!(null)), None);
    }

    #[test]
    fn explore_genre_chips_skip_nav_tabs() {
        let explore = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
                { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                    { "musicCarouselShelfRenderer": { "contents": [
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "New releases" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Charts" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Moods & genres" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Podcasts" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "ニューリリース" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "チャート" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Pop" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Hip-hop" } ] } } },
                        { "musicNavigationButtonRenderer": { "buttonText": { "runs": [ { "text": "Pop" } ] } } }
                    ] } }
                ] } } } } ] } }
        });
        let mut genres: Vec<String> = Vec::new();
        merge_explore_genre_chips(&mut genres, &explore);
        assert_eq!(genres, vec!["Pop".to_string(), "Hip-hop".to_string()]);

        // Existing labels are kept and never duplicated.
        let mut existing = vec!["Jazz".to_string()];
        merge_explore_genre_chips(&mut existing, &explore);
        assert_eq!(
            existing,
            vec!["Jazz".to_string(), "Pop".to_string(), "Hip-hop".to_string()]
        );
    }

    #[test]
    fn premium_locked_items_are_flagged() {
        let grey = json!({ "musicItemRendererDisplayPolicy": "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT" });
        assert!(item_is_unplayable_or_premium_locked(&grey));

        let premium_badge = json!({ "badges": [
            { "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_PREMIUM" } } }
        ] });
        assert!(item_is_unplayable_or_premium_locked(&premium_badge));

        let members_badge = json!({ "badges": [
            { "musicInlineBadgeRenderer": { "icon": { "iconType": "MEMBERS_ONLY" } } }
        ] });
        assert!(item_is_unplayable_or_premium_locked(&members_badge));

        let unavailable_icon = json!({ "badges": [
            { "musicInlineBadgeRenderer": { "icon": { "iconType": "UNAVAILABLE" } } }
        ] });
        assert!(item_is_unplayable_or_premium_locked(&unavailable_icon));

        let premium_label = json!({ "musicItemThumbnailOverlayRenderer": {
            "content": { "musicPlayButtonRenderer": {
                "accessibilityPlayData": { "accessibilityData": {
                    "label": "Play Song A - Music Premium"
                } }
            } }
        } });
        assert!(item_is_unplayable_or_premium_locked(&premium_label));

        let members_label = json!({ "overlay": { "musicItemThumbnailOverlayRenderer": {
            "content": { "musicPlayButtonRenderer": {
                "accessibilityPlayData": { "accessibilityData": {
                    "label": "Play Song B - Members only"
                } }
            } }
        } } });
        assert!(item_is_unplayable_or_premium_locked(&members_label));
    }

    #[test]
    fn playable_items_are_not_flagged() {
        let normal = json!({ "musicTwoRowItemRenderer": {
            "title": { "runs": [ { "text": "Normal Song" } ] },
            "subtitle": { "runs": [ { "text": "Normal Artist" } ] },
            "navigationEndpoint": { "watchEndpoint": { "videoId": "nnnnnnnnnnn" } },
            "badges": [ { "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } } ],
            "overlay": { "musicItemThumbnailOverlayRenderer": {
                "content": { "musicPlayButtonRenderer": {
                    "accessibilityPlayData": { "accessibilityData": {
                        "label": "Play Normal Song by Normal Artist"
                    } }
                } }
            } }
        } });
        assert!(!item_is_unplayable_or_premium_locked(&normal));
        assert!(!item_is_unplayable_or_premium_locked(&json!({})));
        assert!(!item_is_unplayable_or_premium_locked(&json!(null)));
    }

    #[test]
    fn normalizes_privacy_status() {
        assert_eq!(normalize_privacy_status("public"), "PUBLIC");
        assert_eq!(normalize_privacy_status(" PUBLIC "), "PUBLIC");
        assert_eq!(normalize_privacy_status("unlisted"), "UNLISTED");
        assert_eq!(normalize_privacy_status("Unlisted"), "UNLISTED");
        assert_eq!(normalize_privacy_status("private"), "PRIVATE");
        assert_eq!(normalize_privacy_status(""), "PRIVATE");
        assert_eq!(normalize_privacy_status("friends_only"), "PRIVATE");
    }

    #[test]
    fn strips_playlist_vl_prefix() {
        assert_eq!(strip_playlist_prefix("VLPLabc123"), "PLabc123");
        assert_eq!(strip_playlist_prefix("  VLPLabc123  "), "PLabc123");
        assert_eq!(strip_playlist_prefix("PLabc123"), "PLabc123");
        assert_eq!(strip_playlist_prefix("  "), "");
    }

    #[test]
    fn builds_create_playlist_body() {
        let body = build_create_playlist_body(
            "  Late Night Mix  ",
            "  Chill tracks  ",
            "unlisted",
            &[
                "  vid1  ".to_string(),
                "".to_string(),
                "   ".to_string(),
                "vid2".to_string(),
            ],
        );
        assert_eq!(
            body,
            json!({
                "title": "Late Night Mix",
                "description": "Chill tracks",
                "privacyStatus": "UNLISTED",
                "videoIds": ["vid1", "vid2"],
            })
        );
    }

    #[test]
    fn builds_edit_playlist_add_and_remove_bodies() {
        let add_body = build_edit_playlist_add_body(
            "VLPLxyz",
            &["  v1 ".to_string(), "".to_string(), "v2".to_string()],
        );
        assert_eq!(
            add_body,
            json!({
                "playlistId": "PLxyz",
                "actions": [
                    { "action": "ACTION_ADD_VIDEO", "addedVideoId": "v1" },
                    { "action": "ACTION_ADD_VIDEO", "addedVideoId": "v2" },
                ],
            })
        );

        let remove_with_set = build_edit_playlist_remove_body("VLPLxyz", " v1 ", Some(" set1 "));
        assert_eq!(
            remove_with_set,
            json!({
                "playlistId": "PLxyz",
                "actions": [
                    {
                        "action": "ACTION_REMOVE_VIDEO",
                        "removedVideoId": "v1",
                        "setVideoId": "set1",
                    }
                ],
            })
        );

        let remove_by_video = build_edit_playlist_remove_body("PLxyz", "v1", None);
        assert_eq!(
            remove_by_video,
            json!({
                "playlistId": "PLxyz",
                "actions": [
                    {
                        "action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID",
                        "removedVideoId": "v1",
                    }
                ],
            })
        );
    }

    #[test]
    fn extracts_created_playlist_id() {
        assert_eq!(
            extract_created_playlist_id(&json!({ "playlistId": " PLcreated123 " })),
            Some("PLcreated123".to_string())
        );
        assert_eq!(
            extract_created_playlist_id(&json!({ "playlistId": "   " })),
            None
        );
        assert_eq!(extract_created_playlist_id(&json!({})), None);
    }

    #[tokio::test]
    async fn cloud_playlist_mutations_require_auth() {
        let client = MusicClient::new("en-US");
        assert!(!client.is_authenticated());

        let create_err = client
            .create_cloud_playlist("Title", "Desc", "private", &[])
            .await
            .expect_err("signed-out create should fail");
        assert!(matches!(create_err, InnerTubeError::NotConfigured(_)));

        let add_err = client
            .add_tracks_to_cloud_playlist("PL123", &["v1".to_string()])
            .await
            .expect_err("signed-out add should fail");
        assert!(matches!(add_err, InnerTubeError::NotConfigured(_)));

        let remove_err = client
            .remove_track_from_cloud_playlist("PL123", "v1", None)
            .await
            .expect_err("signed-out remove should fail");
        assert!(matches!(remove_err, InnerTubeError::NotConfigured(_)));
    }

    #[test]
    fn extracts_genre_chips_with_params_and_parses_category_charts() {
        let explore = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
                { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                    { "musicCarouselShelfRenderer": { "contents": [
                        { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "Charts" } ] },
                            "clickCommand": { "browseEndpoint": { "browseId": "FEmusic_charts" } }
                        } },
                        { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "J-Pop" } ] },
                            "clickCommand": { "browseEndpoint": {
                                "browseId": "FEmusic_moods_and_genres_category",
                                "params": "ggMPOg1u_jpop"
                            } }
                        } },
                        { "musicNavigationButtonRenderer": {
                            "buttonText": { "runs": [ { "text": "J-Pop" } ] },
                            "clickCommand": { "browseEndpoint": {
                                "browseId": "FEmusic_moods_and_genres_category",
                                "params": "dup"
                            } }
                        } }
                    ] } }
                ] } } } } ] } }
        });
        let chips = extract_genre_chips(&explore);
        assert_eq!(
            chips,
            vec![MusicGenreChip {
                label: "J-Pop".to_string(),
                params: Some("ggMPOg1u_jpop".to_string()),
            }]
        );

        let category_root = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
                { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "曲" } ] }
                        } },
                        "contents": [ { "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "song_a_00001" } },
                            "flexColumns": [
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Midnight Track" } ] } } },
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": "Artist A" } ] } } }
                            ]
                        } } ]
                    } },
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "おすすめの再生リスト" } ] }
                        } },
                        "contents": [
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "Community Chill" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLcommunity123" } }
                            } },
                            { "musicTwoRowItemRenderer": {
                                "title": { "runs": [ { "text": "J-Hits!" } ] },
                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLRDCLAK5uy_jhits" } }
                            } }
                        ]
                    } },
                    { "musicCarouselShelfRenderer": {
                        "header": { "musicCarouselShelfBasicHeaderRenderer": {
                            "title": { "runs": [ { "text": "ミュージック ビデオ" } ] }
                        } },
                        "contents": [ { "musicTwoRowItemRenderer": {
                            "title": { "runs": [ { "text": "MV Hit" } ] },
                            "subtitle": { "runs": [ { "text": "Artist B" } ] },
                            "navigationEndpoint": { "watchEndpoint": { "videoId": "mv_b_0000002" } }
                        } } ]
                    } }
                ] } } } } ] } }
        });

        let (parsed, pls) = parse_genre_category_charts(&category_root, "jp", "J-Pop");
        assert_eq!(parsed.country, "JP");
        assert_eq!(parsed.genre.as_deref(), Some("J-Pop"));
        assert_eq!(parsed.top_tracks.len(), 1);
        assert_eq!(parsed.top_tracks[0].id, "song_a_00001");
        assert_eq!(parsed.trending_videos.len(), 1);
        assert_eq!(parsed.trending_videos[0].id, "mv_b_0000002");
        assert_eq!(
            pls,
            vec![
                "VLRDCLAK5uy_jhits".to_string(),
                "VLPLcommunity123".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn a_request_for_one_account_never_goes_out_for_another() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let client = MusicClient::new("en-US").with_api_base(base);
        let sign_in = |name: &str| {
            let cookie = crate::auth::AuthCookie {
                name: "SAPISID".into(),
                value: name.into(),
                domain: "youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: None,
            };
            client.set_auth(Some(YouTubeAuthSession {
                cookies: vec![cookie],
                auth_user: 0,
            }));
        };
        sign_in("first-account");
        let first = client.for_this_account();
        sign_in("second-account");

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 16 * 1024];
            let length = socket.read(&mut request).await.unwrap();
            let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            socket.write_all(answer).await.unwrap();
            String::from_utf8_lossy(&request[..length]).into_owned()
        });
        first.set_like_status("song", true).await.unwrap();
        let request = server.await.unwrap();
        assert!(request.contains("first-account"), "{request}");
        assert!(!request.contains("second-account"), "{request}");
    }

    #[tokio::test]
    async fn library_playlists_paginates_continuations_and_breaks_cycles() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let page1 = json!({
            "contents": { "sectionListRenderer": {
                "contents": [{ "gridRenderer": { "items": [
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist One" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLpage1" } }
                    } },
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist Two" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLpage2" } }
                    } }
                ] } }],
                "continuations": [{ "nextContinuationData": { "continuation": "tok-page-2" } }]
            } }
        });
        let page2 = json!({
            "continuationContents": { "gridContinuation": {
                "items": [
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist Two Duplicate" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLpage2" } }
                    } },
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist Three" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPLpage3" } }
                    } },
                    { "continuationItemRenderer": {
                        "continuationEndpoint": { "continuationCommand": { "token": "tok-page-2" } }
                    } }
                ]
            } }
        });

        let server = tokio::spawn(async move {
            for payload in [page1, page2] {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = payload.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let client = MusicClient::new("en-US").with_api_base(format!("http://127.0.0.1:{port}"));
        let all = client
            .library_playlists()
            .await
            .expect("paginated playlists");
        server.await.expect("mock server done");

        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["VLPLpage1", "VLPLpage2", "VLPLpage3"]);
    }

    #[tokio::test]
    async fn library_playlists_propagates_visitor_data_and_stops_on_duplicate_page() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let page1 = json!({
            "responseContext": { "visitorData": "CgtLibVisitor999" },
            "contents": { "sectionListRenderer": {
                "contents": [{ "gridRenderer": { "items": [
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist One" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL1" } }
                    } }
                ] } }],
                "continuations": [{ "nextContinuationData": { "continuation": "tok-2" } }]
            } }
        });
        let page2 = json!({
            "continuationContents": { "gridContinuation": {
                "items": [
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist Two" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL2" } }
                    } },
                    { "continuationItemRenderer": {
                        "continuationEndpoint": { "continuationCommand": { "token": "tok-3" } }
                    } }
                ]
            } }
        });
        let page3 = json!({
            "continuationContents": { "gridContinuation": {
                "items": [
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist One Again" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL1" } }
                    } },
                    { "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Playlist Two Again" }] },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL2" } }
                    } },
                    { "continuationItemRenderer": {
                        "continuationEndpoint": { "continuationCommand": { "token": "tok-4" } }
                    } }
                ]
            } }
        });

        let server = tokio::spawn(async move {
            let mut captured = Vec::new();
            for payload in [page1, page2, page3] {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut raw = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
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
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                captured.push(String::from_utf8_lossy(&raw).into_owned());
                let body = payload.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
            captured
        });

        let client = MusicClient::with_auth("en-US", crate::auth::shared_auth(), true)
            .with_api_base(format!("http://127.0.0.1:{port}"));
        let all = client
            .library_playlists()
            .await
            .expect("paginated playlists");
        let captured = server.await.expect("mock server done");

        assert_eq!(captured.len(), 3);
        for req in &captured[1..] {
            let (head, body) = req.split_once("\r\n\r\n").expect("http framing");
            assert!(
                head.to_ascii_lowercase()
                    .contains("x-goog-visitor-id: cgtlibvisitor999"),
                "{head}"
            );
            assert!(
                body.contains("\"visitorData\":\"CgtLibVisitor999\""),
                "{body}"
            );
        }
        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["VLPL1", "VLPL2"]);
    }
}
