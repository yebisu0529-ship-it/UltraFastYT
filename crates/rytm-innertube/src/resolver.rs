//! Multi-tier stream resolver.
//!
//! Tier 1 — InnerTube `/youtubei/v1/player` with `VISIONOS` / `IOS` /
//! `ANDROID_VR` client payloads, extracting direct (non-ciphered) URLs from
//! `streamingData.{formats,adaptiveFormats}`.
//! Tier 2 — automatic `yt-dlp -J` metadata fallback, discovered from the
//! configured path, `PATH`, or the agent-reach venv.
//! Tier 3 — optional Invidious REST API (`/api/v1/videos/:id`).
//!
//! Results are memoised in an in-memory TTL cache.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::{SharedAuth, YouTubeAuthSession};
use crate::error::{InnerTubeError, Result};
use crate::util::{split_mime, value_u64, walk};

const YT_PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
/// Auth origin for the InnerTube player tier (`WEB` axis).
const YT_WEB_ORIGIN: &str = "https://www.youtube.com";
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedStream {
    pub url: String,
    pub mime_type: String,
    pub content_length: Option<u64>,
    pub bitrate: u64,
    pub codec: String,
    pub is_video: bool,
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
}

#[derive(Debug, Clone)]
struct CacheEntry {
    stream: ResolvedStream,
    expires_at: Instant,
}

/// 3-tier stream resolver with an in-memory TTL cache.
pub struct StreamResolver {
    http: reqwest::Client,
    config: ResolverConfig,
    cache: RwLock<HashMap<String, CacheEntry>>,
    ytdlp_exe: RwLock<Option<PathBuf>>,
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
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            config,
            cache: RwLock::new(HashMap::new()),
            ytdlp_exe: RwLock::new(None),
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
        }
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

    /// The active resolver configuration.
    pub fn config(&self) -> &ResolverConfig {
        &self.config
    }

    /// Number of cached entries.
    pub fn cache_len(&self) -> usize {
        self.cache.read().len()
    }

    /// Drop every cached stream.
    pub fn clear_cache(&self) {
        self.cache.write().clear();
    }

    fn ttl(&self) -> Duration {
        self.config.cache_ttl.unwrap_or(DEFAULT_TTL)
    }

    fn cache_key(video_id: &str, want_video: bool) -> String {
        format!("{}:{video_id}", if want_video { "v" } else { "a" })
    }

    fn cache_get(&self, key: &str) -> Option<ResolvedStream> {
        let guard = self.cache.read();
        guard
            .get(key)
            .filter(|e| e.expires_at > Instant::now())
            .map(|e| e.stream.clone())
    }

    fn cache_store(&self, key: String, stream: ResolvedStream) {
        let mut guard = self.cache.write();
        guard.insert(
            key,
            CacheEntry {
                stream,
                expires_at: Instant::now() + self.ttl(),
            },
        );
        if guard.len() > CACHE_MAX_ENTRIES {
            guard.retain(|_, e| e.expires_at > Instant::now());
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

        let first_err = match self.resolve_innertube(id, want_video).await {
            Ok(stream) => {
                self.cache_store(key, stream.clone());
                return Ok(stream);
            }
            Err(e) => {
                tracing::warn!(tier = 1, video_id = id, error = %e, "innertube player tier failed");
                e
            }
        };
        match self.resolve_ytdlp(id, want_video).await {
            Ok(stream) => {
                self.cache_store(key, stream.clone());
                return Ok(stream);
            }
            Err(e) => {
                tracing::warn!(tier = 2, video_id = id, error = %e, "yt-dlp tier failed");
            }
        }
        match self.resolve_invidious(id, want_video).await {
            Ok(stream) => {
                self.cache_store(key, stream.clone());
                return Ok(stream);
            }
            Err(e) => {
                tracing::warn!(tier = 3, video_id = id, error = %e, "invidious tier failed");
            }
        }
        Err(first_err)
    }

    // -----------------------------------------------------------------------
    // Tier 1 — InnerTube player
    // -----------------------------------------------------------------------

    async fn resolve_innertube(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
        let auth = self.auth_snapshot();
        let mut last_err: Option<InnerTubeError> = None;
        for spec in PLAYER_CLIENTS {
            let body = json!({
                "videoId": video_id,
                "contentCheckOk": true,
                "racyCheckOk": true,
                "context": { "client": player_client_context(spec) },
            });
            let mut headers = HeaderMap::new();
            let _ = headers.insert(reqwest::header::USER_AGENT, HeaderValue::from_static(spec.ua));
            let _ = headers.insert(
                "X-YouTube-Client-Name",
                HeaderValue::from_static(spec.client_name),
            );
            let _ = headers.insert(
                "X-YouTube-Client-Version",
                HeaderValue::from_static(spec.version),
            );
            // Signed-in: stamp Cookie / SAPISIDHASH auth for www.youtube.com.
            if let Some(session) = &auth {
                session.apply_auth_headers(&mut headers, YT_WEB_ORIGIN);
            }
            let resp = self
                .http
                .post(YT_PLAYER_URL)
                .headers(headers)
                .json(&body)
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(InnerTubeError::Network(e));
                    continue;
                }
            };
            if !resp.status().is_success() {
                last_err = Some(InnerTubeError::HttpStatus(resp.status().as_u16()));
                continue;
            }
            let root: Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    last_err = Some(InnerTubeError::Network(e));
                    continue;
                }
            };
            let status = walk(&root, &["playabilityStatus", "status"])
                .and_then(Value::as_str)
                .unwrap_or("");
            if status != "OK" {
                tracing::debug!(client = spec.client, status, video_id, "player not playable");
                continue;
            }
            let candidates = candidates_from_player(&root);
            if let Some(stream) = select_stream(&candidates, want_video) {
                return Ok(stream);
            }
            last_err = Some(InnerTubeError::NoStream(video_id.to_string()));
        }
        Err(last_err.unwrap_or_else(|| InnerTubeError::NoStream(video_id.to_string())))
    }

    // -----------------------------------------------------------------------
    // Tier 2 — yt-dlp
    // -----------------------------------------------------------------------

    async fn resolve_ytdlp(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
        let exe = self.discover_ytdlp().await?;
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let fmt_spec = if want_video {
            "best/bestvideo+bestaudio/best"
        } else {
            "bestaudio/best"
        };

        // Signed-in without an explicit cookie jar: serialise the live
        // session into a unique temp Netscape file for this one invocation,
        // deleted again when this function returns (RAII drop).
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
            .and_then(TempCookieJar::write);

        let mut raw = std::process::Command::new(&exe);
        raw.arg("-J")
            .arg("--no-warnings")
            .arg("-f")
            .arg(fmt_spec)
            .arg(&watch_url);
        let cookie_arg = temp_jar
            .as_ref()
            .map(|jar| jar.path.to_string_lossy().into_owned())
            .or_else(|| explicit_cookies.map(String::from));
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
        let root: Value = serde_json::from_str(stdout.trim())?;
        parse_ytdlp_output(&root, want_video)
            .ok_or_else(|| InnerTubeError::NoStream(video_id.to_string()))
    }

    /// Discover yt-dlp: configured path → `PATH` → agent-reach venv.
    async fn discover_ytdlp(&self) -> Result<PathBuf> {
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
        #[cfg(not(windows))]
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(home).join(".agent-reach-venv/bin/yt-dlp"));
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
            "checked configured path, PATH and ~/.agent-reach-venv".into(),
        ))
    }

    // -----------------------------------------------------------------------
    // Tier 3 — Invidious
    // -----------------------------------------------------------------------

    async fn resolve_invidious(&self, video_id: &str, want_video: bool) -> Result<ResolvedStream> {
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
        let root: Value = resp.json().await?;
        select_stream(&candidates_from_invidious(&root), want_video)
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
    /// Serialise `session` into a unique temp file; `None` on write failure.
    fn write(session: &YouTubeAuthSession) -> Option<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rytm-cookies-{}-{}-{}.txt",
            std::process::id(),
            nanos,
            seq
        ));
        std::fs::write(&path, session.to_netscape_cookies()).ok()?;
        Some(Self { path })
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
    /// Extra `context.client` fields for this device family.
    extra: fn() -> Value,
}

const IOS_UA: &str = "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X)";

fn visionos_extra() -> Value {
    json!({
        "deviceMake": "Apple",
        "deviceModel": "VisionPro",
        "osName": "visionOS",
        "osVersion": "1.2.0",
        "platform": "VISIONOS",
    })
}

fn ios_extra() -> Value {
    json!({
        "deviceMake": "Apple",
        "deviceModel": "iPhone16,2",
        "osName": "iOS",
        "osVersion": "18.3.2.22D82",
        "platform": "IOS",
    })
}

fn android_vr_extra() -> Value {
    json!({
        "deviceMake": "Oculus",
        "deviceModel": "Quest 3",
        "osName": "Android",
        "osVersion": "12L",
        "androidSdkVersion": 32,
    })
}

const PLAYER_CLIENTS: &[PlayerClientSpec] = &[
    PlayerClientSpec {
        client_name: "27",
        client: "VISIONOS",
        version: "1.2",
        ua: IOS_UA,
        extra: visionos_extra,
    },
    PlayerClientSpec {
        client_name: "5",
        client: "IOS",
        version: "20.10.4",
        ua: IOS_UA,
        extra: ios_extra,
    },
    PlayerClientSpec {
        client_name: "28",
        client: "ANDROID_VR",
        version: "1.61.48",
        ua: "com.google.android.apps.youtube.vr.oculus/1.61.48 (Quest 3)",
        extra: android_vr_extra,
    },
];

fn player_client_context(spec: &PlayerClientSpec) -> Value {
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
    client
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

/// One playable-format candidate extracted from any tier's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamCandidate {
    pub url: String,
    pub mime_type: String,
    pub codec: String,
    pub bitrate: u64,
    pub content_length: Option<u64>,
    pub has_audio: bool,
    pub has_video: bool,
    pub height: Option<u64>,
    pub is_hls: bool,
}

/// Extract direct-URL candidates from an InnerTube `/player` response.
///
/// Ciphered formats (`signatureCipher` / `cipher` / `s`) are skipped: tier 1
/// only returns URLs that play without client-side deobfuscation.
pub(crate) fn candidates_from_player(root: &Value) -> Vec<StreamCandidate> {
    let mut out = Vec::new();
    for key in ["formats", "adaptiveFormats"] {
        let Some(arr) = walk(root, &["streamingData", key]).and_then(Value::as_array) else {
            continue;
        };
        for f in arr {
            if f.get("signatureCipher").is_some() || f.get("cipher").is_some() || f.get("s").is_some()
            {
                continue;
            }
            let Some(url) = f.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
                continue;
            };
            let (mime, codec) = split_mime(f.get("mimeType").and_then(Value::as_str).unwrap_or(""));
            if mime.is_empty() {
                continue;
            }
            let is_audio_mime = mime.starts_with("audio/");
            let is_video_mime = mime.starts_with("video/");
            out.push(StreamCandidate {
                url: url.to_string(),
                mime_type: mime,
                codec,
                bitrate: f.get("bitrate").and_then(value_u64).unwrap_or(0),
                content_length: f.get("contentLength").and_then(value_u64),
                has_audio: is_audio_mime
                    || (is_video_mime && f.get("audioChannels").is_some()),
                has_video: is_video_mime,
                height: f.get("height").and_then(value_u64),
                is_hls: false,
            });
        }
    }
    out
}

/// Extract candidates from a yt-dlp `-J` JSON dump (formats + top-level +
/// `requested_formats` for merged selections).
pub(crate) fn candidates_from_ytdlp(root: &Value) -> Vec<StreamCandidate> {
    let mut out = Vec::new();
    if let Some(c) = ytdlp_format_candidate(root) {
        out.push(c);
    }
    for key in ["requested_formats", "formats"] {
        if let Some(arr) = root.get(key).and_then(Value::as_array) {
            for f in arr {
                if let Some(c) = ytdlp_format_candidate(f) {
                    out.push(c);
                }
            }
        }
    }
    out
}

fn ytdlp_format_candidate(f: &Value) -> Option<StreamCandidate> {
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
    Some(StreamCandidate {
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
        is_hls: protocol.contains("m3u8") || protocol.contains("dash"),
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
            let Some(url) = f.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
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
                url: url.to_string(),
                mime_type: mime,
                codec,
                bitrate: f.get("bitrate").and_then(value_u64).unwrap_or(0),
                content_length: f.get("clen").and_then(value_u64),
                has_audio: is_audio || (progressive && is_video),
                has_video: is_video,
                height: f
                    .get("resolution")
                    .and_then(Value::as_str)
                    .and_then(resolution_height),
                is_hls: false,
            });
        }
    }
    out
}

fn resolution_height(s: &str) -> Option<u64> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Apply the selection policy shared by all three tiers.
///
/// Audio: highest-bitrate audio-only, falling back to any audio-bearing
/// format. Video: highest-bitrate muxed (video+audio) format, falling back to
/// the tallest video-only stream.
pub(crate) fn select_stream(candidates: &[StreamCandidate], want_video: bool) -> Option<ResolvedStream> {
    let mut pool: Vec<&StreamCandidate> = candidates
        .iter()
        .filter(|c| !c.url.is_empty() && !c.is_hls)
        .collect();
    if want_video {
        pool.retain(|c| c.has_video);
        let mut combined: Vec<&StreamCandidate> = pool.iter().copied().filter(|c| c.has_audio).collect();
        combined.sort_by_key(|c| std::cmp::Reverse(c.bitrate));
        if let Some(best) = combined.first() {
            return Some(to_resolved(best, true));
        }
        pool.sort_by_key(|c| (c.height.unwrap_or(0), c.bitrate));
        pool.last().map(|c| to_resolved(c, true))
    } else {
        let mut audio_only: Vec<&StreamCandidate> =
            pool.iter().copied().filter(|c| c.has_audio && !c.has_video).collect();
        audio_only.sort_by_key(|c| std::cmp::Reverse(c.bitrate));
        if let Some(best) = audio_only.first() {
            return Some(to_resolved(best, false));
        }
        let mut any_audio: Vec<&StreamCandidate> = pool.iter().copied().filter(|c| c.has_audio).collect();
        any_audio.sort_by_key(|c| std::cmp::Reverse(c.bitrate));
        any_audio.first().map(|c| to_resolved(c, false))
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
    }
}

/// Parse a yt-dlp JSON dump and select a stream.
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
        }
    }

    fn player_fixture() -> Value {
        json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "formats": [
                    { "itag": 18, "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                      "bitrate": 500_000, "url": "https://muxed-360p", "audioChannels": 2, "height": 360 }
                ],
                "adaptiveFormats": [
                    { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                      "bitrate": 130_000, "url": "https://audio-medium", "contentLength": "3400000" },
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"",
                      "bitrate": 160_000, "url": "https://audio-high" },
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
    fn player_audio_prefers_highest_bitrate_audio_only() {
        let cands = candidates_from_player(&player_fixture());
        let audio = select_stream(&cands, false).expect("audio candidate");
        assert_eq!(audio.url, "https://audio-high");
        assert_eq!(audio.mime_type, "audio/webm");
        assert_eq!(audio.codec, "opus");
        assert_eq!(audio.bitrate, 160_000);
        assert_eq!(audio.content_length, None);
        assert!(!audio.is_video);

        let video = select_stream(&cands, true).expect("video candidate");
        assert_eq!(video.url, "https://muxed-720");
        assert!(video.is_video);
        assert!(video.codec.contains("mp4a"));
        assert!(!video.url.contains("signature"));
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
            url: "https://v".into(),
            mime_type: "video/mp4".into(),
            codec: "avc1".into(),
            bitrate: 1_000,
            content_length: None,
            has_audio: false,
            has_video: true,
            height: Some(720),
            is_hls: false,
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
        resolver.cache_store("k".to_string(), sample());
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
        resolver.cache_store("a:abc".into(), sample());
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
        resolver.cache_store("a:abc".into(), sample());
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
        let jar = TempCookieJar::write(&auth_session()).expect("jar written");
        assert!(jar.path.exists());
        let text = std::fs::read_to_string(&jar.path).expect("readable");
        assert!(text.starts_with("# Netscape HTTP Cookie File"));
        assert!(text.contains("SAPISID\tresolver-sapisid"));
        let path = jar.path.clone();
        drop(jar);
        assert!(!path.exists(), "RAII drop removed the temp jar");
    }

    #[test]
    fn temp_jar_names_are_unique_per_call() {
        let a = TempCookieJar::write(&auth_session()).expect("jar a");
        let b = TempCookieJar::write(&auth_session()).expect("jar b");
        assert_ne!(a.path, b.path);
        assert!(a.path.exists());
        assert!(b.path.exists());
    }
}
