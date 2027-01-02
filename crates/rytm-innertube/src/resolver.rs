//! Multi-tier stream resolver.
//!
//! Tier 1 — InnerTube `/youtubei/v1/player`: with a signed-in session the
//! authenticated `TVHTML5` / `VISIONOS` / `WEB_REMIX` clients are tried first
//! (they unlock Music-Premium-only tracks), then the keyless `VISIONOS` /
//! `IOS` / `ANDROID_VR` client payloads, extracting direct (non-ciphered)
//! URLs from `streamingData.{formats,adaptiveFormats}`.
//! Tier 2 — automatic `yt-dlp -J` metadata fallback, discovered from the
//! configured path, `PATH`, or the agent-reach venv.
//! Tier 3 — optional Invidious REST API (`/api/v1/videos/:id`).
//!
//! Results are memoised in an in-memory TTL cache.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Mutex, RwLock};
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use rytm_core::{CaptionTrack, VideoFormatInfo, VideoStreamCatalog};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::error::{InnerTubeError, Result};
use crate::util::{DESKTOP_UA, runs_text, split_mime, value_u64, walk};

const YT_PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
/// InnerTube player endpoint for YouTube Music (`WEB_REMIX` axis).
const YT_MUSIC_PLAYER_URL: &str = "https://music.youtube.com/youtubei/v1/player?prettyPrint=false";
const YT_SW_JS_DATA_URL: &str = "https://www.youtube.com/sw.js_data";
/// Auth origin for the InnerTube player tier (`WEB` axis).
const YT_WEB_ORIGIN: &str = "https://www.youtube.com";
/// Auth origin for YouTube Music InnerTube requests (`WEB_REMIX` axis).
const YT_MUSIC_ORIGIN: &str = "https://music.youtube.com";
/// yt-dlp metadata fetch deadline.
const YTDLP_TIMEOUT: Duration = Duration::from_secs(60);
/// yt-dlp discovery probe deadline.
const YTDLP_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Default cache TTL; YouTube stream URLs typically stay valid for hours.
const DEFAULT_TTL: Duration = Duration::from_secs(6 * 3600);
/// Maximum cached entries before an expired-only sweep.
const CACHE_MAX_ENTRIES: usize = 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A resolved, directly playable stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedStream {
    pub url: String,
    pub mime_type: String,
    pub content_length: Option<u64>,
    pub bitrate: u64,
    pub codec: String,
    pub is_video: bool,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub loudness_lkfs: Option<f32>,
    #[serde(default)]
    pub itag: Option<u32>,
    #[serde(default)]
    pub is_hls: bool,
    /// Upstream User-Agent associated with the resolved client URL.
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// Optional configuration for the resolver.
#[derive(Debug, Clone, Default)]
pub struct ResolverConfig {
    /// Explicit yt-dlp executable path; takes precedence over discovery.
    pub yt_dlp_path: Option<PathBuf>,
    /// Netscape cookie jar passed to yt-dlp via `--cookies`.
    pub cookies_path: Option<String>,
    /// Base URL of an Invidious instance (tier 3); empty disables the tier.
    pub invidious_url: Option<String>,
    /// Cache TTL override.
    pub cache_ttl: Option<Duration>,
    /// Private directory for ephemeral Netscape cookie exports passed to `yt-dlp`.
    pub cookie_export_dir: Option<PathBuf>,
    /// Ask nobody outside of this PC, see [`crate::http_client_builder`]. For tests.
    pub loopback_only: bool,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    video_id: String,
    stream: ResolvedStream,
    expires_at: SystemTime,
}

#[derive(Debug, Clone)]
struct CatalogCacheEntry {
    candidates: Vec<StreamCandidate>,
    captions: Vec<CaptionTrack>,
    expires_at: SystemTime,
}

#[derive(Clone)]
enum FlightError {
    HttpStatus(u16),
    TimedOut(String),
    NoStream(String),
    Unreachable(String),
    BotCheck,
}

impl FlightError {
    fn from_err(e: &InnerTubeError) -> Self {
        match e {
            InnerTubeError::HttpStatus(code) => Self::HttpStatus(*code),
            InnerTubeError::TimedOut(msg) => Self::TimedOut(msg.clone()),
            // Keep the raw detail: `NoStream`'s Display already prepends the
            // standard prefix once, so storing `other.to_string()` here used
            // to nest it ("no playable stream found for no playable stream
            // found for …") for every follower of the flight.
            InnerTubeError::NoStream(inner) => Self::NoStream(inner.clone()),
            InnerTubeError::Unreachable(inner) => Self::Unreachable(inner.clone()),
            InnerTubeError::BotCheck => Self::BotCheck,
            other if other.is_unreachable() => Self::Unreachable(other.to_string()),
            other => Self::NoStream(other.to_string()),
        }
    }

    fn into_err(self) -> InnerTubeError {
        match self {
            Self::HttpStatus(code) => InnerTubeError::HttpStatus(code),
            Self::TimedOut(msg) => InnerTubeError::TimedOut(msg),
            Self::NoStream(msg) => InnerTubeError::NoStream(msg),
            Self::Unreachable(msg) => InnerTubeError::Unreachable(msg),
            Self::BotCheck => InnerTubeError::BotCheck,
        }
    }
}

/// Prefix-free rendering of one tier failure, for combined multi-tier
/// messages (`NoStream` stores its raw detail; other variants render
/// concisely via their `Display`).
fn tier_error_text(e: &InnerTubeError) -> String {
    match e {
        InnerTubeError::NoStream(detail) => detail.clone(),
        other => other.to_string(),
    }
}

/// Whether yt-dlp heard that YouTube wants to see that nobody is a bot.
fn names_a_bot_check(ytdlp: &InnerTubeError) -> bool {
    ytdlp.to_string().contains("not a bot")
}

/// Whether YouTube said why the video does not play, as in "abc (UNPLAYABLE: not here)".
fn states_a_reason(detail: &str) -> bool {
    let bracket = detail.split_once('(');
    bracket.is_some_and(|(_, status)| status.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// Why the player clients gave no stream. Once all of them failed, the most telling reason counts.
#[derive(Default)]
struct Refusals {
    /// Music Premium or a membership, heard with a login.
    premium: Option<InnerTubeError>,
    bot_check: bool,
    /// There were streams, but none could be fetched. So the video itself is fine, whatever
    /// another client says about it.
    stream: Option<InnerTubeError>,
    /// Not playable, heard with a login.
    unplayable: Option<InnerTubeError>,
    other: Option<InnerTubeError>,
}

impl Refusals {
    fn client_said(&mut self, error: InnerTubeError, logged_in: bool) {
        if matches!(error, InnerTubeError::BotCheck) {
            self.bot_check = true;
        } else if logged_in && is_premium_members_error(&error) {
            self.premium.get_or_insert(error);
        } else if logged_in
            && error
                .to_string()
                .to_ascii_lowercase()
                .contains("unplayable")
        {
            self.unplayable.get_or_insert(error);
        } else {
            self.other = Some(error);
        }
    }

    fn into_error(self, video_id: &str) -> InnerTubeError {
        self.premium
            .or(self.bot_check.then_some(InnerTubeError::BotCheck))
            .or(self.stream)
            .or(self.unplayable)
            .or(self.other)
            .unwrap_or_else(|| InnerTubeError::NoStream(video_id.to_string()))
    }
}

/// Whether yt-dlp says that the video itself is the problem.
fn blames_the_video(ytdlp: &InnerTubeError) -> bool {
    let text = ytdlp.to_string().to_ascii_lowercase();
    [
        "video unavailable",
        "video is unavailable",
        "video is not available",
        "private video",
        "video is private",
        "members",
        "music premium",
        "has been removed",
        "copyright",
        "confirm your age",
    ]
    .iter()
    .any(|reason| text.contains(reason))
}

/// Combine two tier failures into one concise, single-wrapped `NoStream`. When YouTube did not
/// answer, yt-dlp could not reach it either, and the result stays a connection failure. When a
/// stream was refused and yt-dlp does not blame the video, the refusal stays what it is. A bot
/// check, whoever heard of it, is about the connection.
fn combine_tier_errors(first: &InnerTubeError, second: &InnerTubeError) -> InnerTubeError {
    let detail = format!(
        "{}; yt-dlp: {}",
        tier_error_text(first),
        tier_error_text(second),
    );
    match first {
        InnerTubeError::BotCheck => InnerTubeError::BotCheck,
        _ if first.is_unreachable() => InnerTubeError::Unreachable(detail),
        InnerTubeError::HttpStatus(_) if names_a_bot_check(second) => InnerTubeError::BotCheck,
        InnerTubeError::NoStream(detail)
            if !states_a_reason(detail) && names_a_bot_check(second) =>
        {
            InnerTubeError::BotCheck
        }
        InnerTubeError::HttpStatus(status) if !blames_the_video(second) => {
            InnerTubeError::HttpStatus(*status)
        }
        _ => InnerTubeError::no_stream(detail),
    }
}

/// True when a yt-dlp failure names the Music Premium / membership gating —
/// tracks a cookieless retry can never play, so the failure must be retried
/// against `music.youtube.com` with the session jar (or reported as-is)
/// instead of masked by a cookieless error.
fn is_premium_members_error(err: &InnerTubeError) -> bool {
    let text = err.to_string().to_ascii_lowercase();
    text.contains("music premium") || text.contains("members")
}

type FlightResult<V> = std::result::Result<V, FlightError>;

/// Coalesces concurrent async resolutions for the same key so InnerTube is only
/// hit once while remaining cancellation-safe if the leader future is dropped.
struct SingleFlight<V: Clone> {
    flights: Mutex<HashMap<String, watch::Receiver<Option<FlightResult<V>>>>>,
}

impl<V: Clone> SingleFlight<V> {
    fn new() -> Self {
        Self {
            flights: Mutex::new(HashMap::new()),
        }
    }

    async fn run_coalesced<F, Fut>(&self, key: String, mut work: F) -> Result<V>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<V>>,
    {
        loop {
            enum Role<V: Clone> {
                Leader(watch::Sender<Option<FlightResult<V>>>),
                Follower(watch::Receiver<Option<FlightResult<V>>>),
            }
            let role = {
                let mut map = self.flights.lock();
                if let Some(rx) = map.get(&key) {
                    Role::Follower(rx.clone())
                } else {
                    let (tx, rx) = watch::channel(None);
                    map.insert(key.clone(), rx);
                    Role::Leader(tx)
                }
            };
            match role {
                Role::Leader(tx) => {
                    struct Guard<'a, V: Clone> {
                        flights:
                            &'a Mutex<HashMap<String, watch::Receiver<Option<FlightResult<V>>>>>,
                        key: String,
                        completed: bool,
                    }
                    impl<V: Clone> Drop for Guard<'_, V> {
                        fn drop(&mut self) {
                            if !self.completed {
                                self.flights.lock().remove(&self.key);
                            }
                        }
                    }

                    let mut guard = Guard {
                        flights: &self.flights,
                        key: key.clone(),
                        completed: false,
                    };
                    let res = work().await;
                    self.flights.lock().remove(&guard.key);
                    guard.completed = true;
                    let shared = match &res {
                        Ok(v) => Ok(v.clone()),
                        Err(e) => Err(FlightError::from_err(e)),
                    };
                    let _ = tx.send(Some(shared));
                    return res;
                }
                Role::Follower(mut rx) => {
                    if let Some(res) = rx.borrow().clone() {
                        return res.map_err(FlightError::into_err);
                    }
                    match rx.changed().await {
                        Ok(()) => {
                            if let Some(res) = rx.borrow().clone() {
                                return res.map_err(FlightError::into_err);
                            }
                        }
                        Err(_) => continue,
                    }
                }
            }
        }
    }
}

/// 3-tier stream resolver with an in-memory TTL cache.
pub struct StreamResolver {
    http: reqwest::Client,
    config: ResolverConfig,
    cache: RwLock<HashMap<String, CacheEntry>>,
    catalog_cache: RwLock<HashMap<String, CatalogCacheEntry>>,
    in_flight_stream: SingleFlight<ResolvedStream>,
    in_flight_catalog: SingleFlight<CatalogCacheEntry>,
    /// Coalesces concurrent `visitorData` fetches into one `sw.js_data`
    /// request, warmed eagerly via [`StreamResolver::warm_visitor_data`].
    in_flight_visitor: SingleFlight<Option<String>>,
    ytdlp_exe: RwLock<Option<PathBuf>>,
    visitor_data: RwLock<Option<(String, Instant)>>,
    /// When YouTube last answered with a bot check. Every further question makes it more
    /// suspicious, so nothing asks for a stream again until [`Self::forget_bot_check`].
    bot_check: Mutex<Option<Instant>>,
    /// Live sign-in slot; shared with the other rytm clients when wired
    /// through [`crate::client::InnerTubeClient`].
    auth: SharedAuth,
}

impl StreamResolver {
    pub fn new(config: ResolverConfig) -> Self {
        Self::with_auth(config, crate::auth::shared_auth())
    }

    /// Build with a caller-provided live auth slot, so sign-in / sign-out
    /// takes effect immediately across clients sharing it.
    pub fn with_auth(config: ResolverConfig, auth: SharedAuth) -> Self {
        let http = crate::http_client_builder(config.loopback_only)
            .timeout(Duration::from_secs(20))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            config,
            cache: RwLock::new(HashMap::new()),
            catalog_cache: RwLock::new(HashMap::new()),
            in_flight_stream: SingleFlight::new(),
            in_flight_catalog: SingleFlight::new(),
            in_flight_visitor: SingleFlight::new(),
            ytdlp_exe: RwLock::new(None),
            visitor_data: RwLock::new(None),
            bot_check: Mutex::new(None),
            auth,
        }
    }

    /// The shared auth slot handle (for [`crate::client::InnerTubeClient`]).
    pub(crate) fn auth_handle(&self) -> &SharedAuth {
        &self.auth
    }

    /// Replace the live auth session (sign-in / sign-out). The stream cache
    /// is cleared whenever the session identity changes, so URLs resolved
    /// under the previous auth state are never replayed.
    pub fn set_auth(&self, session: Option<YouTubeAuthSession>) {
        let previous = self.auth.read().clone();
        *self.auth.write() = session.clone();
        if previous != session {
            self.clear_cache();
            self.forget_bot_check(Duration::ZERO);
        }
    }

    /// Asks YouTube again although it wanted to see that nobody is a bot, if that was at least
    /// `rest` ago. For streams that the listener is waiting for.
    pub fn forget_bot_check(&self, rest: Duration) {
        self.bot_check.lock().take_if(|at| at.elapsed() >= rest);
    }

    /// True while a signed-in session is currently loaded.
    pub fn is_authenticated(&self) -> bool {
        self.auth
            .read()
            .as_ref()
            .is_some_and(YouTubeAuthSession::is_authenticated)
    }

    /// Pre-warm the shared `visitorData` token (a single coalesced
    /// `sw.js_data` fetch) so the first stream resolution never pays for it.
    /// Safe to call on startup and repeatedly: in-flight fetches coalesce and
    /// the cached token is reused until it expires.
    pub async fn warm_visitor_data(&self) {
        self.get_visitor_data("").await;
    }

    /// Snapshot of the current session, filtered to authenticated ones.
    fn auth_snapshot(&self) -> Option<YouTubeAuthSession> {
        self.auth
            .read()
            .clone()
            .filter(YouTubeAuthSession::is_authenticated)
    }

    /// The active resolver configuration.
    pub fn config(&self) -> &ResolverConfig {
        &self.config
    }

    /// Number of cached entries.
    pub fn cache_len(&self) -> usize {
        self.cache.read().len()
    }

    /// Drop every cached stream and catalog entry.
    pub fn clear_cache(&self) {
        self.cache.write().clear();
        self.catalog_cache.write().clear();
    }

    /// Remove cached audio, video, and catalog entries for `video_id`.
    pub fn invalidate(&self, video_id: &str) {
        let id = video_id.trim();
        if id.is_empty() {
            return;
        }
        self.cache.write().retain(|_, entry| entry.video_id != id);
        self.catalog_cache.write().remove(id);
    }

    fn ttl(&self) -> Duration {
        self.config.cache_ttl.unwrap_or(DEFAULT_TTL)
    }

    fn cache_key(video_id: &str, want_video: bool) -> String {
        format!("{}:{video_id}", if want_video { "v" } else { "a" })
    }

    fn cache_key_for_video_query(
        video_id: &str,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> String {
        match (itag, max_height) {
            (Some(it), _) => format!("v:{video_id}:itag:{it}"),
            (None, Some(h)) => format!("v:{video_id}:h:{h}"),
            (None, None) => Self::cache_key(video_id, true),
        }
    }

    fn cache_get(&self, key: &str) -> Option<ResolvedStream> {
        let now = SystemTime::now();
        let guard = self.cache.read();
        guard
            .get(key)
            .filter(|e| e.expires_at > now)
            .map(|e| e.stream.clone())
    }

    fn cache_store(&self, key: String, video_id: String, stream: ResolvedStream) {
        let now = SystemTime::now();
        let expires_at = compute_expires_at(now, self.ttl(), &stream.url);
        let mut guard = self.cache.write();
        guard.insert(
            key,
            CacheEntry {
                video_id,
                stream,
                expires_at,
            },
        );
        if guard.len() > CACHE_MAX_ENTRIES {
            guard.retain(|_, e| e.expires_at > now);
        }
    }

    fn catalog_cache_get(&self, video_id: &str) -> Option<CatalogCacheEntry> {
        let now = SystemTime::now();
        self.catalog_cache
            .read()
            .get(video_id)
            .filter(|e| e.expires_at > now)
            .cloned()
    }

    fn catalog_cache_store(&self, video_id: String, entry: CatalogCacheEntry) {
        let now = SystemTime::now();
        let mut guard = self.catalog_cache.write();
        guard.insert(video_id, entry);
        if guard.len() > CACHE_MAX_ENTRIES {
            guard.retain(|_, e| e.expires_at > now);
        }
    }

    /// Resolve the best audio-only stream for a video.
    pub async fn resolve_audio(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolve(video_id, false).await
    }

    /// Resolve the best video stream for a video.
    pub async fn resolve_video(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolve(video_id, true).await
    }

    /// Resolve all direct video formats, best audio itag, and caption tracks.
    pub async fn resolve_video_catalog(&self, video_id: &str) -> Result<VideoStreamCatalog> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let entry = self.resolve_catalog_entry(id, false).await?;
        let expires_in_secs = entry
            .expires_at
            .duration_since(SystemTime::now())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Ok(build_video_stream_catalog(
            id,
            &entry.candidates,
            entry.captions,
            expires_in_secs,
        ))
    }

    /// Resolve a specific video format by `itag` or `max_height` cap.
    pub async fn resolve_video_by_itag(
        &self,
        video_id: &str,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> Result<ResolvedStream> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        if itag.is_none() && max_height.is_none() {
            return self.resolve_video(id).await;
        }

        let key = Self::cache_key_for_video_query(id, itag, max_height);
        if let Some(hit) = self.cache_get(&key) {
            tracing::debug!(video_id = id, key = %key, "stream cache hit");
            return Ok(hit);
        }

        let key_clone = key.clone();
        self.in_flight_stream
            .run_coalesced(key, || {
                let key_inner = key_clone.clone();
                async move {
                    if let Some(hit) = self.cache_get(&key_inner) {
                        return Ok(hit);
                    }
                    let stream = match itag {
                        Some(target) => {
                            let had_cached_catalog = self.catalog_cache_get(id).is_some();
                            let entry = self.resolve_catalog_entry(id, false).await?;
                            if let Some(found) = find_candidate_by_itag(&entry.candidates, target) {
                                to_resolved(found, found.has_video)
                            } else if had_cached_catalog {
                                let fresh = self.resolve_catalog_entry(id, true).await?;
                                let found = find_candidate_by_itag(&fresh.candidates, target)
                                    .ok_or_else(|| {
                                        InnerTubeError::NoStream(format!(
                                            "{id} (itag {target} not found)"
                                        ))
                                    })?;
                                to_resolved(found, found.has_video)
                            } else {
                                return Err(InnerTubeError::NoStream(format!(
                                    "{id} (itag {target} not found)"
                                )));
                            }
                        }
                        None => {
                            let cap = max_height.unwrap_or(1080);
                            let entry = self.resolve_catalog_entry(id, false).await?;
                            select_video_with_max_height(&entry.candidates, cap)
                                .ok_or_else(|| InnerTubeError::NoStream(id.to_string()))?
                        }
                    };
                    self.cache_store(key_inner, id.to_string(), stream.clone());
                    Ok(stream)
                }
            })
            .await
    }

    async fn fetch_selected_caption_vtt(
        &self,
        id: &str,
        track: Option<&CaptionTrack>,
    ) -> Result<String> {
        let track =
            track.ok_or_else(|| InnerTubeError::NoStream(format!("no captions for {id}")))?;
        let url = ensure_vtt_format_url(&track.base_url);
        let resp = self
            .http
            .get(&url)
            .header(reqwest::header::USER_AGENT, DESKTOP_UA)
            .send()
            .await
            .map_err(InnerTubeError::Network)?;
        if !resp.status().is_success() {
            return Err(InnerTubeError::HttpStatus(resp.status().as_u16()));
        }
        let raw = resp.text().await.map_err(InnerTubeError::Network)?;
        let normalized = raw.trim_start_matches('\u{feff}').trim_start();
        if !normalized.starts_with("WEBVTT") {
            return Err(InnerTubeError::NoStream(format!(
                "caption response for {id} was not WEBVTT"
            )));
        }
        Ok(normalized.to_string())
    }

    /// Fetch a caption track matching `preferred_langs` as `WEBVTT` text.
    pub async fn fetch_captions_vtt_preferred(
        &self,
        video_id: &str,
        preferred_langs: &[&str],
        allow_any_fallback: bool,
    ) -> Result<String> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let catalog = self.resolve_video_catalog(id).await?;
        let track =
            select_caption_track_preferred(&catalog.captions, preferred_langs, allow_any_fallback);
        self.fetch_selected_caption_vtt(id, track).await
    }

    /// Fetch the selected caption track as `WEBVTT` text.
    pub async fn fetch_captions_vtt(&self, video_id: &str, lang: Option<&str>) -> Result<String> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let catalog = self.resolve_video_catalog(id).await?;
        let track = select_caption_track(&catalog.captions, lang);
        self.fetch_selected_caption_vtt(id, track).await
    }

    async fn resolve(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
        let id = video_id.trim();
        if id.is_empty() {
            return Err(InnerTubeError::InvalidUrl("empty video id".into()));
        }
        let key = Self::cache_key(id, want_video);
        if let Some(hit) = self.cache_get(&key) {
            tracing::debug!(video_id = id, "stream cache hit");
            return Ok(hit);
        }

        let key_clone = key.clone();
        self.in_flight_stream
            .run_coalesced(key, || {
                let key_inner = key_clone.clone();
                async move {
                    if let Some(hit) = self.cache_get(&key_inner) {
                        return Ok(hit);
                    }
                    if let Some(entry) = self.catalog_cache_get(id) {
                        if let Some(stream) = select_stream(&entry.candidates, want_video) {
                            self.cache_store(key_inner, id.to_string(), stream.clone());
                            return Ok(stream);
                        }
                    }

                    // Route Tier 1 through the coalesced catalog flight:
                    // calling `resolve_innertube_catalog` directly bypasses
                    // `in_flight_catalog` and triggers a duplicate `/player`
                    // request whenever video-catalog and native-audio
                    // resolution race for the same video.
                    let first_err = match self.resolve_catalog_entry(id, false).await {
                        Ok(entry) => {
                            // The catalog tier already paid for the `/player`
                            // request — opportunistically pre-populate the
                            // sibling cache slot so a follow-up resolve of
                            // the other axis (audio/video) is an instant hit.
                            let sibling_key = Self::cache_key(id, !want_video);
                            if self.cache_get(&sibling_key).is_none() {
                                if let Some(sibling) = select_stream(&entry.candidates, !want_video)
                                {
                                    self.cache_store(sibling_key, id.to_string(), sibling);
                                }
                            }
                            if let Some(stream) = select_stream(&entry.candidates, want_video) {
                                self.cache_store(key_inner, id.to_string(), stream.clone());
                                return Ok(stream);
                            }
                            InnerTubeError::NoStream(id.to_string())
                        }
                        Err(e) => {
                            // `resolve_catalog_entry` already attempted Tier 1, Tier 2
                            // (yt-dlp), and Tier 3 (Invidious), so return immediately
                            // rather than duplicating slow fallback invocations.
                            tracing::warn!(
                                tier = 1,
                                video_id = id,
                                error = %e,
                                "innertube player tier failed"
                            );
                            return Err(e);
                        }
                    };
                    let ytdlp_err = match self.resolve_ytdlp(id, want_video).await {
                        Ok(stream) => {
                            self.cache_store(key_inner, id.to_string(), stream.clone());
                            return Ok(stream);
                        }
                        Err(e) => {
                            tracing::warn!(tier = 2, video_id = id, error = %e, "yt-dlp tier failed");
                            e
                        }
                    };
                    match self.resolve_invidious(id, want_video).await {
                        Ok(stream) => {
                            self.cache_store(key_inner, id.to_string(), stream.clone());
                            return Ok(stream);
                        }
                        Err(e) => {
                            tracing::warn!(
                                tier = 3,
                                video_id = id,
                                error = %e,
                                "invidious tier failed"
                            );
                        }
                    }
                    match ytdlp_err {
                        InnerTubeError::YtDlpNotFound(_) => Err(first_err),
                        other => Err(combine_tier_errors(&first_err, &other)),
                    }
                }
            })
            .await
    }

    async fn resolve_catalog_entry(
        &self,
        video_id: &str,
        force_refresh: bool,
    ) -> Result<CatalogCacheEntry> {
        if !force_refresh {
            if let Some(hit) = self.catalog_cache_get(video_id) {
                return Ok(hit);
            }
        }
        let flight_key = if force_refresh {
            format!("cat-refresh:{video_id}")
        } else {
            format!("cat:{video_id}")
        };
        self.in_flight_catalog
            .run_coalesced(flight_key, || async move {
                if !force_refresh {
                    if let Some(hit) = self.catalog_cache_get(video_id) {
                        return Ok(hit);
                    }
                }
                let bot_check = self.bot_check.lock().is_some();
                let answer = if bot_check {
                    Err(InnerTubeError::BotCheck)
                } else {
                    self.resolve_innertube_catalog(video_id).await
                };
                let first_err = match answer {
                    Ok(entry) => return Ok(entry),
                    Err(e) => {
                        tracing::warn!(
                            tier = 1,
                            video_id,
                            error = %e,
                            "innertube catalog tier failed"
                        );
                        // Without a connection yt-dlp fails too, only seconds later.
                        if matches!(&e, InnerTubeError::Network(error) if error.is_connect()) {
                            return Err(e);
                        }
                        e
                    }
                };
                // yt-dlp asks from the same connection. Without a login it only adds to the
                // questions that made YouTube suspicious.
                let logged_in =
                    self.auth_snapshot().is_some() || self.config.cookies_path.is_some();
                let ytdlp_err =
                    if bot_check || matches!(first_err, InnerTubeError::BotCheck) && !logged_in {
                        InnerTubeError::BotCheck
                    } else {
                        match self.resolve_ytdlp_candidates(video_id).await {
                            Ok(candidates) if !candidates.is_empty() => {
                                let entry = self.make_catalog_entry(candidates, Vec::new());
                                self.catalog_cache_store(video_id.to_string(), entry.clone());
                                return Ok(entry);
                            }
                            Ok(_) => InnerTubeError::NoStream(video_id.to_string()),
                            Err(e) => e,
                        }
                    };
                if let Ok(candidates) = self.resolve_invidious_candidates(video_id).await {
                    if !candidates.is_empty() {
                        let entry = self.make_catalog_entry(candidates, Vec::new());
                        self.catalog_cache_store(video_id.to_string(), entry.clone());
                        return Ok(entry);
                    }
                }
                let error = match ytdlp_err {
                    InnerTubeError::YtDlpNotFound(_) => first_err,
                    other => combine_tier_errors(&first_err, &other),
                };
                if matches!(error, InnerTubeError::BotCheck) {
                    self.bot_check.lock().get_or_insert_with(Instant::now);
                }
                Err(error)
            })
            .await
    }

    fn make_catalog_entry(
        &self,
        candidates: Vec<StreamCandidate>,
        captions: Vec<CaptionTrack>,
    ) -> CatalogCacheEntry {
        let now = SystemTime::now();
        let expires_at = compute_catalog_expires_at(now, self.ttl(), &candidates);
        CatalogCacheEntry {
            candidates,
            captions,
            expires_at,
        }
    }

    // -----------------------------------------------------------------------
    // Tier 1 — InnerTube player
    // -----------------------------------------------------------------------

    async fn get_visitor_data(&self, video_id: &str) -> Option<String> {
        if let Some((vd, expires_at)) = self.visitor_data.read().as_ref() {
            if *expires_at > Instant::now() {
                return Some(vd.clone());
            }
        }

        // Coalesce concurrent fetches so `sw.js_data` is requested at most
        // once, no matter how many resolutions race for a token.
        let video_id = video_id.to_string();
        self.in_flight_visitor
            .run_coalesced("visitor-data".to_string(), || {
                let video_id = video_id.clone();
                async move { Ok(self.fetch_visitor_data(&video_id).await) }
            })
            .await
            .ok()
            .flatten()
    }

    /// Uncached `visitorData` fetch: `sw.js_data` first, then the watch-page
    /// HTML as a fallback. On success the token is cached for `ttl`.
    async fn fetch_visitor_data(&self, video_id: &str) -> Option<String> {
        let mut fetched: Option<String> = None;
        if let Ok(resp) = self
            .http
            .get(YT_SW_JS_DATA_URL)
            .header(reqwest::header::USER_AGENT, DESKTOP_UA)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(raw) = resp.text().await {
                    fetched = extract_visitor_data_from_sw_js(&raw);
                }
            }
        }

        if fetched.is_none() {
            let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
            if let Ok(resp) = self
                .http
                .get(&watch_url)
                .header(reqwest::header::USER_AGENT, DESKTOP_UA)
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(html) = resp.text().await {
                        fetched = extract_visitor_data_from_html(&html);
                    }
                }
            }
        }

        if let Some(ref vd) = fetched {
            *self.visitor_data.write() = Some((vd.clone(), Instant::now() + self.ttl()));
        }
        fetched
    }

    async fn try_innertube_client(
        &self,
        video_id: &str,
        spec: &PlayerClientSpec,
        session: Option<&YouTubeAuthSession>,
        visitor_data: Option<&str>,
    ) -> Result<(Vec<StreamCandidate>, Vec<CaptionTrack>)> {
        let body = json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": { "client": player_client_context(spec, visitor_data) },
        });
        let mut headers = HeaderMap::new();
        let _ = headers.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static(spec.ua),
        );
        let _ = headers.insert(
            "X-YouTube-Client-Name",
            HeaderValue::from_static(spec.client_name),
        );
        let _ = headers.insert(
            "X-YouTube-Client-Version",
            HeaderValue::from_static(spec.version),
        );
        if let Some(vd) = visitor_data {
            if let Ok(hv) = HeaderValue::from_str(vd) {
                headers.insert("X-Goog-Visitor-Id", hv);
            }
        }
        if let Some(session) = session {
            session.apply_auth_headers(&mut headers, spec.auth_origin);
        }
        let resp = self
            .http
            .post(spec.endpoint)
            .headers(headers)
            .json(&body)
            .send()
            .await
            .map_err(InnerTubeError::Network)?;
        if !resp.status().is_success() {
            return Err(InnerTubeError::HttpStatus(resp.status().as_u16()));
        }
        let root: Value =
            crate::util::read_bounded_json(resp, crate::util::MAX_INNERTUBE_RESPONSE_BYTES).await?;
        let status = walk(&root, &["playabilityStatus", "status"])
            .and_then(Value::as_str)
            .unwrap_or("");
        if status != "OK" {
            let reason = walk(&root, &["playabilityStatus", "reason"])
                .and_then(Value::as_str)
                .unwrap_or("");
            tracing::debug!(
                client = spec.client,
                status,
                reason,
                video_id,
                "player not playable"
            );
            // Every language of the sentence has the word. Private and age-restricted videos ask
            // for a login too, but not because of a bot.
            if status == "LOGIN_REQUIRED" && reason.to_lowercase().contains("bot") {
                return Err(InnerTubeError::BotCheck);
            }
            let detail = if reason.is_empty() {
                format!("{video_id} ({status})")
            } else {
                format!("{video_id} ({status}: {reason})")
            };
            return Err(InnerTubeError::NoStream(detail));
        }
        let candidates = candidates_from_player_with_ua(&root, Some(spec.ua));
        if candidates.is_empty() {
            return Err(InnerTubeError::NoStream(video_id.to_string()));
        }
        let captions = extract_captions_from_player(&root);
        Ok((candidates, captions))
    }

    /// `false` when the server refuses the stream. An error means that it did not answer.
    async fn probe_url_reachable(
        &self,
        url: &str,
        user_agent: Option<&str>,
        content_length: Option<u64>,
    ) -> Result<bool> {
        let ua = user_agent.map(str::trim).filter(|s| !s.is_empty());
        let build_req = |range: &str| {
            let mut req = self
                .http
                .get(url)
                .header(reqwest::header::ACCEPT_ENCODING, "identity")
                .header(reqwest::header::RANGE, range)
                .timeout(Duration::from_secs(4));
            if let Some(ua) = ua {
                req = req.header(reqwest::header::USER_AGENT, ua);
            }
            req
        };
        let mut tail_416 = false;
        if let Some(total) = content_length.filter(|&len| len > 65_536) {
            let tail = total - 1;
            let tail_range = format!("bytes={tail}-{tail}");
            let tail_resp = build_req(&tail_range).send().await?;
            let tail_status = tail_resp.status();
            if tail_status.is_success() {
                return Ok(true);
            }
            if tail_status != reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                return Ok(false);
            }
            tail_416 = true;
        }
        let resp = build_req("bytes=0-0").send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Ok(false);
        }
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let total = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total);
            if tail_416 {
                let Some(total) = total.filter(|&len| len > 0 && Some(len) != content_length)
                else {
                    return Ok(false);
                };
                if total > 65_536 {
                    let tail = total - 1;
                    let tail_range = format!("bytes={tail}-{tail}");
                    let tail_resp = build_req(&tail_range).send().await?;
                    return Ok(tail_resp.status().is_success());
                }
                return Ok(true);
            }
            if let Some(total) = total.filter(|&len| len > 65_536) {
                let tail = total - 1;
                let tail_range = format!("bytes={tail}-{tail}");
                let tail_resp = build_req(&tail_range).send().await?;
                return Ok(tail_resp.status().is_success());
            }
            return Ok(true);
        }
        Ok(!tail_416)
    }

    /// Probe one direct HTTP(S) candidate before caching a client's catalog so
    /// 403/broken clients (for instance signed-in endpoints returning stale URLs)
    /// fall through to the next playable client.
    async fn probe_stream_reachable(&self, candidates: &[StreamCandidate]) -> Result<bool> {
        let Some(candidate) = select_direct_probe_candidate(candidates) else {
            return Ok(false);
        };
        self.probe_url_reachable(
            &candidate.url,
            candidate.user_agent.as_deref(),
            candidate.content_length,
        )
        .await
    }

    async fn accept_verified_catalog(
        &self,
        client: &str,
        video_id: &str,
        candidates: Vec<StreamCandidate>,
        captions: Vec<CaptionTrack>,
        hls_fallback: &mut Option<(Vec<StreamCandidate>, Vec<CaptionTrack>)>,
    ) -> Result<CatalogCacheEntry> {
        let refused = InnerTubeError::HttpStatus(403);
        let has_direct = candidates.iter().any(|c| !c.is_hls && !c.url.is_empty());
        if !has_direct {
            if hls_fallback.is_none() {
                *hls_fallback = Some((candidates, captions));
            }
            return Err(refused);
        }
        let error = match self.probe_stream_reachable(&candidates).await {
            Ok(true) => {
                let entry = self.make_catalog_entry(candidates, captions);
                self.catalog_cache_store(video_id.to_string(), entry.clone());
                return Ok(entry);
            }
            Ok(false) => refused,
            Err(error) => error,
        };
        tracing::debug!(client, video_id, %error, "no stream from this client; trying the next one");
        Err(error)
    }

    async fn resolve_innertube_catalog(&self, video_id: &str) -> Result<CatalogCacheEntry> {
        let auth = self.auth_snapshot();
        let had_cached_visitor = self.visitor_data.read().is_some();
        let mut refreshed_visitor = false;
        let mut cached_visitor_data: Option<String> = None;
        let mut refusals = Refusals::default();
        let mut hls_fallback: Option<(Vec<StreamCandidate>, Vec<CaptionTrack>)> = None;

        if let Some(session) = auth.as_ref() {
            // Signed in: the authenticated TV / visionOS / Music clients
            // first — they are the ones that can play Music-Premium-only
            // tracks. Stop as soon as playable direct formats verify reachable.
            for &spec in AUTH_PLAYER_CLIENTS {
                if !spec.allow_auth {
                    continue;
                }
                if spec.needs_visitor_data && cached_visitor_data.is_none() {
                    cached_visitor_data = self.get_visitor_data(video_id).await;
                }
                let vd = if spec.needs_visitor_data {
                    cached_visitor_data.as_deref()
                } else {
                    None
                };
                match self
                    .try_innertube_client(video_id, spec, Some(session), vd)
                    .await
                {
                    Ok((candidates, captions)) => {
                        let accepted = self.accept_verified_catalog(
                            spec.client,
                            video_id,
                            candidates,
                            captions,
                            &mut hls_fallback,
                        );
                        match accepted.await {
                            Ok(entry) => return Ok(entry),
                            Err(error) => refusals.stream = Some(error),
                        }
                    }
                    Err(error) => refusals.client_said(error, true),
                }
            }
        }

        // Keyless device clients: used signed-out, and as the fallback after
        // the authenticated roster failed — the fastest clients first.
        for spec in PLAYER_CLIENTS {
            loop {
                if spec.needs_visitor_data && cached_visitor_data.is_none() {
                    cached_visitor_data = self.get_visitor_data(video_id).await;
                }
                let vd = if spec.needs_visitor_data {
                    cached_visitor_data.as_deref()
                } else {
                    None
                };
                match self.try_innertube_client(video_id, spec, None, vd).await {
                    Ok((candidates, captions)) => {
                        let accepted = self.accept_verified_catalog(
                            spec.client,
                            video_id,
                            candidates,
                            captions,
                            &mut hls_fallback,
                        );
                        match accepted.await {
                            Ok(entry) => return Ok(entry),
                            Err(error) => refusals.stream = Some(error),
                        }
                    }
                    Err(error) => refusals.client_said(error, false),
                }
                // Refresh a stale or previously-tainted visitorData once before
                // dropping down to IOS (whose unauthenticated URLs can 403 past 1 MiB).
                if spec.needs_visitor_data
                    && !refreshed_visitor
                    && (had_cached_visitor || auth.is_some())
                {
                    *self.visitor_data.write() = None;
                    cached_visitor_data = self.get_visitor_data(video_id).await;
                    refreshed_visitor = true;
                    continue;
                }
                break;
            }
        }
        if let Some((candidates, captions)) = hls_fallback {
            let entry = self.make_catalog_entry(candidates, captions);
            self.catalog_cache_store(video_id.to_string(), entry.clone());
            return Ok(entry);
        }
        Err(refusals.into_error(video_id))
    }

    // -----------------------------------------------------------------------
    // Tier 2 — yt-dlp
    // -----------------------------------------------------------------------

    async fn run_ytdlp_json(
        &self,
        exe: &Path,
        watch_url: &str,
        fmt_spec: &str,
        cookie_arg: Option<&str>,
    ) -> Result<Value> {
        let mut raw = std::process::Command::new(exe);
        raw.arg("-J")
            .arg("--no-warnings")
            .arg("-f")
            .arg(fmt_spec)
            .arg(watch_url);
        if cookie_arg.is_some() {
            // Signed in: prefer the TV / web_music / web players, the ones
            // that honour the session cookies for Music-Premium-only tracks.
            raw.arg("--extractor-args")
                .arg("youtube:player_client=tv,web_music,web");
        }
        if let Some(cookies) = cookie_arg {
            raw.arg("--cookies").arg(cookies);
        }
        raw.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            raw.creation_flags(CREATE_NO_WINDOW);
        }
        let mut cmd = tokio::process::Command::from(raw);
        cmd.kill_on_drop(true);

        let started = cmd.spawn().map_err(InnerTubeError::Io)?;
        let output = tokio::time::timeout(YTDLP_TIMEOUT, started.wait_with_output())
            .await
            .map_err(|_| InnerTubeError::TimedOut("yt-dlp metadata fetch".into()))??;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("")
                .to_string();
            return Err(InnerTubeError::YtDlpFailed {
                code: output.status.code(),
                stderr,
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        let root: Value = serde_json::from_str(trimmed).or_else(|orig_err| {
            trimmed
                .lines()
                .rev()
                .find(|l| l.trim_start().starts_with('{'))
                .ok_or(orig_err)
                .and_then(serde_json::from_str)
        })?;
        Ok(root)
    }

    async fn fetch_ytdlp_candidates(
        &self,
        video_id: &str,
        fmt_spec: &str,
    ) -> Result<Vec<StreamCandidate>> {
        let exe = self.discover_ytdlp().await?;
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");

        let auth = self.auth_snapshot();
        let explicit_cookies = self
            .config
            .cookies_path
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty());
        let temp_jar = explicit_cookies
            .is_none()
            .then(|| auth.as_ref())
            .flatten()
            .and_then(|session| {
                TempCookieJar::write(session, self.config.cookie_export_dir.as_deref())
            });

        let cookie_arg = temp_jar
            .as_ref()
            .map(|jar| jar.path.to_string_lossy().into_owned())
            .or_else(|| explicit_cookies.map(String::from));

        let root = match self
            .run_ytdlp_json(&exe, &watch_url, fmt_spec, cookie_arg.as_deref())
            .await
        {
            Ok(val) => val,
            Err(err) if cookie_arg.is_some() => {
                if is_premium_members_error(&err) {
                    // Music-Premium-only tracks fail on `www.youtube.com` even
                    // with the session jar: retry once against
                    // `music.youtube.com`, jar still attached. A Premium
                    // failure there is final — a cookieless retry can never
                    // play these tracks either, so its error must not
                    // overwrite the meaningful reason.
                    let music_url = format!("https://music.youtube.com/watch?v={video_id}");
                    tracing::debug!(
                        video_id,
                        error = %err,
                        "yt-dlp hit a Premium/members wall; retrying via music.youtube.com with cookies"
                    );
                    self.run_ytdlp_json(&exe, &music_url, fmt_spec, cookie_arg.as_deref())
                        .await?
                } else if names_a_bot_check(&err) {
                    // Without the login YouTube would only be more suspicious.
                    return Err(err);
                } else {
                    tracing::debug!(
                        video_id,
                        error = %err,
                        "yt-dlp with cookies failed; retrying without cookies"
                    );
                    self.run_ytdlp_json(&exe, &watch_url, fmt_spec, None)
                        .await?
                }
            }
            Err(err) => return Err(err),
        };
        Ok(candidates_from_ytdlp(&root))
    }

    async fn resolve_ytdlp(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
        let fmt_spec = if want_video {
            "best/bestvideo+bestaudio/best"
        } else {
            "bestaudio/best"
        };
        let candidates = self.fetch_ytdlp_candidates(video_id, fmt_spec).await?;
        select_stream(&candidates, want_video)
            .ok_or_else(|| InnerTubeError::NoStream(video_id.to_string()))
    }

    async fn resolve_ytdlp_candidates(&self, video_id: &str) -> Result<Vec<StreamCandidate>> {
        self.fetch_ytdlp_candidates(video_id, "best/bestvideo+bestaudio/best")
            .await
    }

    /// Discover yt-dlp via the configured path, PATH, or common install locations.
    async fn discover_ytdlp(&self) -> Result<PathBuf> {
        if self.config.loopback_only {
            return Err(InnerTubeError::YtDlpNotFound(
                "it would leave this PC".into(),
            ));
        }
        if let Some(found) = self.ytdlp_exe.read().clone() {
            return Ok(found);
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(cfg) = self.config.yt_dlp_path.clone() {
            candidates.push(cfg);
        }
        candidates.push(PathBuf::from("yt-dlp"));
        #[cfg(windows)]
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
            candidates.push(
                PathBuf::from(user_profile)
                    .join(".agent-reach-venv")
                    .join("Scripts")
                    .join("yt-dlp.exe"),
            );
        }
        #[cfg(unix)]
        {
            candidates
                .extend(["/opt/homebrew/bin/yt-dlp", "/usr/local/bin/yt-dlp"].map(PathBuf::from));
            let home = std::env::var_os("HOME").map(PathBuf::from);
            if let Some(home) = &home {
                candidates.push(home.join(".local/bin/yt-dlp"));
            }
            candidates.push(PathBuf::from("/usr/bin/yt-dlp"));
            if let Some(home) = home {
                candidates.push(home.join(".agent-reach-venv/bin/yt-dlp"));
            }
        }

        for cand in candidates {
            let on_path = cand.components().count() == 1;
            if !on_path && !cand.exists() {
                continue;
            }
            if probe_ytdlp(&cand).await.is_ok() {
                *self.ytdlp_exe.write() = Some(cand.clone());
                return Ok(cand);
            }
        }
        Err(InnerTubeError::YtDlpNotFound(
            "checked configured path, PATH and common install locations".into(),
        ))
    }

    // -----------------------------------------------------------------------
    // Tier 3 — Invidious
    // -----------------------------------------------------------------------

    async fn resolve_invidious_candidates(&self, video_id: &str) -> Result<Vec<StreamCandidate>> {
        let Some(base) = self
            .config
            .invidious_url
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
        else {
            return Err(InnerTubeError::NotConfigured("invidious_url".into()));
        };
        let base = base.trim_end_matches('/');
        let url = format!("{base}/api/v1/videos/{video_id}");
        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(InnerTubeError::HttpStatus(status.as_u16()));
        }
        let root: Value =
            crate::util::read_bounded_json(resp, crate::util::MAX_INNERTUBE_RESPONSE_BYTES).await?;
        Ok(candidates_from_invidious(&root))
    }

    async fn resolve_invidious(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
        let candidates = self.resolve_invidious_candidates(video_id).await?;
        select_stream(&candidates, want_video)
            .ok_or_else(|| InnerTubeError::NoStream(video_id.to_string()))
    }
}

// ---------------------------------------------------------------------------
// Temporary signed-in cookie jar (RAII)
// ---------------------------------------------------------------------------

/// A temporary Netscape cookie jar for one signed-in `yt-dlp` invocation,
/// deleted from disk the moment it is dropped.
struct TempCookieJar {
    path: PathBuf,
}

impl TempCookieJar {
    /// Serialise `session` into a unique private file inside a hardened
    /// `export_dir`; returns `None` (fail closed) if no hardened directory is
    /// configured or writing fails.
    fn write(session: &YouTubeAuthSession, export_dir: Option<&Path>) -> Option<Self> {
        use std::io::Write;

        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base_dir = export_dir
            .filter(|dir| ensure_private_export_dir(dir))?
            .to_path_buf();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = base_dir.join(format!(
            "rytm-cookies-{}-{}-{}.txt",
            std::process::id(),
            nanos,
            seq
        ));

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path).ok()?;
        let jar = Self { path };
        file.write_all(session.to_netscape_cookies().as_bytes())
            .ok()?;
        let _ = file.flush();
        Some(jar)
    }
}

fn ensure_private_export_dir(dir: &Path) -> bool {
    if std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        if !dir.exists()
            && std::fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(dir)
                .is_err()
        {
            return false;
        }
        let Ok(meta) = std::fs::symlink_metadata(dir) else {
            return false;
        };
        if !is_regular_non_reparse_dir(&meta) {
            return false;
        }
        if meta.permissions().mode() & 0o777 != 0o700
            && std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).is_err()
        {
            return false;
        }
        true
    }
    #[cfg(not(unix))]
    {
        // Note: on Windows `rytm_win::dpapi::ensure_private_dir` applies owner+SY
        // protected DACLs before passing `cookie_export_dir`; here we verify an
        // existing non-reparse regular directory and refuse creating unhardened
        // dirs if absent.
        std::fs::symlink_metadata(dir).is_ok_and(|meta| is_regular_non_reparse_dir(&meta))
    }
}

#[cfg(windows)]
fn is_safe_windows_dir_attrs(attrs: u32, is_symlink: bool, is_dir: bool) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    !is_symlink && is_dir && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0
}

fn is_regular_non_reparse_dir(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        is_safe_windows_dir_attrs(
            meta.file_attributes(),
            meta.file_type().is_symlink(),
            meta.is_dir(),
        )
    }
    #[cfg(not(windows))]
    {
        !meta.file_type().is_symlink() && meta.is_dir()
    }
}

impl Drop for TempCookieJar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

// ---------------------------------------------------------------------------
// Player client payloads
// ---------------------------------------------------------------------------

struct PlayerClientSpec {
    /// `X-YouTube-Client-Name` header value.
    client_name: &'static str,
    /// InnerTube `clientName`.
    client: &'static str,
    /// InnerTube `clientVersion`.
    version: &'static str,
    /// User agent matching the client family.
    ua: &'static str,
    /// Whether this client requires `visitorData` from `sw.js_data`.
    needs_visitor_data: bool,
    /// Whether WEB SAPISID cookies should be attempted before keyless fallback.
    allow_auth: bool,
    /// `/youtubei/v1/player` endpoint this client posts to.
    endpoint: &'static str,
    /// Origin stamped into auth headers (`Origin`, `X-Origin`, SAPISIDHASH).
    auth_origin: &'static str,
    /// Extra `context.client` fields for this device family.
    extra: fn() -> Value,
}

const IOS_UA: &str =
    "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";
const VISIONOS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const ANDROID_VR_UA: &str = "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";
/// Cobalt-style UA of the living-room `TVHTML5` player family.
const TVHTML5_UA: &str = "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/1.5";

fn ios_extra() -> Value {
    json!({
        "deviceMake": "Apple",
        "deviceModel": "iPhone16,2",
        "osName": "iPhone",
        "osVersion": "18.3.2.22D82",
        "hl": "ja",
        "gl": "JP",
    })
}

fn visionos_extra() -> Value {
    json!({
        "deviceMake": "Apple",
        "deviceModel": "RealityDevice17,1",
        "osName": "visionOS",
        "osVersion": "26.5.23O471",
        "userAgent": VISIONOS_UA,
        "hl": "ja",
        "gl": "JP",
    })
}

fn android_vr_extra() -> Value {
    json!({
        "deviceMake": "Oculus",
        "deviceModel": "Quest 3",
        "osName": "Android",
        "osVersion": "12L",
        "hl": "ja",
        "gl": "JP",
    })
}

fn tvhtml5_extra() -> Value {
    json!({
        "hl": "ja",
        "gl": "JP",
    })
}

fn web_remix_extra() -> Value {
    json!({
        "hl": "ja",
        "gl": "JP",
    })
}

/// Signed-in living-room TV player: accepts the WEB session cookies and
/// unlocks Music-Premium-only tracks on `www.youtube.com`.
const AUTH_TVHTML5: PlayerClientSpec = PlayerClientSpec {
    client_name: "7",
    client: "TVHTML5",
    version: "7.20250312.16.00",
    ua: TVHTML5_UA,
    needs_visitor_data: false,
    allow_auth: true,
    endpoint: YT_PLAYER_URL,
    auth_origin: YT_WEB_ORIGIN,
    extra: tvhtml5_extra,
};

/// Signed-in YouTube Music `WEB_REMIX` player: the authenticated Music
/// endpoint that grants Music-Premium streams with the session cookies.
const AUTH_WEB_REMIX: PlayerClientSpec = PlayerClientSpec {
    client_name: "67",
    client: "WEB_REMIX",
    version: "1.20260401.01.00",
    ua: DESKTOP_UA,
    needs_visitor_data: false,
    allow_auth: true,
    endpoint: YT_MUSIC_PLAYER_URL,
    auth_origin: YT_MUSIC_ORIGIN,
    extra: web_remix_extra,
};

const VISIONOS_CLIENT: PlayerClientSpec = PlayerClientSpec {
    client_name: "101",
    client: "VISIONOS",
    version: "1.02",
    ua: VISIONOS_UA,
    needs_visitor_data: true,
    allow_auth: true,
    endpoint: YT_PLAYER_URL,
    auth_origin: YT_WEB_ORIGIN,
    extra: visionos_extra,
};

const IOS_CLIENT: PlayerClientSpec = PlayerClientSpec {
    client_name: "5",
    client: "IOS",
    version: "20.10.4",
    ua: IOS_UA,
    needs_visitor_data: false,
    allow_auth: false,
    endpoint: YT_PLAYER_URL,
    auth_origin: YT_WEB_ORIGIN,
    extra: ios_extra,
};

const ANDROID_VR_CLIENT: PlayerClientSpec = PlayerClientSpec {
    client_name: "28",
    client: "ANDROID_VR",
    version: "1.60.19",
    ua: ANDROID_VR_UA,
    needs_visitor_data: false,
    allow_auth: true,
    endpoint: YT_PLAYER_URL,
    auth_origin: YT_WEB_ORIGIN,
    extra: android_vr_extra,
};

/// Keyless device clients, tried when signed out or after the authenticated
/// roster failed.
const PLAYER_CLIENTS: &[PlayerClientSpec] = &[VISIONOS_CLIENT, IOS_CLIENT, ANDROID_VR_CLIENT];

/// Clients tried WITH the signed-in session first (stopping at the first one
/// that returns playable formats): the TV and Music endpoints that can play
/// Music-Premium-only tracks, plus the auth-capable `VISIONOS` client.
const AUTH_PLAYER_CLIENTS: &[&PlayerClientSpec] =
    &[&AUTH_TVHTML5, &VISIONOS_CLIENT, &AUTH_WEB_REMIX];

fn player_client_context(spec: &PlayerClientSpec, visitor_data: Option<&str>) -> Value {
    let mut client = json!({
        "clientName": spec.client,
        "clientVersion": spec.version,
    });
    if let Some(extra) = (spec.extra)().as_object() {
        if let Some(map) = client.as_object_mut() {
            for (k, v) in extra {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(vd) = visitor_data.filter(|s| !s.trim().is_empty()) {
        if let Some(map) = client.as_object_mut() {
            map.insert("visitorData".to_string(), json!(vd));
        }
    }
    client
}

pub(crate) fn extract_visitor_data_from_sw_js(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start();
    let json_text = trimmed.strip_prefix(")]}'").unwrap_or(trimmed).trim_start();
    let val: Value = serde_json::from_str(json_text).ok()?;
    if let Some(s) = walk(&val, &["0", "2", "0", "0", "13"]).and_then(Value::as_str) {
        if !s.trim().is_empty() && s.len() >= 16 {
            return Some(s.to_string());
        }
    }
    find_cg_visitor_token(&val)
}

fn find_cg_visitor_token(val: &Value) -> Option<String> {
    match val {
        Value::String(s)
            if s.starts_with("Cg") && s.len() >= 16 && !s.chars().any(char::is_whitespace) =>
        {
            Some(s.clone())
        }
        Value::Array(arr) => arr.iter().find_map(find_cg_visitor_token),
        Value::Object(map) => map.values().find_map(find_cg_visitor_token),
        _ => None,
    }
}

pub(crate) fn extract_visitor_data_from_html(html: &str) -> Option<String> {
    for needle in ["\"visitorData\":\"", "\"VISITOR_DATA\":\""] {
        if let Some((_, rest)) = html.split_once(needle) {
            if let Some((vd, _)) = rest.split_once('"') {
                let vd = vd.trim();
                if !vd.is_empty() {
                    return Some(vd.to_string());
                }
            }
        }
    }
    None
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total) = header.rsplit_once('/')?;
    let trimmed = total.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

async fn probe_ytdlp(exe: &Path) -> Result<()> {
    let mut raw = std::process::Command::new(exe);
    raw.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        raw.creation_flags(CREATE_NO_WINDOW);
    }
    let mut cmd = tokio::process::Command::from(raw);
    cmd.kill_on_drop(true);
    let output = tokio::time::timeout(YTDLP_PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| InnerTubeError::TimedOut("yt-dlp --version probe".into()))??;
    if output.status.success() {
        Ok(())
    } else {
        Err(InnerTubeError::YtDlpNotFound(format!(
            "{} did not run cleanly",
            exe.display()
        )))
    }
}

// ---------------------------------------------------------------------------
// Candidate extraction + selection (pure, unit-testable)
// ---------------------------------------------------------------------------

/// Priority classification for InnerTube multi-track audio streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AudioTrackKind {
    Descriptive = 0,
    Dubbed = 1,
    Unspecified = 2,
    Default = 3,
    Original = 4,
}

/// One playable-format candidate extracted from any tier's metadata.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StreamCandidate {
    pub itag: u32,
    pub url: String,
    pub mime_type: String,
    pub codec: String,
    pub bitrate: u64,
    pub content_length: Option<u64>,
    pub has_audio: bool,
    pub has_video: bool,
    pub height: Option<u64>,
    pub width: Option<u32>,
    pub fps: Option<u32>,
    pub is_hls: bool,
    pub sample_rate: Option<u32>,
    pub loudness_lkfs: Option<f32>,
    pub audio_track_kind: AudioTrackKind,
    pub user_agent: Option<String>,
}

fn value_f32(v: &Value) -> Option<f32> {
    v.as_f64()
        .filter(|f| f.is_finite())
        .map(|f| f as f32)
        .or_else(|| {
            v.as_str()?
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|f| f.is_finite())
        })
}

fn value_u32(v: &Value) -> Option<u32> {
    value_u64(v).and_then(|n| u32::try_from(n).ok())
}

fn extract_player_loudness_lkfs(root: &Value) -> Option<f32> {
    let audio_cfg = walk(root, &["playerConfig", "audioConfig"])?;
    audio_cfg
        .get("trackAbsoluteLoudnessLkfs")
        .and_then(value_f32)
        .or_else(|| {
            ["perceptualLoudnessDb", "loudnessDb"]
                .into_iter()
                .find_map(|key| audio_cfg.get(key).and_then(value_f32))
                .map(|db| (-14.0 + db).clamp(-60.0, 0.0))
        })
}

fn parse_audio_track_kind(f: &Value) -> AudioTrackKind {
    let Some(track) = f.get("audioTrack") else {
        return AudioTrackKind::Unspecified;
    };
    let id = track
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = track
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let track_type = track
        .get("audioTrackType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_default = track.get("audioIsDefault").and_then(Value::as_bool);

    if name.contains("descriptive") || track_type.contains("descriptive") || id.ends_with(".2") {
        AudioTrackKind::Descriptive
    } else if name.contains("dub") || track_type.contains("dub") || id.ends_with(".3") {
        AudioTrackKind::Dubbed
    } else if name.contains("original") || track_type.contains("original") || id.ends_with(".4") {
        AudioTrackKind::Original
    } else if is_default == Some(true) {
        AudioTrackKind::Default
    } else if is_default == Some(false) {
        AudioTrackKind::Dubbed
    } else {
        AudioTrackKind::Unspecified
    }
}

/// Extract `CaptionTrack`s from `/player` `captions.playerCaptionsTracklistRenderer.captionTracks`.
pub(crate) fn extract_captions_from_player(root: &Value) -> Vec<CaptionTrack> {
    let Some(arr) = walk(
        root,
        &[
            "captions",
            "playerCaptionsTracklistRenderer",
            "captionTracks",
        ],
    )
    .and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for t in arr {
        let base_url = t
            .get("baseUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let lang_code = t
            .get("languageCode")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if base_url.is_empty() || lang_code.is_empty() {
            continue;
        }
        let name_raw = t.get("name").map(runs_text).unwrap_or_default();
        let name = if name_raw.trim().is_empty() {
            lang_code.to_string()
        } else {
            name_raw.trim().to_string()
        };
        let is_asr = t.get("kind").and_then(Value::as_str) == Some("asr");
        out.push(CaptionTrack {
            lang_code: lang_code.to_string(),
            name,
            is_asr,
            base_url: base_url.to_string(),
        });
    }
    out
}

/// Parse `expire=<unix_secs>` from a googlevideo (or generic) stream URL.
pub(crate) fn parse_url_expire_secs(raw_url: &str) -> Option<u64> {
    if let Ok(parsed) = url::Url::parse(raw_url) {
        for (k, v) in parsed.query_pairs() {
            if k == "expire" {
                if let Ok(secs) = v.trim().parse::<u64>() {
                    return Some(secs);
                }
            }
        }
    }
    let query = raw_url.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "expire" {
                if let Ok(secs) = v.trim().parse::<u64>() {
                    return Some(secs);
                }
            }
        }
    }
    None
}

/// Compute `SystemTime` expiration clamped to `min(ttl, expire - now - 60s)`.
pub(crate) fn compute_expires_at(now: SystemTime, ttl: Duration, raw_url: &str) -> SystemTime {
    let effective_ttl = match parse_url_expire_secs(raw_url) {
        Some(expire_secs) => {
            let now_secs = now
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let remaining = expire_secs.saturating_sub(now_secs).saturating_sub(60);
            ttl.min(Duration::from_secs(remaining))
        }
        None => ttl,
    };
    now + effective_ttl
}

fn compute_catalog_expires_at(
    now: SystemTime,
    ttl: Duration,
    candidates: &[StreamCandidate],
) -> SystemTime {
    let now_secs = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let min_remaining = candidates
        .iter()
        .filter_map(|c| parse_url_expire_secs(&c.url))
        .map(|exp| exp.saturating_sub(now_secs).saturating_sub(60))
        .min();
    let effective_ttl = match min_remaining {
        Some(rem) => ttl.min(Duration::from_secs(rem)),
        None => ttl,
    };
    now + effective_ttl
}

fn match_caption_track<'a>(
    tracks: &'a [CaptionTrack],
    req: &str,
    want_asr: bool,
) -> Option<&'a CaptionTrack> {
    if let Some(exact) = tracks
        .iter()
        .find(|t| t.is_asr == want_asr && t.lang_code.eq_ignore_ascii_case(req))
    {
        return Some(exact);
    }
    let req_lower = req.to_ascii_lowercase();
    let req_base = req_lower.split(['-', '_']).next().unwrap_or(&req_lower);
    tracks.iter().find(|t| {
        if t.is_asr != want_asr {
            return false;
        }
        let code = t.lang_code.to_ascii_lowercase();
        let code_base = code.split(['-', '_']).next().unwrap_or(&code);
        code_base == req_base
    })
}

pub(crate) fn select_caption_track_preferred<'a>(
    tracks: &'a [CaptionTrack],
    preferred_langs: &[&str],
    allow_any_fallback: bool,
) -> Option<&'a CaptionTrack> {
    if tracks.is_empty() {
        return None;
    }
    // Check manual tracks in priority order before ASR tracks so native ASR beats foreign fan subs.
    for want_asr in [false, true] {
        for req in preferred_langs
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if let Some(track) = match_caption_track(tracks, req, want_asr) {
                return Some(track);
            }
        }
    }
    if allow_any_fallback {
        tracks.iter().find(|t| !t.is_asr).or_else(|| tracks.first())
    } else {
        None
    }
}

pub(crate) fn select_caption_track<'a>(
    tracks: &'a [CaptionTrack],
    lang: Option<&str>,
) -> Option<&'a CaptionTrack> {
    match lang {
        Some(l) => select_caption_track_preferred(tracks, &[l], true),
        None => select_caption_track_preferred(tracks, &[], true),
    }
}

pub(crate) fn ensure_vtt_format_url(base_url: &str) -> String {
    if let Ok(mut parsed) = url::Url::parse(base_url) {
        let already_vtt = parsed
            .query_pairs()
            .any(|(k, v)| k == "fmt" && v.eq_ignore_ascii_case("vtt"));
        if already_vtt {
            return base_url.to_string();
        }
        let has_other_fmt = parsed.query_pairs().any(|(k, _)| k == "fmt");
        if has_other_fmt {
            let pairs: Vec<(String, String)> = parsed
                .query_pairs()
                .filter(|(k, _)| k != "fmt")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            parsed.query_pairs_mut().clear().extend_pairs(pairs);
        }
        parsed.query_pairs_mut().append_pair("fmt", "vtt");
        return parsed.into();
    }
    let query = base_url.split_once('?').map(|(_, q)| q).unwrap_or("");
    let has_vtt = query
        .split('&')
        .any(|pair| pair.eq_ignore_ascii_case("fmt=vtt"));
    if has_vtt {
        base_url.to_string()
    } else if base_url.contains('?') {
        format!("{base_url}&fmt=vtt")
    } else {
        format!("{base_url}?fmt=vtt")
    }
}

/// Extract direct-URL candidates from an InnerTube `/player` response.
///
/// Ciphered formats (`signatureCipher` / `cipher` / `s`) are skipped: tier 1
/// only returns URLs that play without client-side deobfuscation.
#[cfg(test)]
pub(crate) fn candidates_from_player(root: &Value) -> Vec<StreamCandidate> {
    candidates_from_player_with_ua(root, None)
}

pub(crate) fn candidates_from_player_with_ua(
    root: &Value,
    user_agent: Option<&str>,
) -> Vec<StreamCandidate> {
    let ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let loudness_lkfs = extract_player_loudness_lkfs(root);
    let mut out = Vec::new();
    for key in ["formats", "adaptiveFormats"] {
        let Some(arr) = walk(root, &["streamingData", key]).and_then(Value::as_array) else {
            continue;
        };
        for f in arr {
            if f.get("signatureCipher").is_some()
                || f.get("cipher").is_some()
                || f.get("s").is_some()
            {
                continue;
            }
            let Some(url) = f
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            else {
                continue;
            };
            let (mime, codec) = split_mime(f.get("mimeType").and_then(Value::as_str).unwrap_or(""));
            if mime.is_empty() {
                continue;
            }
            let is_audio_mime = mime.starts_with("audio/");
            let is_video_mime = mime.starts_with("video/");
            out.push(StreamCandidate {
                itag: f.get("itag").and_then(value_u32).unwrap_or(0),
                url: url.to_string(),
                mime_type: mime,
                codec,
                bitrate: f
                    .get("bitrate")
                    .and_then(value_u64)
                    .or_else(|| f.get("averageBitrate").and_then(value_u64))
                    .unwrap_or(0),
                content_length: f.get("contentLength").and_then(value_u64),
                has_audio: is_audio_mime || (is_video_mime && f.get("audioChannels").is_some()),
                has_video: is_video_mime,
                height: f.get("height").and_then(value_u64),
                width: f.get("width").and_then(value_u32),
                fps: f.get("fps").and_then(value_u32),
                is_hls: false,
                sample_rate: f.get("audioSampleRate").and_then(value_u32),
                loudness_lkfs,
                audio_track_kind: parse_audio_track_kind(f),
                user_agent: ua.clone(),
            });
        }
    }
    out
}

/// Extract candidates from a yt-dlp `-J` JSON dump (formats + top-level +
/// `requested_formats` for merged selections).
pub(crate) fn candidates_from_ytdlp(root: &Value) -> Vec<StreamCandidate> {
    let default_ua = root
        .get("http_headers")
        .and_then(|h| h.get("User-Agent"))
        .and_then(Value::as_str);
    let mut out = Vec::new();
    if let Some(c) = ytdlp_format_candidate(root, default_ua) {
        out.push(c);
    }
    for key in ["requested_formats", "formats"] {
        if let Some(arr) = root.get(key).and_then(Value::as_array) {
            for f in arr {
                if let Some(c) = ytdlp_format_candidate(f, default_ua) {
                    out.push(c);
                }
            }
        }
    }
    out
}

fn ytdlp_format_candidate(f: &Value, default_ua: Option<&str>) -> Option<StreamCandidate> {
    let url = f
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())?;
    let ext = f.get("ext").and_then(Value::as_str).unwrap_or("");
    let vcodec = f.get("vcodec").and_then(Value::as_str).unwrap_or("none");
    let acodec = f.get("acodec").and_then(Value::as_str).unwrap_or("none");
    let has_video = !vcodec.is_empty() && vcodec != "none";
    let has_audio = !acodec.is_empty() && acodec != "none";
    if !has_video && !has_audio {
        return None;
    }
    let mime = ext_mime(ext, has_video);
    if mime.is_empty() {
        return None;
    }
    let bitrate = f
        .get("tbr")
        .and_then(value_u64)
        .or_else(|| f.get("abr").and_then(value_u64))
        .or_else(|| f.get("vbr").and_then(value_u64))
        .or_else(|| f.get("bitrate").and_then(value_u64))
        .unwrap_or(0);
    let protocol = f.get("protocol").and_then(Value::as_str).unwrap_or("");
    let codec = if has_video && has_audio {
        format!("{vcodec}+{acodec}")
    } else if has_video {
        vcodec.to_string()
    } else {
        acodec.to_string()
    };
    let user_agent = f
        .get("http_headers")
        .and_then(|h| h.get("User-Agent"))
        .and_then(Value::as_str)
        .or(default_ua)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(StreamCandidate {
        itag: f
            .get("format_id")
            .and_then(Value::as_str)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0),
        url: url.to_string(),
        mime_type: mime,
        codec,
        bitrate,
        content_length: f
            .get("filesize")
            .and_then(value_u64)
            .or_else(|| f.get("filesize_approx").and_then(value_u64)),
        has_audio,
        has_video,
        height: f.get("height").and_then(value_u64),
        width: f.get("width").and_then(value_u32),
        fps: f.get("fps").and_then(value_u32),
        is_hls: protocol.contains("m3u8") || protocol.contains("dash"),
        sample_rate: f.get("asr").and_then(value_u32),
        loudness_lkfs: None,
        audio_track_kind: AudioTrackKind::Unspecified,
        user_agent,
    })
}

fn ext_mime(ext: &str, has_video: bool) -> String {
    match ext {
        "m4a" => "audio/mp4".into(),
        "mp4" | "m4v" | "mov" => {
            if has_video {
                "video/mp4".into()
            } else {
                "audio/mp4".into()
            }
        }
        "webm" => {
            if has_video {
                "video/webm".into()
            } else {
                "audio/webm".into()
            }
        }
        "opus" | "ogg" => "audio/ogg".into(),
        "mp3" => "audio/mpeg".into(),
        "flac" => "audio/flac".into(),
        "wav" => "audio/wav".into(),
        "aac" => "audio/aac".into(),
        "mkv" => "video/x-matroska".into(),
        other if other.is_empty() => String::new(),
        other if has_video => format!("video/{other}"),
        other => format!("audio/{other}"),
    }
}

/// Extract candidates from an Invidious `/api/v1/videos/:id` response.
pub(crate) fn candidates_from_invidious(root: &Value) -> Vec<StreamCandidate> {
    let mut out = Vec::new();
    for (key, progressive) in [("adaptiveFormats", false), ("formatStreams", true)] {
        let Some(arr) = root.get(key).and_then(Value::as_array) else {
            continue;
        };
        for f in arr {
            let Some(url) = f
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            else {
                continue;
            };
            let (mime, codec) = split_mime(f.get("type").and_then(Value::as_str).unwrap_or(""));
            if mime.is_empty() {
                continue;
            }
            let is_audio = mime.starts_with("audio/");
            let is_video = mime.starts_with("video/");
            if !is_audio && !is_video {
                continue;
            }
            out.push(StreamCandidate {
                itag: f.get("itag").and_then(value_u32).unwrap_or(0),
                url: url.to_string(),
                mime_type: mime,
                codec,
                bitrate: f
                    .get("bitrate")
                    .and_then(value_u64)
                    .or_else(|| f.get("averageBitrate").and_then(value_u64))
                    .unwrap_or(0),
                content_length: f.get("clen").and_then(value_u64),
                has_audio: is_audio || (progressive && is_video),
                has_video: is_video,
                height: f
                    .get("resolution")
                    .and_then(Value::as_str)
                    .and_then(resolution_height),
                width: f.get("width").and_then(value_u32),
                fps: f.get("fps").and_then(value_u32),
                is_hls: false,
                sample_rate: f.get("audioSampleRate").and_then(value_u32),
                loudness_lkfs: None,
                audio_track_kind: AudioTrackKind::Unspecified,
                user_agent: None,
            });
        }
    }
    out
}

fn resolution_height(s: &str) -> Option<u64> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn audio_fidelity_score(c: &StreamCandidate) -> (AudioTrackKind, u8, u64, u32) {
    let mime = c.mime_type.to_ascii_lowercase();
    let codec = c.codec.to_ascii_lowercase();
    // Normalise kbps-reported yt-dlp `tbr`/`abr` (< 10_000) into bps so ranking
    // thresholds behave identically across InnerTube and yt-dlp candidates.
    let eff_bps = if c.bitrate > 0 && c.bitrate < 10_000 {
        c.bitrate.saturating_mul(1_000)
    } else {
        c.bitrate
    };
    let is_lossless = mime.contains("flac")
        || mime.contains("wav")
        || mime.contains("alac")
        || codec.contains("flac")
        || codec.contains("alac")
        || codec.starts_with("pcm");
    let is_opus = codec.contains("opus");
    let is_he_aac = codec.contains("mp4a.40.5") || codec.contains("he-aac");
    let is_aac_lc = !is_he_aac
        && (mime.contains("mp4") || mime.contains("aac"))
        && (codec.contains("mp4a.40.2") || codec.is_empty() || codec == "aac");
    let is_vorbis_or_mp3 = codec.contains("vorbis")
        || (mime.contains("ogg") && !is_opus)
        || mime.contains("mpeg")
        || mime.contains("mp3");

    let tier = if is_lossless {
        7
    } else if c.itag == 774 || (is_opus && eff_bps >= 200_000) {
        6
    } else if c.itag == 141 || (is_aac_lc && eff_bps >= 200_000) {
        5
    } else if c.itag == 251 || (is_opus && eff_bps >= 100_000) {
        4
    } else if c.itag == 140
        || c.itag == 172
        || c.itag == 171
        || (is_aac_lc && !matches!(c.itag, 139 | 599) && eff_bps >= 80_000)
        || is_vorbis_or_mp3
    {
        3
    } else if c.itag == 250 || (is_opus && eff_bps >= 65_000) {
        2
    } else {
        1
    };
    (
        c.audio_track_kind,
        tier,
        eff_bps,
        c.sample_rate.unwrap_or(0),
    )
}

fn codec_is_h264(codec: &str) -> bool {
    let c = codec.to_ascii_lowercase();
    c.contains("avc1") || c.contains("h264")
}

fn codec_is_vp9(codec: &str) -> bool {
    let c = codec.to_ascii_lowercase();
    c.contains("vp9") || c.contains("vp09")
}

fn codec_is_vp9_or_av1(codec: &str) -> bool {
    let c = codec.to_ascii_lowercase();
    codec_is_vp9(&c) || c.contains("av01") || c.contains("av1")
}

fn direct_or_hls_pool<'a>(
    candidates: &'a [StreamCandidate],
    predicate: impl Fn(&StreamCandidate) -> bool,
) -> Vec<&'a StreamCandidate> {
    let direct: Vec<&StreamCandidate> = candidates
        .iter()
        .filter(|c| !c.url.is_empty() && !c.is_hls && predicate(c))
        .collect();
    if direct.is_empty() {
        candidates
            .iter()
            .filter(|c| !c.url.is_empty() && predicate(c))
            .collect()
    } else {
        direct
    }
}

fn pick_first_max_audio<'a>(
    pool: impl IntoIterator<Item = &'a StreamCandidate>,
) -> Option<&'a StreamCandidate> {
    let mut best: Option<(&'a StreamCandidate, (AudioTrackKind, u8, u64, u32))> = None;
    for c in pool {
        let s = audio_fidelity_score(c);
        if best.is_none_or(|(_, bs)| s > bs) {
            best = Some((c, s));
        }
    }
    best.map(|(c, _)| c)
}

fn is_direct_http_candidate(c: &StreamCandidate) -> bool {
    !c.is_hls && (c.url.starts_with("http://") || c.url.starts_with("https://"))
}

fn select_direct_probe_candidate(candidates: &[StreamCandidate]) -> Option<&StreamCandidate> {
    pick_first_max_audio(
        candidates
            .iter()
            .filter(|c| is_direct_http_candidate(c) && c.has_audio && !c.has_video),
    )
    .or_else(|| {
        pick_first_max_audio(
            candidates
                .iter()
                .filter(|c| is_direct_http_candidate(c) && c.has_audio),
        )
    })
    .or_else(|| {
        let direct_video = || {
            candidates
                .iter()
                .filter(|c| is_direct_http_candidate(c) && c.has_video)
        };
        direct_video()
            .filter(|c| c.height.is_some_and(|h| h <= 1080))
            .max_by_key(|c| {
                (
                    c.height.unwrap_or(0),
                    codec_is_h264(&c.codec),
                    c.fps.unwrap_or(0),
                    c.bitrate,
                )
            })
            .or_else(|| {
                direct_video()
                    .min_by_key(|c| (c.height.unwrap_or(u64::MAX), std::cmp::Reverse(c.bitrate)))
            })
    })
}

fn select_best_audio_candidate(candidates: &[StreamCandidate]) -> Option<&StreamCandidate> {
    let audio_only = direct_or_hls_pool(candidates, |c| c.has_audio && !c.has_video);
    if let Some(best) = pick_first_max_audio(audio_only) {
        return Some(best);
    }
    let any_audio = direct_or_hls_pool(candidates, |c| c.has_audio);
    pick_first_max_audio(any_audio)
}

fn find_candidate_by_itag(
    candidates: &[StreamCandidate],
    target_itag: u32,
) -> Option<&StreamCandidate> {
    candidates
        .iter()
        .filter(|c| !c.url.is_empty() && c.itag == target_itag)
        .min_by_key(|c| (c.is_hls, std::cmp::Reverse(c.audio_track_kind)))
}

pub(crate) fn select_video_with_max_height(
    candidates: &[StreamCandidate],
    max_height: u32,
) -> Option<ResolvedStream> {
    let pool = direct_or_hls_pool(candidates, |c| c.has_video);
    if pool.is_empty() {
        return None;
    }

    let under_cap: Vec<&StreamCandidate> = pool
        .iter()
        .copied()
        .filter(|c| c.height.is_some_and(|h| h <= u64::from(max_height)))
        .collect();

    if under_cap.is_empty() {
        return pool
            .into_iter()
            .min_by_key(|c| (c.height.unwrap_or(u64::MAX), std::cmp::Reverse(c.bitrate)))
            .map(|c| to_resolved(c, true));
    }

    if max_height <= 360 {
        if let Some(muxed) = under_cap
            .iter()
            .copied()
            .filter(|c| c.has_audio)
            .max_by_key(|c| (c.height.unwrap_or(0), c.bitrate))
        {
            return Some(to_resolved(muxed, true));
        }
        return under_cap
            .into_iter()
            .max_by_key(|c| {
                (
                    c.height.unwrap_or(0),
                    codec_is_h264(&c.codec),
                    c.fps.unwrap_or(0),
                    c.bitrate,
                )
            })
            .map(|c| to_resolved(c, true));
    }

    if max_height <= 1080 {
        return under_cap
            .into_iter()
            .max_by_key(|c| {
                (
                    c.height.unwrap_or(0),
                    codec_is_h264(&c.codec),
                    c.fps.unwrap_or(0),
                    c.bitrate,
                )
            })
            .map(|c| to_resolved(c, true));
    }

    let above_1080: Vec<&StreamCandidate> = under_cap
        .iter()
        .copied()
        .filter(|c| c.height.unwrap_or(0) > 1080)
        .collect();
    if !above_1080.is_empty() {
        return above_1080
            .into_iter()
            .max_by_key(|c| {
                (
                    c.height.unwrap_or(0),
                    codec_is_vp9_or_av1(&c.codec),
                    codec_is_vp9(&c.codec),
                    c.fps.unwrap_or(0),
                    c.bitrate,
                )
            })
            .map(|c| to_resolved(c, true));
    }

    under_cap
        .into_iter()
        .max_by_key(|c| {
            (
                c.height.unwrap_or(0),
                codec_is_h264(&c.codec),
                c.fps.unwrap_or(0),
                c.bitrate,
            )
        })
        .map(|c| to_resolved(c, true))
}

pub(crate) fn build_video_stream_catalog(
    video_id: &str,
    candidates: &[StreamCandidate],
    captions: Vec<CaptionTrack>,
    expires_in_secs: u64,
) -> VideoStreamCatalog {
    let mut seen_itags = HashSet::new();
    let mut formats = Vec::new();
    for c in candidates {
        if !c.has_video || c.is_hls || c.url.is_empty() {
            continue;
        }
        if c.itag != 0 && !seen_itags.insert(c.itag) {
            continue;
        }
        formats.push(VideoFormatInfo {
            itag: c.itag,
            height: c.height.and_then(|h| u32::try_from(h).ok()).unwrap_or(0),
            width: c.width.unwrap_or(0),
            fps: c.fps.unwrap_or(0),
            bitrate: c.bitrate,
            mime_type: c.mime_type.clone(),
            codec: c.codec.clone(),
            is_muxed: c.has_video && c.has_audio,
            content_length: c.content_length,
        });
    }
    formats
        .sort_by_key(|f| std::cmp::Reverse((f.height, f.fps, codec_is_h264(&f.codec), f.bitrate)));
    let best_audio_itag = select_best_audio_candidate(candidates)
        .map(|c| c.itag)
        .filter(|&it| it != 0);
    VideoStreamCatalog {
        video_id: video_id.to_string(),
        formats,
        best_audio_itag,
        captions,
        expires_in_secs,
    }
}

/// Apply the selection policy shared by all three tiers.
///
/// Direct HTTP streams (`!is_hls`) are preferred over HLS manifests; HLS is
/// only used if no direct stream is available. Audio ranks by original-track
/// flag (`audio_is_default`) then audiophile fidelity: Lossless (FLAC/WAV) >
/// Premium 256k Opus (itag 774) > Premium 256k AAC-LC (itag 141) > High-Fidelity
/// 48 kHz Opus (>=100 kbps, itag 251) > AAC-LC (itag 140) / Vorbis / MP3 >
/// HE-AAC / low-bitrate Opus. Video prefers highest-bitrate muxed formats,
/// falling back to the best `<= 1080p` H.264/VP9 stream (or best available).
pub(crate) fn select_stream(
    candidates: &[StreamCandidate],
    want_video: bool,
) -> Option<ResolvedStream> {
    if want_video {
        let mut pool = direct_or_hls_pool(candidates, |c| c.has_video);
        if pool.is_empty() {
            return None;
        }
        let mut combined: Vec<&StreamCandidate> =
            pool.iter().copied().filter(|c| c.has_audio).collect();
        combined.sort_by_key(|c| std::cmp::Reverse(c.bitrate));
        if let Some(best) = combined.first() {
            return Some(to_resolved(best, true));
        }
        let under_1080: Vec<&StreamCandidate> = pool
            .iter()
            .copied()
            .filter(|c| c.height.is_some_and(|h| h <= 1080))
            .collect();
        if let Some(best) = under_1080.into_iter().max_by_key(|c| {
            let codec_rank: u8 = if codec_is_h264(&c.codec) {
                2
            } else if codec_is_vp9(&c.codec) {
                1
            } else {
                0
            };
            (
                c.height.unwrap_or(0),
                codec_rank,
                c.fps.unwrap_or(0),
                c.bitrate,
            )
        }) {
            return Some(to_resolved(best, true));
        }
        pool.sort_by_key(|c| (c.height.unwrap_or(0), c.bitrate));
        pool.last().map(|c| to_resolved(c, true))
    } else {
        select_best_audio_candidate(candidates).map(|c| to_resolved(c, false))
    }
}

fn to_resolved(c: &StreamCandidate, is_video: bool) -> ResolvedStream {
    ResolvedStream {
        url: c.url.clone(),
        mime_type: c.mime_type.clone(),
        content_length: c.content_length,
        bitrate: c.bitrate,
        codec: c.codec.clone(),
        is_video,
        sample_rate: c.sample_rate,
        loudness_lkfs: c.loudness_lkfs,
        itag: (c.itag != 0).then_some(c.itag),
        is_hls: c.is_hls,
        user_agent: c.user_agent.clone(),
    }
}

/// Parse a yt-dlp JSON dump and select a stream.
#[cfg(test)]
pub(crate) fn parse_ytdlp_output(root: &Value, want_video: bool) -> Option<ResolvedStream> {
    select_stream(&candidates_from_ytdlp(root), want_video)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> ResolvedStream {
        ResolvedStream {
            url: "https://example.com/stream".into(),
            mime_type: "audio/mp4".into(),
            content_length: Some(1_000),
            bitrate: 130_000,
            codec: "mp4a.40.2".into(),
            is_video: false,
            sample_rate: Some(44_100),
            loudness_lkfs: None,
            itag: Some(140),
            is_hls: false,
            user_agent: None,
        }
    }

    fn player_fixture() -> Value {
        json!({
            "playabilityStatus": { "status": "OK" },
            "playerConfig": {
                "audioConfig": {
                    "trackAbsoluteLoudnessLkfs": -9.18,
                    "perceptualLoudnessDb": -9.18
                }
            },
            "streamingData": {
                "formats": [
                    { "itag": 18, "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                      "bitrate": 500_000, "url": "https://muxed-360p", "audioChannels": 2, "height": 360 }
                ],
                "adaptiveFormats": [
                    { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                      "bitrate": 130_000, "audioSampleRate": "44100", "url": "https://audio-medium", "contentLength": "3400000" },
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"",
                      "bitrate": 160_000, "audioSampleRate": "48000", "url": "https://audio-high" },
                    { "itag": 137, "mimeType": "video/mp4; codecs=\"avc1.640028\"",
                      "bitrate": 3_000_000, "url": "https://video-high" },
                    { "itag": 22, "mimeType": "video/mp4; codecs=\"avc1.64001F, mp4a.40.2\"",
                      "bitrate": 1_100_000, "url": "https://muxed-720", "audioChannels": 2, "height": 720 },
                    { "itag": 1, "mimeType": "video/mp4", "bitrate": 9_999_999,
                      "url": "https://x", "signatureCipher": "s=abc&sp=sig&url=https://y" }
                ]
            }
        })
    }

    #[test]
    fn player_loudness_keeps_absolute_lkfs_and_converts_relative_db() {
        for (config, expected) in [
            (
                serde_json::json!({"trackAbsoluteLoudnessLkfs": -22.5, "loudnessDb": 4.0}),
                -22.5,
            ),
            (serde_json::json!({"loudnessDb": 4.0}), -10.0),
            (serde_json::json!({"loudnessDb": -3.5}), -17.5),
            (serde_json::json!({"perceptualLoudnessDb": "2.5"}), -11.5),
            (serde_json::json!({"loudnessDb": -100.0}), -60.0),
            (serde_json::json!({"loudnessDb": 100.0}), 0.0),
        ] {
            let player = serde_json::json!({"playerConfig": {"audioConfig": config}});
            assert_eq!(extract_player_loudness_lkfs(&player), Some(expected));
        }
    }

    #[test]
    fn player_audio_prefers_native_hifi_opus_48khz_and_extracts_loudness() {
        let cands = candidates_from_player(&player_fixture());
        let audio = select_stream(&cands, false).expect("audio candidate");
        assert_eq!(audio.url, "https://audio-high");
        assert_eq!(audio.mime_type, "audio/webm");
        assert_eq!(audio.codec, "opus");
        assert_eq!(audio.bitrate, 160_000);
        assert_eq!(audio.sample_rate, Some(48_000));
        assert!((audio.loudness_lkfs.expect("loudness") - (-9.18)).abs() < 0.01);
        assert!(!audio.is_video);

        let video = select_stream(&cands, true).expect("video candidate");
        assert_eq!(video.url, "https://muxed-720");
        assert!(video.is_video);
        assert!(video.codec.contains("mp4a"));
        assert!(!video.url.contains("signature"));
    }

    #[test]
    fn audio_selection_ranks_audiophile_tiers_and_hls_fallback() {
        let cand =
            |url: &str, mime: &str, codec: &str, bitrate: u64, is_hls: bool| StreamCandidate {
                itag: 0,
                url: url.into(),
                mime_type: mime.into(),
                codec: codec.into(),
                bitrate,
                content_length: None,
                has_audio: true,
                has_video: false,
                height: None,
                width: None,
                fps: None,
                is_hls,
                sample_rate: Some(48_000),
                loudness_lkfs: None,
                audio_track_kind: AudioTrackKind::Unspecified,
                user_agent: None,
            };

        let opus_774 = cand("https://opus-774", "audio/webm", "opus", 256_000, false);
        let aac_141 = cand("https://aac-141", "audio/mp4", "mp4a.40.2", 256_000, false);
        let opus_251 = cand("https://opus-251", "audio/webm", "opus", 160_000, false);
        let aac_140 = cand("https://aac-140", "audio/mp4", "mp4a.40.2", 130_000, false);
        let opus_249 = cand("https://opus-249", "audio/webm", "opus", 55_000, false);
        let he_aac = cand("https://he-aac", "audio/mp4", "mp4a.40.5", 192_000, false);
        let flac = cand("https://flac", "audio/flac", "flac", 900_000, false);

        // Lossless FLAC beats all lossy formats.
        assert_eq!(
            select_stream(&[opus_774.clone(), flac], false).unwrap().url,
            "https://flac"
        );
        // Premium 256k Opus (itag 774) beats Premium 256k AAC (itag 141) beats itag 251.
        assert_eq!(
            select_stream(&[aac_141.clone(), opus_774, opus_251.clone()], false)
                .unwrap()
                .url,
            "https://opus-774"
        );
        // Premium 256k AAC (itag 141) beats standard 160k Opus (itag 251).
        assert_eq!(
            select_stream(&[opus_251.clone(), aac_141], false)
                .unwrap()
                .url,
            "https://aac-141"
        );
        // Standard 160k Opus (itag 251) beats 130k AAC-LC (itag 140).
        assert_eq!(
            select_stream(&[aac_140.clone(), opus_251], false)
                .unwrap()
                .url,
            "https://opus-251"
        );
        // 130k AAC-LC (itag 140) beats low-bitrate 55k Opus (itag 249) and HE-AAC.
        assert_eq!(
            select_stream(&[opus_249, he_aac, aac_140], false)
                .unwrap()
                .url,
            "https://aac-140"
        );

        let only_hls = vec![cand(
            "https://hls-only",
            "audio/mp4",
            "mp4a.40.2",
            128_000,
            true,
        )];
        assert_eq!(
            select_stream(&only_hls, false).unwrap().url,
            "https://hls-only"
        );
    }

    #[test]
    fn player_skips_ciphered_formats() {
        let root = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": { "adaptiveFormats": [
                { "mimeType": "audio/mp4", "bitrate": 500_000, "url": "https://plain" },
                { "mimeType": "audio/mp4", "bitrate": 900_000, "cipher": "something" }
            ] }
        });
        let cands = candidates_from_player(&root);
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].url, "https://plain");
    }

    #[test]
    fn ytdlp_selection() {
        let root = json!({
            "id": "abc",
            "url": "https://selected-audio",
            "ext": "m4a",
            "format_id": "140",
            "tbr": 129.0,
            "vcodec": "none",
            "acodec": "mp4a.40.2",
            "filesize": 3_200_000,
            "formats": [
                { "format_id": "137", "ext": "mp4", "url": "https://v-only",
                  "vcodec": "avc1.640028", "acodec": "none", "tbr": 3000.0, "height": 1080 },
                { "format_id": "140", "ext": "m4a", "url": "https://a-only",
                  "vcodec": "none", "acodec": "mp4a.40.2", "tbr": 129.0 },
                { "format_id": "22", "ext": "mp4", "url": "https://muxed",
                  "vcodec": "avc1.64001F", "acodec": "mp4a.40.2", "tbr": 1100.0, "height": 720 },
                { "format_id": "93", "ext": "mp4", "url": "https://hls",
                  "vcodec": "avc1", "acodec": "aac", "tbr": 900.0,
                  "protocol": "m3u8_native", "height": 360 }
            ]
        });

        let audio = parse_ytdlp_output(&root, false).expect("audio");
        assert_eq!(audio.url, "https://selected-audio");
        assert_eq!(audio.mime_type, "audio/mp4");
        assert_eq!(audio.codec, "mp4a.40.2");
        assert_eq!(audio.bitrate, 129);
        assert_eq!(audio.content_length, Some(3_200_000));
        assert!(!audio.is_video);

        let video = parse_ytdlp_output(&root, true).expect("video");
        assert_eq!(video.url, "https://muxed");
        assert_eq!(video.mime_type, "video/mp4");
        assert!(video.codec.contains('+'));
        assert!(!video.url.contains("hls"));
    }

    #[test]
    fn ytdlp_requested_formats_are_candidates() {
        let root = json!({
            "requested_formats": [
                { "ext": "webm", "url": "https://merged-video", "vcodec": "vp9", "acodec": "none", "tbr": 2400.0, "height": 1080 },
                { "ext": "webm", "url": "https://merged-audio", "vcodec": "none", "acodec": "opus", "tbr": 160.0 }
            ]
        });
        let cands = candidates_from_ytdlp(&root);
        assert_eq!(cands.len(), 2);
        let audio = parse_ytdlp_output(&root, false).expect("audio");
        assert_eq!(audio.url, "https://merged-audio");
        assert_eq!(audio.mime_type, "audio/webm");
    }

    #[test]
    fn invidious_selection() {
        let root = json!({
            "title": "x",
            "adaptiveFormats": [
                { "url": "https://iv-audio", "type": "audio/mp4; codecs=\"mp4a.40.2\"",
                  "bitrate": "130000", "clen": "3400000", "itag": "140" },
                { "url": "https://iv-video", "type": "video/webm; codecs=\"vp9\"",
                  "bitrate": "2500000", "clen": "12000000", "itag": "303", "resolution": "1080p" }
            ],
            "formatStreams": [
                { "url": "https://iv-muxed", "type": "video/mp4; codecs=\"avc1.64001F, mp4a.40.2\"",
                  "bitrate": "1100000", "clen": "9000000", "itag": "22", "resolution": "720p" }
            ]
        });
        let cands = candidates_from_invidious(&root);
        let audio = select_stream(&cands, false).expect("audio");
        assert_eq!(audio.url, "https://iv-audio");
        assert_eq!(audio.mime_type, "audio/mp4");
        assert_eq!(audio.content_length, Some(3_400_000));

        let video = select_stream(&cands, true).expect("video");
        assert_eq!(video.url, "https://iv-muxed");
        assert!(video.is_video);
    }

    #[test]
    fn selection_without_audio_is_none() {
        let cands = vec![StreamCandidate {
            itag: 136,
            url: "https://v".into(),
            mime_type: "video/mp4".into(),
            codec: "avc1".into(),
            bitrate: 1_000,
            content_length: None,
            has_audio: false,
            has_video: true,
            height: Some(720),
            width: Some(1280),
            fps: Some(30),
            is_hls: false,
            sample_rate: None,
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        }];
        assert!(select_stream(&cands, false).is_none());
        assert!(select_stream(&cands, true).is_some());
    }

    #[tokio::test]
    async fn cache_respects_ttl() {
        let resolver = StreamResolver::new(ResolverConfig {
            cache_ttl: Some(Duration::from_millis(50)),
            ..ResolverConfig::default()
        });
        resolver.cache_store("k".to_string(), "abc".to_string(), sample());
        assert_eq!(resolver.cache_get("k"), Some(sample()));
        tokio::time::sleep(Duration::from_millis(90)).await;
        assert_eq!(resolver.cache_get("k"), None);
        // Expired entries linger until the next insert sweep.
        assert_eq!(resolver.cache_len(), 1);
        resolver.clear_cache();
        assert_eq!(resolver.cache_len(), 0);
    }

    #[test]
    fn cache_keys_distinguish_kinds() {
        assert_eq!(StreamResolver::cache_key("abc", false), "a:abc");
        assert_eq!(StreamResolver::cache_key("abc", true), "v:abc");
    }

    fn auth_session() -> YouTubeAuthSession {
        YouTubeAuthSession {
            cookies: vec![crate::auth::AuthCookie {
                name: "SAPISID".into(),
                value: "resolver-sapisid".into(),
                domain: "youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: Some(1_800_000_000),
            }],
            auth_user: 0,
        }
    }

    #[test]
    fn set_auth_clears_stream_cache_on_change() {
        let resolver = StreamResolver::new(ResolverConfig::default());
        resolver.cache_store("a:abc".into(), "abc".into(), sample());
        assert_eq!(resolver.cache_len(), 1);
        assert!(!resolver.is_authenticated());

        // None -> None: identity unchanged, cache survives.
        resolver.set_auth(None);
        assert_eq!(resolver.cache_len(), 1);

        // Sign-in: cache dropped, auth visible immediately.
        resolver.set_auth(Some(auth_session()));
        assert_eq!(resolver.cache_len(), 0);
        assert!(resolver.is_authenticated());

        // Re-setting the identical session keeps the (re)built cache stable.
        resolver.cache_store("a:abc".into(), "abc".into(), sample());
        let same = resolver.auth.read().clone();
        assert!(same.is_some());
        resolver.set_auth(same);
        assert_eq!(resolver.cache_len(), 1);

        // Sign-out drops it again.
        resolver.set_auth(None);
        assert_eq!(resolver.cache_len(), 0);
        assert!(!resolver.is_authenticated());
    }

    #[test]
    fn temp_cookie_jar_writes_then_deletes() {
        let export_dir = std::env::temp_dir().join(format!(
            "rytm-cookie-export-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&export_dir);
        std::fs::create_dir_all(&export_dir).expect("create test dir");

        let jar = TempCookieJar::write(&auth_session(), Some(&export_dir)).expect("jar written");
        assert!(jar.path.starts_with(&export_dir));
        assert!(jar.path.exists());
        let text = std::fs::read_to_string(&jar.path).expect("readable");
        assert!(text.starts_with("# Netscape HTTP Cookie File"));
        assert!(text.contains("SAPISID\tresolver-sapisid"));
        let path = jar.path.clone();
        drop(jar);
        assert!(!path.exists(), "RAII drop removed the temp jar");

        let _ = std::fs::remove_dir_all(&export_dir);
    }

    #[test]
    fn temp_jar_names_are_unique_per_call_and_fail_closed_without_dir() {
        assert!(TempCookieJar::write(&auth_session(), None).is_none());
        let missing_dir = std::env::temp_dir().join(format!(
            "rytm-missing-export-dir-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&missing_dir);
        #[cfg(not(unix))]
        assert!(TempCookieJar::write(&auth_session(), Some(&missing_dir)).is_none());

        let export_dir = std::env::temp_dir().join(format!(
            "rytm-cookie-unique-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&export_dir);
        std::fs::create_dir_all(&export_dir).expect("create unique test dir");
        let a = TempCookieJar::write(&auth_session(), Some(&export_dir)).expect("jar a");
        let b = TempCookieJar::write(&auth_session(), Some(&export_dir)).expect("jar b");
        assert_ne!(a.path, b.path);
        assert!(a.path.exists());
        assert!(b.path.exists());
        drop(a);
        drop(b);
        let _ = std::fs::remove_dir_all(&export_dir);
    }

    #[test]
    fn extract_visitor_data_parses_sw_js_and_watch_html() {
        let sw_raw =
            ")]}'\n[[\"sw\",1,[[\"ctx\",0,0,0,0,0,0,0,0,0,0,0,0,\"CgtkY0tFdGZfSHBvcyo=\"]]]]";
        assert_eq!(
            extract_visitor_data_from_sw_js(sw_raw).as_deref(),
            Some("CgtkY0tFdGZfSHBvcyo=")
        );

        let sw_nested = ")]}'\n[[[[{\"v\":\"CgtkY0tFdGZfSHBvcy12Mw==\"}]]]]";
        assert_eq!(
            extract_visitor_data_from_sw_js(sw_nested).as_deref(),
            Some("CgtkY0tFdGZfSHBvcy12Mw==")
        );

        let html = r#"<script>var ytcfg={"INNERTUBE_API_KEY":"k","visitorData":"Cgtsb2NhbC12aXNpdG9yLWRhdGE="};</script>"#;
        assert_eq!(
            extract_visitor_data_from_html(html).as_deref(),
            Some("Cgtsb2NhbC12aXNpdG9yLWRhdGE=")
        );
        assert_eq!(extract_visitor_data_from_html("<html>empty</html>"), None);
    }

    #[test]
    fn player_clients_roster_order_and_specs() {
        assert_eq!(PLAYER_CLIENTS.len(), 3);
        assert_eq!(PLAYER_CLIENTS[0].client, "VISIONOS");
        assert_eq!(PLAYER_CLIENTS[0].client_name, "101");
        assert!(PLAYER_CLIENTS[0].needs_visitor_data);

        assert_eq!(PLAYER_CLIENTS[1].client, "IOS");
        assert_eq!(PLAYER_CLIENTS[1].client_name, "5");
        assert_eq!(PLAYER_CLIENTS[1].version, "20.10.4");
        assert!(!PLAYER_CLIENTS[1].needs_visitor_data);
        assert!(!PLAYER_CLIENTS[1].allow_auth);

        assert_eq!(PLAYER_CLIENTS[2].client, "ANDROID_VR");
        assert_eq!(PLAYER_CLIENTS[2].client_name, "28");
        assert_eq!(PLAYER_CLIENTS[2].version, "1.60.19");
    }

    #[test]
    fn expire_ttl_parses_googlevideo_and_clamps_to_system_time() {
        let url = "https://rr3---sn-ogueln7s.googlevideo.com/videoplayback?expire=1700001000&itag=251&clen=123";
        assert_eq!(parse_url_expire_secs(url), Some(1_700_001_000));
        assert_eq!(parse_url_expire_secs("https://example.com/no-expire"), None);

        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let long_ttl = Duration::from_secs(6 * 3600);
        // Remaining = 1000 - 60 = 940s < 6h -> clamps to 940s.
        let exp = compute_expires_at(now, long_ttl, url);
        assert_eq!(exp.duration_since(now).unwrap(), Duration::from_secs(940));

        // Short TTL wins when < remaining.
        let short_ttl = Duration::from_secs(120);
        let exp_short = compute_expires_at(now, short_ttl, url);
        assert_eq!(
            exp_short.duration_since(now).unwrap(),
            Duration::from_secs(120)
        );

        // Expired or <= 60s remaining clamps to 0.
        let almost_expired = "https://rr.googlevideo.com/videoplayback?expire=1700000030";
        let exp_zero = compute_expires_at(now, long_ttl, almost_expired);
        assert_eq!(exp_zero.duration_since(now).unwrap(), Duration::ZERO);
    }

    #[test]
    fn video_stream_catalog_deduplicates_extracts_captions_and_prefers_default_audio() {
        let player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "formats": [
                    { "itag": 18, "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                      "bitrate": 500_000, "width": 640, "height": 360, "fps": 30,
                      "audioChannels": 2, "url": "https://muxed-360" }
                ],
                "adaptiveFormats": [
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"",
                      "bitrate": 165_000, "audioSampleRate": "48000",
                      "audioTrack": { "displayName": "Japanese (dubbed)", "id": "ja.3", "audioIsDefault": false },
                      "url": "https://audio-dub" },
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"",
                      "bitrate": 150_000, "audioSampleRate": "48000",
                      "audioTrack": { "displayName": "English original", "id": "en.4", "audioIsDefault": true },
                      "url": "https://audio-orig" },
                    { "itag": 137, "mimeType": "video/mp4; codecs=\"avc1.640028\"",
                      "bitrate": 3_000_000, "width": 1920, "height": 1080, "fps": 30,
                      "contentLength": "12000000", "url": "https://v-1080-avc" },
                    { "itag": 137, "mimeType": "video/mp4; codecs=\"avc1.640028\"",
                      "bitrate": 2_900_000, "width": 1920, "height": 1080, "fps": 30,
                      "url": "https://v-1080-avc-dup" },
                    { "itag": 313, "mimeType": "video/webm; codecs=\"vp9\"",
                      "bitrate": 12_000_000, "width": 3840, "height": 2160, "fps": 30,
                      "url": "https://v-2160-vp9" },
                    { "itag": 401, "mimeType": "video/mp4; codecs=\"av01.0.12M.08\"",
                      "bitrate": 10_000_000, "width": 3840, "height": 2160, "fps": 30,
                      "url": "https://v-2160-av1" }
                ]
            },
            "captions": {
                "playerCaptionsTracklistRenderer": {
                    "captionTracks": [
                        { "baseUrl": "https://www.youtube.com/api/timedtext?v=abc&lang=en",
                          "name": { "simpleText": "English" }, "languageCode": "en" },
                        { "baseUrl": "https://www.youtube.com/api/timedtext?v=abc&lang=ja&kind=asr",
                          "name": { "runs": [ { "text": "Japanese (auto-generated)" } ] },
                          "languageCode": "ja", "kind": "asr" }
                    ]
                }
            }
        });

        let cands = candidates_from_player(&player);
        let captions = extract_captions_from_player(&player);
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0].lang_code, "en");
        assert!(!captions[0].is_asr);
        assert_eq!(captions[1].lang_code, "ja");
        assert!(captions[1].is_asr);

        // Original/default audio track wins even when dubbed track has slightly higher bitrate.
        let audio = select_stream(&cands, false).expect("audio");
        assert_eq!(audio.url, "https://audio-orig");
        assert_eq!(audio.itag, Some(251));

        let catalog = build_video_stream_catalog("abc", &cands, captions, 3600);
        assert_eq!(catalog.video_id, "abc");
        assert_eq!(catalog.best_audio_itag, Some(251));
        assert_eq!(catalog.expires_in_secs, 3600);
        // Deduplicated by itag: 18, 137 (once), 313, 401 => 4 formats.
        assert_eq!(catalog.formats.len(), 4);
        assert_eq!(catalog.formats[0].height, 2160);
        assert!(catalog.formats.iter().any(|f| f.itag == 18 && f.is_muxed));

        // Max height selection: <= 1080 prefers avc1; > 1080 prefers vp9/av1; <= 360 prefers muxed.
        let v1080 = select_video_with_max_height(&cands, 1080).expect("1080");
        assert_eq!(v1080.itag, Some(137));
        let v2160 = select_video_with_max_height(&cands, 2160).expect("2160");
        assert_eq!(v2160.itag, Some(313));
        let v360 = select_video_with_max_height(&cands, 360).expect("360");
        assert_eq!(v360.itag, Some(18));

        // Adaptive-only resolve_video (without muxed) picks <= 1080p avc1/vp9 instead of 4K.
        let adaptive_only: Vec<StreamCandidate> =
            cands.into_iter().filter(|c| c.itag != 18).collect();
        let default_video = select_stream(&adaptive_only, true).expect("adaptive video");
        assert_eq!(default_video.itag, Some(137));
    }

    #[test]
    fn invalidate_removes_all_video_id_entries() {
        let resolver = StreamResolver::new(ResolverConfig::default());
        resolver.cache_store("a:vid1".into(), "vid1".into(), sample());
        resolver.cache_store("v:vid1:itag:137".into(), "vid1".into(), sample());
        resolver.cache_store("a:vid2".into(), "vid2".into(), sample());
        resolver.catalog_cache_store(
            "vid1".into(),
            CatalogCacheEntry {
                candidates: vec![],
                captions: vec![],
                expires_at: SystemTime::now() + Duration::from_secs(60),
            },
        );
        assert_eq!(resolver.cache_len(), 3);

        resolver.invalidate("vid1");
        assert_eq!(resolver.cache_len(), 1);
        assert!(resolver.cache_get("a:vid1").is_none());
        assert!(resolver.cache_get("v:vid1:itag:137").is_none());
        assert!(resolver.catalog_cache_get("vid1").is_none());
        assert!(resolver.cache_get("a:vid2").is_some());
    }

    #[test]
    fn caption_url_and_track_selection() {
        let tracks = vec![
            CaptionTrack {
                lang_code: "ja".into(),
                name: "Japanese (auto)".into(),
                is_asr: true,
                base_url: "https://www.youtube.com/api/timedtext?v=1&lang=ja".into(),
            },
            CaptionTrack {
                lang_code: "en".into(),
                name: "English".into(),
                is_asr: false,
                base_url: "https://www.youtube.com/api/timedtext?v=1&lang=en&fmt=vtt".into(),
            },
        ];
        assert_eq!(
            select_caption_track(&tracks, Some("ja")).map(|t| t.lang_code.as_str()),
            Some("ja")
        );
        assert_eq!(
            select_caption_track(&tracks, None).map(|t| t.lang_code.as_str()),
            Some("en")
        );
        assert_eq!(
            ensure_vtt_format_url(&tracks[0].base_url),
            "https://www.youtube.com/api/timedtext?v=1&lang=ja&fmt=vtt"
        );
        assert_eq!(
            ensure_vtt_format_url(&tracks[1].base_url),
            "https://www.youtube.com/api/timedtext?v=1&lang=en&fmt=vtt"
        );
    }

    #[test]
    fn select_caption_track_preferred_respects_priority_and_fallback() {
        let manual_and_foreign = vec![
            CaptionTrack {
                lang_code: "th".into(),
                name: "Thai".into(),
                is_asr: false,
                base_url: "https://example.invalid/th".into(),
            },
            CaptionTrack {
                lang_code: "en".into(),
                name: "English".into(),
                is_asr: false,
                base_url: "https://example.invalid/en".into(),
            },
            CaptionTrack {
                lang_code: "ja".into(),
                name: "Japanese".into(),
                is_asr: false,
                base_url: "https://example.invalid/ja".into(),
            },
        ];
        assert_eq!(
            select_caption_track_preferred(&manual_and_foreign, &["ja"], false)
                .map(|t| t.lang_code.as_str()),
            Some("ja")
        );

        let foreign_manual_and_native_asr = vec![
            CaptionTrack {
                lang_code: "th".into(),
                name: "Thai".into(),
                is_asr: false,
                base_url: "https://example.invalid/th".into(),
            },
            CaptionTrack {
                lang_code: "ja".into(),
                name: "Japanese (auto)".into(),
                is_asr: true,
                base_url: "https://example.invalid/ja".into(),
            },
        ];
        assert_eq!(
            select_caption_track_preferred(&foreign_manual_and_native_asr, &["ja"], false)
                .map(|t| t.lang_code.as_str()),
            Some("ja")
        );

        let unrelated_only = vec![
            CaptionTrack {
                lang_code: "th".into(),
                name: "Thai".into(),
                is_asr: false,
                base_url: "https://example.invalid/th".into(),
            },
            CaptionTrack {
                lang_code: "id".into(),
                name: "Indonesian".into(),
                is_asr: false,
                base_url: "https://example.invalid/id".into(),
            },
        ];
        assert!(select_caption_track_preferred(&unrelated_only, &["ja"], false).is_none());
        assert_eq!(
            select_caption_track_preferred(&unrelated_only, &["ja"], true)
                .map(|t| t.lang_code.as_str()),
            Some("th")
        );
    }

    #[tokio::test]
    async fn single_flight_coalesces_concurrent_calls() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        let flight = Arc::new(SingleFlight::<u32>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let f = flight.clone();
            let c = calls.clone();
            tasks.push(tokio::spawn(async move {
                f.run_coalesced("a:same".to_string(), || {
                    let c = c.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        Ok(42)
                    }
                })
                .await
            }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap().unwrap(), 42);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_outage_is_never_reported_as_a_missing_video() {
        // Nothing listens on the port, so the request fails the way it does without a network.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let refused = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap_err();
        let ytdlp = InnerTubeError::YtDlpFailed {
            code: Some(1),
            stderr: "ERROR: [youtube] abc: Unable to download API page".into(),
        };
        let combined = combine_tier_errors(&InnerTubeError::Network(refused), &ytdlp);
        assert!(combined.is_unreachable(), "{combined}");
        // Callers that waited for the same request hear the same thing.
        assert!(FlightError::from_err(&combined).into_err().is_unreachable());
        for (status, unreachable) in [(503, true), (429, true), (403, false), (404, false)] {
            let shared = FlightError::from_err(&InnerTubeError::HttpStatus(status)).into_err();
            assert_eq!(shared.is_unreachable(), unreachable, "HTTP {status}");
        }
        let gone = InnerTubeError::NoStream("abc (UNPLAYABLE)".into());
        assert!(!combine_tier_errors(&gone, &ytdlp).is_unreachable());

        // A refused stream says nothing about the song either, until someone says it is gone.
        let refused = InnerTubeError::HttpStatus(403);
        let combined = combine_tier_errors(&refused, &ytdlp);
        assert!(
            !matches!(combined, InnerTubeError::NoStream(_)),
            "{combined}"
        );
        for (stderr, gone) in [
            ("ERROR: [youtube] abc: Video unavailable", true),
            ("ERROR: [youtube] abc: Private video. Sign in", true),
            (
                "ERROR: [youtube] abc: This video has been removed by the uploader",
                true,
            ),
            (
                "ERROR: [youtube] abc: Requested format is not available",
                false,
            ),
        ] {
            let ytdlp = InnerTubeError::YtDlpFailed {
                code: Some(1),
                stderr: stderr.into(),
            };
            let combined = combine_tier_errors(&refused, &ytdlp);
            assert_eq!(
                matches!(combined, InnerTubeError::NoStream(_)),
                gone,
                "{stderr}"
            );
        }
    }

    /// YouTube answers in the language of the request, and this app asks in Japanese.
    #[tokio::test]
    async fn a_bot_check_is_told_apart_from_a_video_that_needs_a_login() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let answers = [
            ("ログインして bot ではないことを確認してください", true),
            ("Sign in to confirm you’re not a bot", true),
            ("これは非公開動画です", false),
            ("年齢を確認するため、ログインしてください", false),
        ];
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for (reason, _) in answers {
                let (mut sock, _) = listener.accept().await.unwrap();
                let _ = sock.read(&mut [0u8; 4096]).await;
                let body = json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED", "reason": reason } });
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all((head + &body).as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        let resolver = StreamResolver::new(ResolverConfig::default());
        let endpoint = Box::leak(format!("http://127.0.0.1:{port}/player").into_boxed_str());
        let spec = PlayerClientSpec {
            endpoint,
            ..PLAYER_CLIENTS[0]
        };
        for (reason, is_bot_check) in answers {
            let error = resolver
                .try_innertube_client("abc", &spec, None, None)
                .await
                .unwrap_err();
            assert_eq!(
                matches!(error, InnerTubeError::BotCheck),
                is_bot_check,
                "{reason}"
            );
        }
        let _ = server.await;

        // Whatever yt-dlp adds, it stays a bot check, also for those who waited for the answer.
        let ytdlp = |stderr: &str| InnerTubeError::YtDlpFailed {
            code: Some(1),
            stderr: stderr.into(),
        };
        let asked_too = ytdlp("ERROR: [youtube] abc: Sign in to confirm you’re not a bot.");
        for (first, second) in [
            (
                InnerTubeError::BotCheck,
                &ytdlp("ERROR: [youtube] abc: timed out"),
            ),
            (InnerTubeError::HttpStatus(403), &asked_too),
            (InnerTubeError::NoStream("abc".into()), &asked_too),
        ] {
            let combined = combine_tier_errors(&first, second);
            let shared = FlightError::from_err(&combined).into_err();
            assert!(
                matches!(shared, InnerTubeError::BotCheck),
                "{first}: {shared}"
            );
        }
        // yt-dlp hears it nearly always. What YouTube told this app about the video counts more.
        let gone = InnerTubeError::NoStream("abc (ERROR: Video unavailable)".into());
        let combined = combine_tier_errors(&gone, &asked_too);
        assert!(
            matches!(combined, InnerTubeError::NoStream(_)),
            "{combined}"
        );
    }

    /// With the check forgotten this would ask the real YouTube, so the test never does that.
    #[tokio::test]
    async fn after_a_bot_check_nothing_asks_again_until_someone_waits_for_it() {
        let resolver = StreamResolver::new(ResolverConfig::default());
        let remembered = || resolver.bot_check.lock().is_some();
        *resolver.bot_check.lock() = Some(Instant::now());
        for answer in [
            resolver.resolve_audio("aaaaaaaaaaa").await.err(),
            resolver.resolve_video("aaaaaaaaaaa").await.err(),
            resolver
                .resolve_video_by_itag("aaaaaaaaaaa", Some(18), None)
                .await
                .err(),
            resolver.resolve_video_catalog("aaaaaaaaaaa").await.err(),
        ] {
            assert!(
                matches!(answer, Some(InnerTubeError::BotCheck)),
                "{answer:?}"
            );
        }
        // The second question of the same click.
        resolver.forget_bot_check(Duration::from_secs(30));
        assert!(remembered());
        // The next click.
        resolver.forget_bot_check(Duration::ZERO);
        assert!(!remembered());
    }

    #[test]
    fn a_stream_that_did_not_answer_is_not_blamed_on_the_video() {
        let unplayable = || InnerTubeError::NoStream("abc (UNPLAYABLE: not here)".into());
        let silent = || InnerTubeError::Unreachable("timed out".into());
        let mut refusals = Refusals {
            stream: Some(silent()),
            ..Refusals::default()
        };
        refusals.client_said(unplayable(), false);
        assert!(refusals.into_error("abc").is_unreachable());

        let mut refusals = Refusals {
            stream: Some(silent()),
            ..Refusals::default()
        };
        refusals.client_said(InnerTubeError::BotCheck, false);
        assert!(matches!(
            refusals.into_error("abc"),
            InnerTubeError::BotCheck
        ));

        let mut refusals = Refusals {
            stream: Some(silent()),
            ..Refusals::default()
        };
        refusals.client_said(unplayable(), true);
        assert!(
            refusals.into_error("abc").is_unreachable(),
            "also with a login"
        );

        // With a login, "only for members" is the last word.
        let members = || InnerTubeError::NoStream("abc (UNPLAYABLE: members only)".into());
        let mut refusals = Refusals::default();
        refusals.client_said(members(), true);
        refusals.client_said(InnerTubeError::BotCheck, false);
        assert!(refusals.into_error("abc").to_string().contains("members"));
    }

    #[test]
    fn flight_and_multi_tier_errors_never_duplicate_no_stream_prefix() {
        let tier1 = InnerTubeError::NoStream(
            "abc (UNPLAYABLE: This video is available to Music Premium members)".into(),
        );

        // SingleFlight round-trip: `from_err` must keep the RAW detail (no
        // Display prefix baked into the stored string), so `into_err` +
        // `Display` render the prefix exactly once.
        assert!(matches!(
            FlightError::from_err(&tier1),
            FlightError::NoStream(detail)
                if detail == "abc (UNPLAYABLE: This video is available to Music Premium members)"
        ));
        let flight_err = FlightError::from_err(&tier1).into_err();
        assert_eq!(flight_err.to_string(), tier1.to_string());
        assert_eq!(
            flight_err
                .to_string()
                .matches("no playable stream found for ")
                .count(),
            1,
            "flight round-trip duplicated the NoStream prefix"
        );

        // Multi-tier combination renders one concise detail, wrapped once.
        let tier2 = InnerTubeError::YtDlpFailed {
            code: Some(1),
            stderr: "ERROR: [youtube] abc: This video is available to Music Premium members only"
                .into(),
        };
        let combined = combine_tier_errors(&tier1, &tier2);
        let text = combined.to_string();
        assert_eq!(
            text.matches("no playable stream found for ").count(),
            1,
            "combined multi-tier error duplicated the NoStream prefix: {text}"
        );
        assert!(
            text.starts_with("no playable stream found for abc (UNPLAYABLE:"),
            "unexpected combined message: {text}"
        );
        assert!(text.contains("; yt-dlp: "), "missing tier 2 detail: {text}");

        // Idempotence: re-wrapping an already-rendered message (e.g. a third
        // tier joining the chain) never doubles the prefix.
        assert_eq!(InnerTubeError::no_stream(text.clone()).to_string(), text);
        // A raw detail is wrapped exactly once.
        assert_eq!(
            InnerTubeError::no_stream("abc (UNPLAYABLE)").to_string(),
            "no playable stream found for abc (UNPLAYABLE)"
        );
    }

    #[test]
    fn premium_and_members_errors_are_detected() {
        assert!(is_premium_members_error(&InnerTubeError::YtDlpFailed {
            code: Some(1),
            stderr: "ERROR: [youtube] azohlspRr3E: This video is available to Music Premium members only".into(),
        }));
        assert!(!is_premium_members_error(&InnerTubeError::YtDlpFailed {
            code: Some(1),
            stderr: "ERROR: Sign in to confirm you are not a bot".into(),
        }));
        assert!(is_premium_members_error(&InnerTubeError::NoStream(
            "azohlspRr3E (UNPLAYABLE: This video is available to Music Premium members)".into()
        )));
        assert!(!is_premium_members_error(&InnerTubeError::NoStream(
            "azohlspRr3E (LIVE_STREAM_OFFLINE)".into()
        )));
    }

    #[test]
    fn authed_player_roster_specs_and_order() {
        assert_eq!(AUTH_PLAYER_CLIENTS.len(), 3);
        assert_eq!(AUTH_PLAYER_CLIENTS[0].client, "TVHTML5");
        assert_eq!(AUTH_PLAYER_CLIENTS[0].client_name, "7");
        assert_eq!(AUTH_PLAYER_CLIENTS[0].version, "7.20250312.16.00");
        assert_eq!(AUTH_PLAYER_CLIENTS[0].endpoint, YT_PLAYER_URL);
        assert_eq!(AUTH_PLAYER_CLIENTS[0].auth_origin, YT_WEB_ORIGIN);
        assert!(AUTH_PLAYER_CLIENTS[0].allow_auth);
        assert!(!AUTH_PLAYER_CLIENTS[0].needs_visitor_data);

        assert_eq!(AUTH_PLAYER_CLIENTS[1].client, "VISIONOS");

        assert_eq!(AUTH_PLAYER_CLIENTS[2].client, "WEB_REMIX");
        assert_eq!(AUTH_PLAYER_CLIENTS[2].client_name, "67");
        assert_eq!(AUTH_PLAYER_CLIENTS[2].version, "1.20260401.01.00");
        assert_eq!(AUTH_PLAYER_CLIENTS[2].endpoint, YT_MUSIC_PLAYER_URL);
        assert_eq!(AUTH_PLAYER_CLIENTS[2].auth_origin, YT_MUSIC_ORIGIN);
        assert!(AUTH_PLAYER_CLIENTS[2].allow_auth);
        assert!(!AUTH_PLAYER_CLIENTS[2].needs_visitor_data);
    }

    #[test]
    fn high_quality_audio_ranks_774_141_251_140_even_with_vbr_variance() {
        let itag_cand =
            |itag: u32, mime: &str, codec: &str, bitrate: u64, is_hls: bool| StreamCandidate {
                itag,
                url: format!("https://stream/{itag}"),
                mime_type: mime.into(),
                codec: codec.into(),
                bitrate,
                content_length: None,
                has_audio: true,
                has_video: false,
                height: None,
                width: None,
                fps: None,
                is_hls,
                sample_rate: Some(48_000),
                loudness_lkfs: None,
                audio_track_kind: AudioTrackKind::Unspecified,
                user_agent: None,
            };

        // Quiet acoustic track VBR dips: 774 at 185k still beats 141 at 256k;
        // 251 at 92k still beats 140 at 129k; 140 beats 250/249/139.
        let c774 = itag_cand(774, "audio/webm", "opus", 185_000, false);
        let c141 = itag_cand(141, "audio/mp4", "mp4a.40.2", 256_000, false);
        let c251 = itag_cand(251, "audio/webm", "opus", 92_000, false);
        let c140 = itag_cand(140, "audio/mp4", "mp4a.40.2", 129_000, false);
        let c250 = itag_cand(250, "audio/webm", "opus", 70_000, false);
        let c249 = itag_cand(249, "audio/webm", "opus", 50_000, false);
        let c139 = itag_cand(139, "audio/mp4", "mp4a.40.5", 48_000, false);

        assert_eq!(
            select_stream(
                &[c139.clone(), c140.clone(), c251.clone(), c141.clone(), c774],
                false
            )
            .unwrap()
            .itag,
            Some(774)
        );
        assert_eq!(
            select_stream(&[c251.clone(), c140.clone(), c141], false)
                .unwrap()
                .itag,
            Some(141)
        );
        assert_eq!(
            select_stream(&[c249.clone(), c140.clone(), c251], false)
                .unwrap()
                .itag,
            Some(251)
        );
        assert_eq!(
            select_stream(&[c139, c249, c250.clone(), c140], false)
                .unwrap()
                .itag,
            Some(140)
        );
        assert_eq!(select_stream(&[c250], false).unwrap().itag, Some(250));
    }

    #[test]
    fn audio_selection_keeps_hls_audio_when_direct_video_only_is_present() {
        let video_only = StreamCandidate {
            itag: 137,
            url: "https://direct-video".into(),
            mime_type: "video/mp4".into(),
            codec: "avc1.640028".into(),
            bitrate: 3_000_000,
            content_length: None,
            has_audio: false,
            has_video: true,
            height: Some(1080),
            width: Some(1920),
            fps: Some(30),
            is_hls: false,
            sample_rate: None,
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        };
        let hls_audio = StreamCandidate {
            itag: 140,
            url: "https://hls-audio".into(),
            mime_type: "audio/mp4".into(),
            codec: "mp4a.40.2".into(),
            bitrate: 128_000,
            content_length: None,
            has_audio: true,
            has_video: false,
            height: None,
            width: None,
            fps: None,
            is_hls: true,
            sample_rate: Some(44_100),
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        };
        let picked = select_stream(&[video_only, hls_audio], false).expect("hls audio fallback");
        assert_eq!(picked.url, "https://hls-audio");
    }

    #[test]
    fn candidates_extract_user_agent_from_player_and_ytdlp() {
        let player_cands = candidates_from_player_with_ua(&player_fixture(), Some(IOS_UA));
        assert!(!player_cands.is_empty());
        assert!(
            player_cands
                .iter()
                .all(|c| c.user_agent.as_deref() == Some(IOS_UA))
        );

        let yt_root = json!({
            "http_headers": { "User-Agent": "RootUA/1.0" },
            "formats": [
                {
                    "format_id": "137",
                    "url": "https://yt-video",
                    "ext": "mp4",
                    "vcodec": "avc1.640028",
                    "acodec": "none",
                    "height": 1080
                },
                {
                    "format_id": "140",
                    "url": "https://yt-audio",
                    "ext": "m4a",
                    "vcodec": "none",
                    "acodec": "mp4a.40.2",
                    "http_headers": { "User-Agent": "FormatUA/2.0" }
                }
            ]
        });
        let yt_cands = candidates_from_ytdlp(&yt_root);
        let c137 = yt_cands.iter().find(|c| c.itag == 137).unwrap();
        let c140 = yt_cands.iter().find(|c| c.itag == 140).unwrap();
        assert_eq!(c137.user_agent.as_deref(), Some("RootUA/1.0"));
        assert_eq!(c140.user_agent.as_deref(), Some("FormatUA/2.0"));
    }

    #[tokio::test]
    async fn probe_stream_reachable_forwards_user_agent_and_rejects_403() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let resp = if req.contains("user-agent: custom-client-ua/9.0") {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/10\r\nConnection: close\r\n\r\na"
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let resolver = StreamResolver::new(ResolverConfig::default());
        let make_cand = |ua: Option<&str>| StreamCandidate {
            itag: 137,
            url: format!("http://127.0.0.1:{port}/videoplayback"),
            mime_type: "video/mp4".into(),
            codec: "avc1.640028".into(),
            bitrate: 2_000_000,
            content_length: Some(10),
            has_audio: false,
            has_video: true,
            height: Some(1080),
            width: Some(1920),
            fps: Some(30),
            is_hls: false,
            sample_rate: None,
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: ua.map(str::to_string),
        };

        assert!(
            !resolver
                .probe_stream_reachable(&[make_cand(Some("WrongUA/1.0"))])
                .await
                .unwrap()
        );
        assert!(
            resolver
                .probe_stream_reachable(&[make_cand(Some("custom-client-ua/9.0"))])
                .await
                .unwrap()
        );
        let _ = server.await;
        // Now nobody listens there: no answer is not a refusal.
        let silent = resolver.probe_stream_reachable(&[make_cand(None)]).await;
        assert!(silent.unwrap_err().is_unreachable());
    }

    #[tokio::test]
    async fn probe_stream_reachable_rejects_partial_prefix_403_at_tail() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let server = tokio::spawn(async move {
            let mut ranges = Vec::new();
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                ranges.push(req.clone());
                let resp = if req.contains("range: bytes=5270356-5270356") {
                    if req.contains("/ok") {
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 5270356-5270356/5270357\r\nConnection: close\r\n\r\nz"
                    } else {
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    }
                } else {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/5270357\r\nConnection: close\r\n\r\na"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
            ranges
        });

        let resolver = StreamResolver::new(ResolverConfig {
            loopback_only: true,
            ..ResolverConfig::default()
        });
        let mk_audio = |path: &str| StreamCandidate {
            itag: 251,
            url: format!("http://127.0.0.1:{port}/{path}"),
            mime_type: "audio/webm".into(),
            codec: "opus".into(),
            bitrate: 133_000,
            content_length: Some(5_270_357),
            has_audio: true,
            has_video: false,
            height: None,
            width: None,
            fps: None,
            is_hls: false,
            sample_rate: Some(48_000),
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        };

        assert!(
            !resolver
                .probe_stream_reachable(&[mk_audio("prefix-only")])
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(
            resolver
                .probe_stream_reachable(&[mk_audio("ok")])
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        let ranges = server.await.expect("server");
        assert!(
            ranges
                .iter()
                .all(|r| r.contains("range: bytes=5270356-5270356"))
        );
    }

    #[tokio::test]
    async fn probe_url_reachable_falls_back_on_416_and_keeps_0_0_for_small_or_unknown_length() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let resp = if req.contains("range: bytes=5999999-5999999") {
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */5270357\r\nConnection: close\r\n\r\n"
                } else if req.contains("range: bytes=5270356-5270356") {
                    if req.contains("/tail-403") {
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 5270356-5270356/5270357\r\nConnection: close\r\n\r\nz"
                    }
                } else if req.contains("/small") {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/65536\r\nConnection: close\r\n\r\na"
                } else {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/5270357\r\nConnection: close\r\n\r\na"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let resolver = StreamResolver::new(ResolverConfig {
            loopback_only: true,
            ..ResolverConfig::default()
        });

        assert!(
            resolver
                .probe_url_reachable(
                    &format!("http://127.0.0.1:{port}/small"),
                    None,
                    Some(65_536)
                )
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        assert!(
            !resolver
                .probe_url_reachable(&format!("http://127.0.0.1:{port}/tail-403"), None, None)
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        assert!(
            resolver
                .probe_url_reachable(
                    &format!("http://127.0.0.1:{port}/overestimated"),
                    None,
                    Some(6_000_000),
                )
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 6);

        server.await.expect("server");
    }

    #[tokio::test]
    async fn probe_url_reachable_rejects_416_when_fallback_repeats_total_or_omits_length() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let resp = if req.contains("range: bytes=5270356-5270356") {
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */5270357\r\nConnection: close\r\n\r\n"
                } else if req.contains("/same-total") {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/5270357\r\nConnection: close\r\n\r\na"
                } else {
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/*\r\nConnection: close\r\n\r\na"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let resolver = StreamResolver::new(ResolverConfig {
            loopback_only: true,
            ..ResolverConfig::default()
        });

        assert!(
            !resolver
                .probe_url_reachable(
                    &format!("http://127.0.0.1:{port}/same-total"),
                    None,
                    Some(5_270_357),
                )
                .await
                .unwrap()
        );
        assert!(
            !resolver
                .probe_url_reachable(
                    &format!("http://127.0.0.1:{port}/unknown-total"),
                    None,
                    Some(5_270_357),
                )
                .await
                .unwrap()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 4);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn probe_stream_reachable_prefers_audio_candidate() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let resp = if req.contains("/video") {
                "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/10\r\nConnection: close\r\n\r\na"
            } else {
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        });

        let resolver = StreamResolver::new(ResolverConfig::default());
        let video = StreamCandidate {
            itag: 137,
            url: format!("http://127.0.0.1:{port}/video"),
            mime_type: "video/mp4".into(),
            codec: "avc1.640028".into(),
            bitrate: 2_000_000,
            content_length: Some(10),
            has_audio: false,
            has_video: true,
            height: Some(1080),
            width: Some(1920),
            fps: Some(30),
            is_hls: false,
            sample_rate: None,
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        };
        let audio = StreamCandidate {
            itag: 251,
            url: format!("http://127.0.0.1:{port}/audio"),
            mime_type: "audio/webm".into(),
            codec: "opus".into(),
            bitrate: 133_000,
            content_length: Some(10),
            has_audio: true,
            has_video: false,
            height: None,
            width: None,
            fps: None,
            is_hls: false,
            sample_rate: Some(48_000),
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: None,
        };

        assert!(
            !resolver
                .probe_stream_reachable(&[video, audio])
                .await
                .unwrap()
        );
        let _ = server.await;
    }

    #[tokio::test]
    async fn player_and_invidious_reject_oversized_json_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().unwrap().port();
        let oversized_len = crate::util::MAX_INNERTUBE_RESPONSE_BYTES + 1;
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n{{}}"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let resolver = StreamResolver::new(ResolverConfig {
            invidious_url: Some(format!("http://127.0.0.1:{port}")),
            ..Default::default()
        });

        let endpoint: &'static str =
            Box::leak(format!("http://127.0.0.1:{port}/youtubei/v1/player").into_boxed_str());
        let spec = PlayerClientSpec {
            client_name: "1",
            client: "WEB",
            version: "2.0",
            ua: IOS_UA,
            needs_visitor_data: false,
            allow_auth: false,
            endpoint,
            auth_origin: "https://www.youtube.com",
            extra: || json!({}),
        };

        let player_err = resolver
            .try_innertube_client("dQw4w9WgXcQ", &spec, None, None)
            .await
            .unwrap_err();
        assert!(matches!(player_err, InnerTubeError::Io(_)));

        let invidious_err = resolver
            .resolve_invidious_candidates("dQw4w9WgXcQ")
            .await
            .unwrap_err();
        assert!(matches!(invidious_err, InnerTubeError::Io(_)));

        let _ = server.await;
    }

    #[test]
    fn audio_selection_prefers_original_over_higher_bitrate_dubbed() {
        let player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 251,
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 256_000,
                        "audioSampleRate": "48000",
                        "audioTrack": { "displayName": "Spanish (auto-dubbed)", "id": "es.3", "audioIsDefault": false },
                        "url": "https://dubbed-high-bitrate-opus"
                    },
                    {
                        "itag": 140,
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 128_000,
                        "audioSampleRate": "44100",
                        "audioTrack": { "displayName": "Japanese original", "id": "ja.4", "audioIsDefault": true },
                        "url": "https://original-aac"
                    },
                    {
                        "itag": 251,
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 220_000,
                        "audioSampleRate": "48000",
                        "audioTrack": { "displayName": "English descriptive", "id": "en.2", "audioIsDefault": false },
                        "url": "https://descriptive-opus"
                    }
                ]
            }
        });
        let cands = candidates_from_player(&player);
        let picked = select_stream(&cands, false).expect("original audio");
        assert_eq!(picked.url, "https://original-aac");
    }

    #[test]
    fn audio_selection_orders_original_default_unspecified_dubbed_descriptive() {
        let mk = |url: &str, kind: AudioTrackKind| StreamCandidate {
            itag: 251,
            url: url.into(),
            mime_type: "audio/webm".into(),
            codec: "opus".into(),
            bitrate: 128_000,
            content_length: None,
            has_audio: true,
            has_video: false,
            height: None,
            width: None,
            fps: None,
            is_hls: false,
            sample_rate: Some(48_000),
            loudness_lkfs: None,
            audio_track_kind: kind,
            user_agent: None,
        };
        let desc = mk("https://desc", AudioTrackKind::Descriptive);
        let dub = mk("https://dub", AudioTrackKind::Dubbed);
        let unspec = mk("https://unspec", AudioTrackKind::Unspecified);
        let def = mk("https://def", AudioTrackKind::Default);
        let orig = mk("https://orig", AudioTrackKind::Original);

        assert_eq!(
            select_stream(&[desc.clone(), dub.clone()], false)
                .unwrap()
                .url,
            "https://dub"
        );
        assert_eq!(
            select_stream(&[dub.clone(), unspec.clone()], false)
                .unwrap()
                .url,
            "https://unspec"
        );
        assert_eq!(
            select_stream(&[unspec, def.clone()], false).unwrap().url,
            "https://def"
        );
        assert_eq!(
            select_stream(&[def, orig], false).unwrap().url,
            "https://orig"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_reparse_point_directory_attrs_are_rejected() {
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        assert!(is_safe_windows_dir_attrs(
            FILE_ATTRIBUTE_DIRECTORY,
            false,
            true
        ));
        assert!(!is_safe_windows_dir_attrs(
            FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT,
            false,
            true
        ));
    }

    #[test]
    fn select_direct_probe_candidate_preserves_audio_and_video_priority_without_cloning() {
        let mk = |itag: u32,
                  url: &str,
                  mime: &str,
                  codec: &str,
                  bitrate: u64,
                  has_audio: bool,
                  has_video: bool,
                  height: Option<u64>,
                  is_hls: bool| StreamCandidate {
            itag,
            url: url.into(),
            mime_type: mime.into(),
            codec: codec.into(),
            bitrate,
            content_length: Some(1234),
            has_audio,
            has_video,
            height,
            width: None,
            fps: Some(30),
            is_hls,
            sample_rate: Some(48_000),
            loudness_lkfs: None,
            audio_track_kind: AudioTrackKind::Unspecified,
            user_agent: Some("ProbeUA/1.0".into()),
        };

        let hls_flac = mk(
            999,
            "https://hls/manifest.m3u8",
            "audio/flac",
            "flac",
            900_000,
            true,
            false,
            None,
            true,
        );
        let non_http = mk(
            251,
            "rtmp://direct/opus",
            "audio/webm",
            "opus",
            160_000,
            true,
            false,
            None,
            false,
        );
        assert!(select_direct_probe_candidate(&[hls_flac.clone(), non_http.clone()]).is_none());

        let audio_140 = mk(
            140,
            "https://direct/140",
            "audio/mp4",
            "mp4a.40.2",
            128_000,
            true,
            false,
            None,
            false,
        );
        let audio_251_first = mk(
            251,
            "https://direct/251-first",
            "audio/webm",
            "opus",
            140_000,
            true,
            false,
            None,
            false,
        );
        let audio_251_tie = mk(
            251,
            "https://direct/251-tie",
            "audio/webm",
            "opus",
            140_000,
            true,
            false,
            None,
            false,
        );
        let muxed_high = mk(
            22,
            "https://direct/muxed",
            "video/mp4",
            "avc1.64001F",
            2_500_000,
            true,
            true,
            Some(720),
            false,
        );

        let direct_audio_candidates = [
            hls_flac.clone(),
            non_http,
            muxed_high.clone(),
            audio_140,
            audio_251_first,
            audio_251_tie,
        ];
        let picked = select_direct_probe_candidate(&direct_audio_candidates).expect("direct audio");
        assert_eq!(picked.url, "https://direct/251-first");

        // When no audio-only stream exists, muxed audio+video still counts as direct audio before video-only.
        let vid_1080 = mk(
            137,
            "https://direct/1080-h264",
            "video/mp4",
            "avc1.640028",
            4_000_000,
            false,
            true,
            Some(1080),
            false,
        );
        assert_eq!(
            select_direct_probe_candidate(&[vid_1080.clone(), muxed_high])
                .unwrap()
                .url,
            "https://direct/muxed"
        );

        // Video-only fallback caps at <= 1080p and prefers H.264 over VP9 at equal height.
        let vid_1080_vp9 = mk(
            248,
            "https://direct/1080-vp9",
            "video/webm",
            "vp9",
            5_000_000,
            false,
            true,
            Some(1080),
            false,
        );
        let vid_2160 = mk(
            313,
            "https://direct/2160-vp9",
            "video/webm",
            "vp9",
            18_000_000,
            false,
            true,
            Some(2160),
            false,
        );
        let vid_1440 = mk(
            271,
            "https://direct/1440-vp9",
            "video/webm",
            "vp9",
            9_000_000,
            false,
            true,
            Some(1440),
            false,
        );
        assert_eq!(
            select_direct_probe_candidate(&[vid_2160.clone(), vid_1080_vp9, vid_1080])
                .unwrap()
                .url,
            "https://direct/1080-h264"
        );

        // If every direct video exceeds 1080p, matches select_video_with_max_height by picking lowest height.
        assert_eq!(
            select_direct_probe_candidate(&[hls_flac, vid_2160, vid_1440])
                .unwrap()
                .url,
            "https://direct/1440-vp9"
        );
    }
}
