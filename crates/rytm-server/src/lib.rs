//! `rytm-server` — the local loopback HTTP + WebSocket server for RustYouTubeMusic (`rytm`).
//!
//! It exposes the REST/WS contract documented in `docs/API_CONTRACT.md` on top of a pluggable
//! [`RytmBackend`]. During Wave 1 the backend is the in-memory [`MockBackend`]; in Wave 2 the
//! desktop integrator (`neon-desktop-integrator`) wires `rytm_innertube`, `rytm_audio`,
//! `rytm_db` and `rytm_services` behind the same trait without touching this crate.
//!
//! ```ignore
//! let state = ServerState::new(Arc::new(real_backend), session_token);
//! let (port, task) = start_server(Arc::new(state), 0).await?;
//! ```

pub mod auth;
pub mod backend;
pub mod mock;
pub mod proxy;
pub mod routes;
pub mod ws;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::header;
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use tokio::task::JoinHandle;

pub use backend::{
    AudioOutputState, BackendError, BackendResult, BoxedFut, EnqueueRequest, ExportFormat,
    PlayRequest, RytmBackend, SignInResponse, SpectrumFrame, StreamResolution, SyncPositionRequest,
};
pub use mock::MockBackend;
pub use ws::{WsBroadcaster, SPECTRUM_INTERVAL};

/// Factory for static UI assets. Given a path such as `"index.html"` or `"js/api.js"` it
/// returns the asset bytes plus a full `Content-Type` value, or `None` when unknown.
pub type StaticAssetFn = Arc<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

/// A [`StaticAssetFn`] that serves nothing (placeholder until the UI shell is embedded).
pub fn noop_assets() -> StaticAssetFn {
    Arc::new(|_| None)
}

/// Maximum number of entries kept in the [`VideoPrimerCache`].
pub const VIDEO_PRIMER_CAPACITY: usize = 8;
/// Hard byte ceiling for a single primed video prefix (512 KiB).
pub const VIDEO_PRIMER_MAX_ENTRY_BYTES: usize = 512 * 1024;
/// How long a primed prefix stays valid before it must be primed again.
pub const VIDEO_PRIMER_TTL: Duration = Duration::from_secs(120);

/// One prefetched prefix of a video stream: the initial bytes of the stream,
/// starting at byte 0, kept in RAM so a following hover/prefetch stream
/// request starts without an upstream wait.
#[derive(Debug, Clone)]
pub struct VideoPrimerEntry {
    /// Video the prefix belongs to.
    pub video_id: String,
    /// `itag` the prefix was primed for (`None` = backend-default format).
    pub itag: Option<u32>,
    /// `max_height` constraint the prefix was primed under.
    pub max_height: Option<u32>,
    /// The prefix bytes themselves (stream offsets `0..bytes.len()`).
    pub bytes: Bytes,
    /// Full `Content-Type` value (MIME plus `codecs=` when known).
    pub mime_type: String,
    /// Total stream length advertised by upstream `Content-Range`, if known.
    pub total_length: Option<u64>,
    /// When the prefix was stored; the basis for [`VIDEO_PRIMER_TTL`].
    pub created_at: Instant,
}

impl VideoPrimerEntry {
    /// Whether this entry describes the exact stream variant requested.
    fn matches(&self, video_id: &str, itag: Option<u32>, max_height: Option<u32>) -> bool {
        self.video_id == video_id && self.itag == itag && self.max_height == max_height
    }

    /// Whether the entry has outlived [`VIDEO_PRIMER_TTL`].
    fn is_expired(&self, now: Instant) -> bool {
        now.duration_since(self.created_at) >= VIDEO_PRIMER_TTL
    }
}

/// Bounded in-memory cache of video stream prefixes (the "video primer"
/// accelerator): at most [`VIDEO_PRIMER_CAPACITY`] entries of at most
/// [`VIDEO_PRIMER_MAX_ENTRY_BYTES`] each, each expiring after
/// [`VIDEO_PRIMER_TTL`]. Entries are keyed by `(video_id, itag, max_height)`.
/// Plain state, held behind a [`parking_lot::Mutex`] on [`ServerState`].
pub struct VideoPrimerCache {
    entries: Vec<VideoPrimerEntry>,
}

impl VideoPrimerCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Number of entries currently stored (expired entries are purged by the
    /// next [`VideoPrimerCache::get`] or [`VideoPrimerCache::insert`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no entries are stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Look up a fresh entry for the exact `(video_id, itag, max_height)`
    /// variant, returning a cheap clone of it (`Bytes` is refcounted).
    /// Expired entries are purged first; an expired match yields `None`.
    pub fn get(
        &mut self,
        video_id: &str,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> Option<VideoPrimerEntry> {
        self.purge_expired();
        self.entries
            .iter()
            .find(|entry| entry.matches(video_id, itag, max_height))
            .cloned()
    }

    /// Store an entry, replacing any existing entry for the same variant.
    /// Oversized prefixes are clamped to [`VIDEO_PRIMER_MAX_ENTRY_BYTES`],
    /// empty prefixes are dropped, expired entries are purged, and the cache
    /// is trimmed back down to [`VIDEO_PRIMER_CAPACITY`] by evicting the
    /// oldest entries.
    pub fn insert(&mut self, mut entry: VideoPrimerEntry) {
        if entry.bytes.is_empty() {
            return;
        }
        if entry.bytes.len() > VIDEO_PRIMER_MAX_ENTRY_BYTES {
            entry.bytes = Bytes::copy_from_slice(&entry.bytes[..VIDEO_PRIMER_MAX_ENTRY_BYTES]);
        }
        self.purge_expired();
        self.entries
            .retain(|existing| !existing.matches(&entry.video_id, entry.itag, entry.max_height));
        self.entries.push(entry);
        while self.entries.len() > VIDEO_PRIMER_CAPACITY {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(index, _)| index)
                .expect("non-empty entries have a minimum");
            self.entries.remove(oldest);
        }
    }

    /// Drop entries whose TTL has expired.
    fn purge_expired(&mut self) {
        let now = Instant::now();
        self.entries.retain(|entry| !entry.is_expired(now));
    }
}

impl Default for VideoPrimerCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Extracts the total length from a `Content-Range` value such as
/// `bytes 0-524287/10485760`; `*` or a malformed value yields `None`.
fn parse_content_range_total(content_range: &str) -> Option<u64> {
    content_range
        .rsplit('/')
        .next()?
        .trim()
        .parse::<u64>()
        .ok()
}

/// Errors produced by [`start_server`].
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// The TCP listener could not be bound.
    #[error("failed to bind 127.0.0.1 listener: {0}")]
    Bind(#[from] std::io::Error),
}

/// Result alias for [`start_server`].
pub type ServerResult<T> = Result<T, ServerError>;

/// Shared state handed to every route, the auth middleware and the WebSocket sessions.
pub struct ServerState {
    /// Backend implementation (mock during Wave 1, real engine wiring in Wave 2).
    pub backend: Arc<dyn RytmBackend>,
    /// Session token required on every `/api/*` and `/ws` request.
    pub token: String,
    /// Broadcast hub pushing `WsEvent`s to `/ws` clients.
    pub ws: WsBroadcaster,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    /// HTTP client used by the streaming proxy for public upstream media fetches.
    pub(crate) http: Result<reqwest::Client, String>,
    /// Dedicated HTTP client used only for explicit `allowed_upstream_origin` or test loopback upstreams.
    pub(crate) allowed_origin_http: Result<reqwest::Client, String>,
    /// Static UI asset provider for `/` and `/styles/*`, `/js/*`, `/assets/*`.
    pub static_assets: StaticAssetFn,
    /// In-memory video primer accelerator: prefixes of hovered/prefetched
    /// videos are served from localhost RAM instead of the first upstream
    /// round trip.
    pub video_primer: Arc<parking_lot::Mutex<VideoPrimerCache>>,
    /// Explicit admin-configured upstream origin (`origin` ASCII serialization,
    /// e.g. `config.invidious_url`), allowed by the stream proxy even if local.
    pub(crate) allowed_upstream_origin: Option<String>,
    /// Test-only escape hatch allowing stub loopback upstreams in `rytm-server` tests.
    pub(crate) allow_loopback_upstream: bool,
}

impl ServerState {
    /// Create a state with a hardened HTTP client and no static assets.
    pub fn new(backend: Arc<dyn RytmBackend>, token: impl Into<String>) -> Self {
        // Deliberately omit total `.timeout()` so long media streams are never truncated.
        let http = proxy::hardened_upstream_client();
        let allowed_origin_http = proxy::allowed_origin_upstream_client();
        Self {
            backend,
            token: token.into(),
            ws: WsBroadcaster::new(),
            shutdown_tx: tokio::sync::watch::channel(false).0,
            http,
            allowed_origin_http,
            static_assets: noop_assets(),
            video_primer: Arc::new(parking_lot::Mutex::new(VideoPrimerCache::new())),
            allowed_upstream_origin: None,
            allow_loopback_upstream: false,
        }
    }

    /// Close WebSocket sessions for shutdown, including late upgrades.
    pub fn trigger_shutdown(&self) {
        self.shutdown_tx.send_replace(true);
    }

    pub fn subscribe_shutdown(&self) -> tokio::sync::watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    /// Override the static asset provider.
    pub fn with_static_assets(mut self, assets: StaticAssetFn) -> Self {
        self.static_assets = assets;
        self
    }

    /// Override the upstream HTTP client (useful for tests).
    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Ok(http.clone());
        self.allowed_origin_http = Ok(http);
        self
    }

    /// Allow requests to an explicit admin-configured upstream base URL (e.g. `invidious_url`).
    pub fn with_allowed_upstream_url(mut self, raw_url: Option<&str>) -> Self {
        let origin = raw_url
            .and_then(|s| reqwest::Url::parse(s.trim()).ok())
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            .map(|u| u.origin().ascii_serialization());
        self.allowed_upstream_origin = origin;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_allow_loopback_upstream_for_tests(mut self, allow: bool) -> Self {
        self.allow_loopback_upstream = allow;
        self
    }

    /// Best-effort prefetch of a video stream's first
    /// [`VIDEO_PRIMER_MAX_ENTRY_BYTES`] bytes into the in-memory
    /// [`VideoPrimerCache`], so a following hover/prefetch stream request can
    /// start serving from localhost RAM in well under a millisecond instead
    /// of waiting for the first upstream round trip.
    ///
    /// Every failure is silently ignored: this is a pure accelerator and must
    /// never turn into a user-visible error.
    pub async fn prime_video_prefix(&self, id: &str, itag: Option<u32>, max_height: Option<u32>) {
        let resolution = match self
            .backend
            .resolve_stream_ex(id.to_string(), true, itag, max_height)
            .await
        {
            Ok(resolution) => resolution,
            Err(error) => {
                tracing::debug!(%id, %error, "video primer resolve failed");
                return;
            }
        };
        if resolution.is_hls {
            return;
        }
        let range = format!("bytes=0-{}", VIDEO_PRIMER_MAX_ENTRY_BYTES - 1);
        let upstream = match proxy::send_upstream_request(
            self,
            &resolution.url,
            id,
            Some(&range),
            resolution.user_agent.as_deref(),
        )
        .await
        {
            Ok(upstream) => upstream,
            Err(error) => {
                tracing::debug!(%id, %error, "video primer fetch failed");
                return;
            }
        };
        let status = upstream.status();
        if status != reqwest::StatusCode::PARTIAL_CONTENT && !status.is_success() {
            tracing::debug!(%id, status = %status, "video primer got unexpected status");
            return;
        }
        let total_length = if status == reqwest::StatusCode::PARTIAL_CONTENT {
            // `bytes 0-524287/10485760` -> the advertised stream total.
            upstream
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_content_range_total)
        } else {
            upstream
                .headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
        };
        let mut upstream = upstream;
        let mut buf = Vec::with_capacity(VIDEO_PRIMER_MAX_ENTRY_BYTES.min(64 * 1024));
        while buf.len() < VIDEO_PRIMER_MAX_ENTRY_BYTES {
            match upstream.chunk().await {
                Ok(Some(chunk)) => {
                    let take = chunk.len().min(VIDEO_PRIMER_MAX_ENTRY_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::debug!(%id, %error, "video primer body read failed");
                    return;
                }
            }
        }
        buf.shrink_to_fit();
        let bytes = Bytes::from(buf);
        self.video_primer.lock().insert(VideoPrimerEntry {
            video_id: id.to_string(),
            itag,
            max_height,
            bytes,
            mime_type: crate::proxy::format_content_type(&resolution.mime_type, &resolution.codec),
            total_length,
            created_at: Instant::now(),
        });
    }
}

/// Scrub `?token=...` query parameters before logging a request URI.
pub(crate) fn scrub_token_from_uri(uri: &axum::http::Uri) -> String {
    let Some(query) = uri.query() else {
        return uri.path().to_string();
    };
    let scrubbed: Vec<Cow<'_, str>> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            if pair == "token" || pair.starts_with("token=") {
                Cow::Borrowed("token=[redacted]")
            } else {
                Cow::Borrowed(pair)
            }
        })
        .collect();
    if scrubbed.is_empty() {
        uri.path().to_string()
    } else {
        format!("{}?{}", uri.path(), scrubbed.join("&"))
    }
}

/// Build the full application router: authenticated `/api/*` + `/ws`, plus unauthenticated
/// static UI routes (`/` and the asset catch-all).
pub fn build_router(state: Arc<ServerState>) -> Router {
    let api = routes::api_router().layer(axum::middleware::from_fn_with_state(
        state.clone(),
        auth::auth_middleware,
    ));
    let ws_router = Router::new()
        .route("/ws", get(ws::ws_handler))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_middleware,
        ));
    let assets = Router::new()
        .route("/", get(routes::index))
        .route("/{*path}", get(routes::static_asset));

    let trace = tower_http::trace::TraceLayer::new_for_http().make_span_with(
        |request: &axum::http::Request<axum::body::Body>| {
            let sanitized_uri = scrub_token_from_uri(request.uri());
            tracing::debug_span!(
                "http_request",
                method = %request.method(),
                uri = %sanitized_uri,
                version = ?request.version(),
            )
        },
    );

    api.merge(ws_router)
        .merge(assets)
        .layer(trace)
        .with_state(state)
}

/// Bind `127.0.0.1:<port>` (port `0` picks a free one) and serve the router until the
/// returned [`JoinHandle`] is aborted. Returns the actually bound port.
pub async fn start_server(
    state: Arc<ServerState>,
    port: u16,
) -> ServerResult<(u16, JoinHandle<()>)> {
    let router = build_router(state);
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let bound_port = listener.local_addr()?.port();
    let handle = tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router.into_make_service()).await {
            tracing::error!(error = %err, "rytm server terminated");
        }
    });
    Ok((bound_port, handle))
}
