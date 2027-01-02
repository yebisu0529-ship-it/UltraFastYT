//! Streaming proxy for `/api/stream/audio/:id` and `/api/stream/video/:id`.
//!
//! Resolution order per request:
//!
//! 1. **Video primer hit:** for video streams whose `Range` starts at byte 0
//!    (`bytes=0-` or `bytes=0-N`), a matching entry in the in-memory
//!    [`crate::VideoPrimerCache`] is served straight from localhost RAM: a
//!    covered `bytes=0-N` window answers with zero upstream wait, and an open
//!    `bytes=0-` request chains the primed prefix in front of the upstream
//!    tail. Anything unexpected falls through to the normal path below.
//! 2. **Local cache hit (audio only):** serve the file straight from disk with full HTTP
//!    `Range` support (`206 Partial Content`, `Content-Range`, `Accept-Ranges: bytes`).
//! 3. **Cache miss:** resolve the upstream URL through the backend and stream it via
//!    `reqwest`, forwarding the client's `Range` header and passing through `206`/`200`
//!    status, `Content-Length` and `Content-Range`.
//! 4. **Write-through caching:** when proxying a *full* (non-range) audio stream whose size
//!    is at most [`MAX_CACHED_AUDIO_BYTES`] (64 MiB), the chunks forwarded to the client are
//!    simultaneously buffered and handed to `RytmBackend::store_cached_audio` once the
//!    upstream stream completes. Video is never cached.

use std::net::{IpAddr, SocketAddr};
use std::path::Path as StdPath;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Deserialize;

use crate::ServerState;
use crate::backend::{BackendError, RytmBackend, StreamResolution};

/// Audio streams up to this size are written through to the local cache.
pub const MAX_CACHED_AUDIO_BYTES: u64 = 64 * 1024 * 1024;

/// Chunk size used when streaming local files.
const READ_CHUNK: usize = 64 * 1024;

/// Optional query parameters for `/api/stream/video/:id`.
#[derive(Debug, Default, Deserialize)]
pub struct StreamQuery {
    pub itag: Option<u32>,
    pub quality: Option<String>,
}

/// Parse quality tags such as `"1080p"`, `"720"`, or `"4k"` into a maximum vertical resolution.
pub(crate) fn parse_quality_height(quality: Option<&str>) -> Option<u32> {
    let raw = quality?.trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "auto" {
        return None;
    }
    if raw == "4k" || raw == "uhd" {
        return Some(2160);
    }
    let digits = raw.strip_suffix('p').unwrap_or(&raw);
    digits.parse::<u32>().ok().filter(|&h| h > 0)
}

/// Format a `Content-Type` header including `codecs="..."` when `codec` is non-empty.
pub(crate) fn format_content_type(mime_type: &str, codec: &str) -> String {
    let base = if mime_type.trim().is_empty() {
        "application/octet-stream"
    } else {
        mime_type.trim()
    };
    let codec = codec.trim();
    if codec.is_empty() || base.to_ascii_lowercase().contains("codecs=") {
        base.to_string()
    } else {
        format!("{base}; codecs=\"{codec}\"")
    }
}

fn hls_not_implemented_response() -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        axum::Json(serde_json::json!({ "error": "hls_manifest_not_direct" })),
    )
        .into_response()
}

struct PublicUpstreamDnsResolver;

impl Resolve for PublicUpstreamDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if resolved.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("no addresses resolved for `{host}`"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            if resolved
                .iter()
                .any(|addr| !rytm_core::is_global_public_ip(addr.ip()))
            {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("blocked upstream host `{host}` resolving to private or local IP"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: Addrs = Box::new(resolved.into_iter());
            Ok(iter)
        })
    }
}

pub(crate) fn origin_matches(url: &reqwest::Url, allowed_origin: Option<&str>) -> bool {
    allowed_origin
        .is_some_and(|origin| origin.eq_ignore_ascii_case(&url.origin().ascii_serialization()))
}

fn host_is_explicit_local_name(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.').to_ascii_lowercase();
    trimmed == "localhost" || trimmed.ends_with(".localhost") || trimmed.ends_with(".local")
}

pub(crate) fn validate_upstream_url(
    url: &reqwest::Url,
    allowed_origin: Option<&str>,
    allow_loopback_for_tests: bool,
) -> Result<(), BackendError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BackendError::bad_request(
            "upstream media URL must not carry credentials",
        ));
    }
    let Some(host_str) = url.host_str() else {
        return Err(BackendError::bad_request("upstream media URL missing host"));
    };
    if origin_matches(url, allowed_origin) {
        return if matches!(url.scheme(), "http" | "https") {
            Ok(())
        } else {
            Err(BackendError::bad_request("unsupported upstream URL scheme"))
        };
    }

    let literal_ip = host_str
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host_str)
        .parse::<IpAddr>()
        .ok();
    let is_loopback_literal = match literal_ip {
        Some(IpAddr::V4(ip)) => ip.is_loopback(),
        Some(IpAddr::V6(ip)) => ip.to_canonical().is_loopback(),
        None => host_str.eq_ignore_ascii_case("localhost"),
    };
    if allow_loopback_for_tests && url.scheme() == "http" && is_loopback_literal {
        return Ok(());
    }

    if url.scheme() != "https" {
        return Err(BackendError::bad_request(
            "upstream media URL must use HTTPS",
        ));
    }
    if let Some(ip) = literal_ip {
        if !rytm_core::is_global_public_ip(ip) {
            return Err(BackendError::bad_request(
                "upstream media URL targets non-public IP address",
            ));
        }
    } else if host_is_explicit_local_name(host_str) {
        return Err(BackendError::bad_request(
            "upstream media URL targets restricted local hostname",
        ));
    }
    Ok(())
}

fn base_upstream_client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .read_timeout(std::time::Duration::from_secs(30))
        .tcp_nodelay(true)
        .tcp_keepalive(std::time::Duration::from_secs(15))
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
}

pub(crate) fn hardened_upstream_client() -> Result<reqwest::Client, String> {
    base_upstream_client_builder()
        .dns_resolver(Arc::new(PublicUpstreamDnsResolver))
        .build()
        .map_err(|err| format!("hardened upstream HTTP client init failed: {err}"))
}

pub(crate) fn allowed_origin_upstream_client() -> Result<reqwest::Client, String> {
    base_upstream_client_builder()
        .build()
        .map_err(|err| format!("allowed-origin upstream HTTP client init failed: {err}"))
}

pub(crate) async fn send_upstream_request(
    state: &ServerState,
    url: &str,
    id: &str,
    range_header: Option<&str>,
    user_agent: Option<&str>,
) -> Result<reqwest::Response, BackendError> {
    let mut current = reqwest::Url::parse(url)
        .map_err(|e| BackendError::bad_request(format!("invalid upstream URL for `{id}`: {e}")))?;
    let clean_ua = user_agent.map(str::trim).filter(|s| !s.is_empty());

    for hop in 0..=10 {
        validate_upstream_url(
            &current,
            state.allowed_upstream_origin.as_deref(),
            state.allow_loopback_upstream,
        )?;
        let use_allowed_client = state.allow_loopback_upstream
            || origin_matches(&current, state.allowed_upstream_origin.as_deref());
        let client = if use_allowed_client {
            &state.allowed_origin_http
        } else {
            &state.http
        }
        .as_ref()
        .map_err(|err| BackendError::internal(err.clone()))?;

        let mut request = client
            .get(current.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        if let Some(ua) = clean_ua {
            request = request.header(header::USER_AGENT, ua);
        }
        if let Some(range) = range_header {
            request = request.header(header::RANGE, range);
        }
        let response = request.send().await.map_err(|e| {
            BackendError::Upstream(format!("upstream fetch for `{id}` failed: {e}"))
        })?;

        if matches!(
            response.status(),
            reqwest::StatusCode::MOVED_PERMANENTLY
                | reqwest::StatusCode::FOUND
                | reqwest::StatusCode::SEE_OTHER
                | reqwest::StatusCode::TEMPORARY_REDIRECT
                | reqwest::StatusCode::PERMANENT_REDIRECT
        ) {
            if hop == 10 {
                return Err(BackendError::Upstream(format!(
                    "upstream fetch for `{id}` exceeded redirect limit"
                )));
            }
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    BackendError::Upstream(format!(
                        "upstream redirect for `{id}` missing Location header"
                    ))
                })?;
            current = current.join(location).map_err(|e| {
                BackendError::bad_request(format!("invalid redirect URL for `{id}`: {e}"))
            })?;
            continue;
        }
        return Ok(response);
    }
    unreachable!()
}

/// `GET /api/stream/audio/:id`.
pub async fn stream_audio(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    stream_media(&state, &id, &headers, false, None, None)
        .await
        .unwrap_or_else(axum::response::IntoResponse::into_response)
}

/// `GET /api/stream/video/:id`.
pub async fn stream_video(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
) -> Response {
    let max_height = parse_quality_height(query.quality.as_deref());
    stream_media(&state, &id, &headers, true, query.itag, max_height)
        .await
        .unwrap_or_else(axum::response::IntoResponse::into_response)
}

async fn stream_media(
    state: &ServerState,
    id: &str,
    headers: &HeaderMap,
    is_video: bool,
    itag: Option<u32>,
    max_height: Option<u32>,
) -> Result<Response, BackendError> {
    let range_header = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    if id.starts_with("local:") {
        let missing = || BackendError::not_found("local audio is not available");
        if is_video {
            return Err(missing());
        }
        let path = state
            .backend
            .get_cached_audio_path(id.to_owned())
            .await
            .ok_or_else(missing)?;
        let meta = tokio::fs::metadata(&path).await.map_err(|_| missing())?;
        if !meta.is_file() {
            return Err(missing());
        }
        let mut response = serve_file_range(
            &path,
            meta.len(),
            &mime_for_path(&path),
            range_header.as_deref(),
        )
        .await?;
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response.headers_mut().insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        return Ok(response);
    }

    // 1. In-memory video primer hit: hovered/prefetched videos start from
    //    bytes already resident in localhost RAM.
    if is_video {
        if let Some(response) =
            serve_from_video_primer(state, id, itag, max_height, range_header.as_deref()).await
        {
            return Ok(response);
        }
    }

    // 2. Local cache hit for audio.
    if !is_video {
        if let Some(path) = state.backend.get_cached_audio_path(id.to_string()).await {
            if let Ok(metadata) = tokio::fs::metadata(&path).await {
                let mime = mime_for_path(&path);
                return serve_file_range(&path, metadata.len(), &mime, range_header.as_deref())
                    .await;
            }
        }
    }

    // 3. Resolve and proxy upstream (with one-shot 403/410 self-healing + itag fallback).
    let mut resolution: StreamResolution = match state
        .backend
        .resolve_stream_ex(id.to_string(), is_video, itag, max_height)
        .await
    {
        Ok(res) => res,
        Err(err) if is_video && itag.is_some() => {
            tracing::warn!(%id, ?itag, error = %err, "pinned video itag unavailable; falling back to default format");
            state
                .backend
                .resolve_stream_ex(id.to_string(), is_video, None, max_height)
                .await?
        }
        Err(err) => return Err(err),
    };
    if resolution.is_hls {
        return Ok(hls_not_implemented_response());
    }

    let mut upstream = send_upstream_request(
        state,
        &resolution.url,
        id,
        range_header.as_deref(),
        resolution.user_agent.as_deref(),
    )
    .await?;

    if matches!(
        upstream.status(),
        reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::GONE
    ) {
        tracing::warn!(
            %id,
            status = %upstream.status(),
            "upstream rejected media stream; invalidating and re-resolving once"
        );
        state
            .backend
            .invalidate_stream(id.to_string(), is_video)
            .await?;
        resolution = match state
            .backend
            .resolve_stream_ex(id.to_string(), is_video, itag, max_height)
            .await
        {
            Ok(res) => res,
            Err(err) if is_video && itag.is_some() => {
                tracing::warn!(%id, ?itag, error = %err, "pinned video itag missing after invalidation; retrying default format");
                state
                    .backend
                    .resolve_stream_ex(id.to_string(), is_video, None, max_height)
                    .await?
            }
            Err(err) => return Err(err),
        };
        if resolution.is_hls {
            return Ok(hls_not_implemented_response());
        }
        upstream = send_upstream_request(
            state,
            &resolution.url,
            id,
            range_header.as_deref(),
            resolution.user_agent.as_deref(),
        )
        .await?;

        if matches!(
            upstream.status(),
            reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::GONE
        ) && is_video
            && itag.is_some()
        {
            tracing::warn!(
                %id,
                ?itag,
                status = %upstream.status(),
                "pinned video itag still rejected after invalidation; retrying default format"
            );
            resolution = state
                .backend
                .resolve_stream_ex(id.to_string(), is_video, None, max_height)
                .await?;
            if resolution.is_hls {
                return Ok(hls_not_implemented_response());
            }
            upstream = send_upstream_request(
                state,
                &resolution.url,
                id,
                range_header.as_deref(),
                resolution.user_agent.as_deref(),
            )
            .await?;
        }
    }

    let mime = format_content_type(&resolution.mime_type, &resolution.codec);
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let upstream_content_length = upstream
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    // Never fall back to whole-file `resolution.content_length` on partial responses.
    let content_length = if status == StatusCode::PARTIAL_CONTENT {
        upstream_content_length
    } else {
        upstream_content_length.or(resolution.content_length)
    };
    let content_range = upstream
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    // 4. Write-through caching: only for full, un-ranged audio responses.
    let full_download = status == StatusCode::OK && !is_video && range_header.is_none();
    let body = if full_download {
        let caching = content_length
            .map(|len| len <= MAX_CACHED_AUDIO_BYTES)
            .unwrap_or(true);
        let upstream_stream = upstream.bytes_stream();
        Body::from_stream(cache_tee_stream(
            upstream_stream,
            state.backend.clone(),
            id.to_string(),
            mime.clone(),
            caching,
        ))
    } else {
        Body::from_stream(
            upstream
                .bytes_stream()
                .map(|chunk| chunk.map_err(std::io::Error::other)),
        )
    };

    let mut response = (status, body).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    if let Some(len) = content_length {
        response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    }
    if let Some(range) = content_range {
        if let Ok(value) = HeaderValue::from_str(&range) {
            response_headers.insert(header::CONTENT_RANGE, value);
        }
    }
    Ok(response)
}

/// The `Range` shapes the video primer accelerator understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimerRange {
    /// `bytes=0-` — everything from the start of the stream.
    Open,
    /// `bytes=0-N` — an explicit prefix window starting at byte 0.
    Closed(u64),
    /// Anything else: no header, suffix ranges, mid-stream starts,
    /// multi-range or malformed values.
    Other,
}

impl PrimerRange {
    /// Classify a `Range` header. Returns `None` when absent; unparsable shapes
    /// map to [`PrimerRange::Other`] so the normal path keeps handling them.
    fn parse(range_header: Option<&str>) -> Option<Self> {
        let raw = range_header?.trim();
        let Some(spec) = raw.strip_prefix("bytes=").map(str::trim) else {
            return Some(PrimerRange::Other);
        };
        // Multi-range requests are not accelerated.
        if spec.contains(',') {
            return Some(PrimerRange::Other);
        }
        let Some((start, end)) = spec.split_once('-') else {
            return Some(PrimerRange::Other);
        };
        if start.trim() != "0" {
            return Some(PrimerRange::Other);
        }
        let end = end.trim();
        if end.is_empty() {
            return Some(PrimerRange::Open);
        }
        match end.parse::<u64>() {
            Ok(end) => Some(PrimerRange::Closed(end)),
            Err(_) => Some(PrimerRange::Other),
        }
    }
}

/// Consult the in-memory [`crate::VideoPrimerCache`] for a video request.
///
/// Returns the ready-made `Response` when the request can be served (fully or
/// partially) from the primed prefix, and `None` when the normal upstream
/// path in [`stream_media`] should take over instead.
async fn serve_from_video_primer(
    state: &ServerState,
    id: &str,
    itag: Option<u32>,
    max_height: Option<u32>,
    range_header: Option<&str>,
) -> Option<Response> {
    match PrimerRange::parse(range_header)? {
        PrimerRange::Closed(end) => serve_primer_closed(state, id, itag, max_height, end).await,
        PrimerRange::Open => serve_primer_open(state, id, itag, max_height).await,
        PrimerRange::Other => None,
    }
}

/// `bytes=0-N` fully inside the primed prefix: a pure RAM answer with zero
/// upstream wait.
async fn serve_primer_closed(
    state: &ServerState,
    id: &str,
    itag: Option<u32>,
    max_height: Option<u32>,
    end: u64,
) -> Option<Response> {
    let cached = state.video_primer.lock().get(id, itag, max_height)?;
    let take = end.checked_add(1)? as usize;
    if take > cached.bytes.len() {
        return None;
    }
    let body = cached.bytes.slice(..take);
    let mut response = (StatusCode::PARTIAL_CONTENT, Body::from(body)).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&cached.mime_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(take as u64));
    let content_range = match cached.total_length {
        Some(total) => format!("bytes 0-{end}/{total}"),
        None => format!("bytes 0-{end}/*"),
    };
    if let Ok(value) = HeaderValue::from_str(&content_range) {
        response_headers.insert(header::CONTENT_RANGE, value);
    }
    Some(response)
}

/// `bytes=0-` (open-ended at byte 0) with a known total beyond the primed
/// prefix: emit the prefix from RAM instantly and chain the upstream tail
/// behind it as one continuous `206` body.
///
/// Any hiccup — resolution failure, unexpected tail status, unknown total —
/// returns `None` so [`stream_media`] falls back to its normal path cleanly.
async fn serve_primer_open(
    state: &ServerState,
    id: &str,
    itag: Option<u32>,
    max_height: Option<u32>,
) -> Option<Response> {
    // The tail has to come from upstream, so resolve the stream URL first.
    let resolution = state
        .backend
        .resolve_stream_ex(id.to_string(), true, itag, max_height)
        .await
        .ok()?;
    if resolution.is_hls {
        return None;
    }
    // Prefer the entry keyed by the request's `(itag, max_height)`; fall back
    // to the concrete `itag` the backend resolved for the default format.
    let cached = {
        let mut primer = state.video_primer.lock();
        primer
            .get(id, itag, max_height)
            .or_else(|| primer.get(id, resolution.itag, max_height))
    }?;
    let total = cached.total_length?;
    if total <= cached.bytes.len() as u64 {
        // The prefix already covers (or overshoots) the stream — let the
        // normal path decide how to serve it.
        return None;
    }

    // Fetch only the missing tail from upstream.
    let tail_range = format!("bytes={}-", cached.bytes.len());
    let upstream = send_upstream_request(
        state,
        &resolution.url,
        id,
        Some(&tail_range),
        resolution.user_agent.as_deref(),
    )
    .await
    .ok()?;
    if upstream.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return None;
    }
    let tail = upstream
        .bytes_stream()
        .map(|chunk| chunk.map_err(std::io::Error::other));
    let prefix = cached.bytes.clone();
    let body = Body::from_stream(
        futures_util::stream::once(futures_util::future::ready(Ok::<_, std::io::Error>(prefix)))
            .chain(tail),
    );

    let mut response = (StatusCode::PARTIAL_CONTENT, body).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&cached.mime_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(total));
    let content_range = format!("bytes 0-{}/{}", total - 1, total);
    if let Ok(value) = HeaderValue::from_str(&content_range) {
        response_headers.insert(header::CONTENT_RANGE, value);
    }
    Some(response)
}

/// Serve a local cache file with byte-range support.
async fn serve_file_range(
    path: &StdPath,
    len: u64,
    mime: &str,
    range_header: Option<&str>,
) -> Result<Response, BackendError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| BackendError::Internal(format!("cache open failed: {e}")))?;

    let (status, start, end) = match parse_range(range_header, len) {
        RangeParse::Partial(start, end) => (StatusCode::PARTIAL_CONTENT, start, end),
        RangeParse::Full => {
            if len == 0 {
                let mut response = (StatusCode::OK, Body::empty()).into_response();
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_str(mime)
                        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
                );
                response
                    .headers_mut()
                    .insert(header::CONTENT_LENGTH, HeaderValue::from(0u64));
                response
                    .headers_mut()
                    .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=3600"),
                );
                return Ok(response);
            }
            (StatusCode::OK, 0, len - 1)
        }
        RangeParse::Unsatisfiable => return Ok(range_not_satisfiable(len)),
    };

    let take = end - start + 1;
    if start > 0 {
        use tokio::io::AsyncSeekExt;
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|e| BackendError::Internal(format!("cache seek failed: {e}")))?;
    }

    let mut response = (status, Body::from_stream(file_stream(file, take))).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(take));
    if status == StatusCode::PARTIAL_CONTENT {
        let content_range = HeaderValue::from_str(&format!("bytes {start}-{end}/{len}"))
            .map_err(|e| BackendError::Internal(format!("content-range build failed: {e}")))?;
        response_headers.insert(header::CONTENT_RANGE, content_range);
    }
    Ok(response)
}

fn range_not_satisfiable(len: u64) -> Response {
    let mut response = (
        StatusCode::RANGE_NOT_SATISFIABLE,
        serde_json::json!({ "error": "range_not_satisfiable" }).to_string(),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&format!("bytes */{len}")) {
        response.headers_mut().insert(header::CONTENT_RANGE, value);
    }
    response
}

/// Parsed outcome of a single-range `Range` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RangeParse {
    /// No (or ignorable/malformed) range header — serve the full body.
    Full,
    /// Inclusive `(start, end)` byte window.
    Partial(u64, u64),
    /// Range cannot be satisfied — respond `416`.
    Unsatisfiable,
}

/// Minimal RFC 7233 single-range parser.
///
/// Malformed headers are ignored (full body per RFC), multi-range requests serve their first
/// range, and suffix ranges (`bytes=-N`) resolve to the last `N` bytes.
pub(crate) fn parse_range(header_value: Option<&str>, len: u64) -> RangeParse {
    let Some(raw) = header_value else {
        return RangeParse::Full;
    };
    let raw = raw.trim();
    let Some(spec) = raw.strip_prefix("bytes=").map(str::trim) else {
        return RangeParse::Full;
    };

    // Serve only the first range of a multi-range request.
    let first = spec.split(',').next().unwrap_or("").trim();
    let Some((start_part, end_part)) = first.split_once('-') else {
        return RangeParse::Full;
    };

    // Suffix form: last N bytes.
    if start_part.trim().is_empty() {
        let Ok(n) = end_part.trim().parse::<u64>() else {
            return RangeParse::Full;
        };
        if len == 0 || n == 0 {
            return RangeParse::Unsatisfiable;
        }
        return RangeParse::Partial(len.saturating_sub(n), len - 1);
    }

    let Ok(start) = start_part.trim().parse::<u64>() else {
        return RangeParse::Full;
    };
    if start >= len {
        return RangeParse::Unsatisfiable;
    }
    let end = if end_part.trim().is_empty() {
        len - 1
    } else {
        let Ok(end) = end_part.trim().parse::<u64>() else {
            return RangeParse::Full;
        };
        if end < start {
            return RangeParse::Full;
        }
        end.min(len - 1)
    };
    RangeParse::Partial(start, end)
}

/// Stream at most `remaining` bytes from an opened cache file.
fn file_stream(
    file: tokio::fs::File,
    remaining: u64,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
    use tokio::io::AsyncReadExt;

    let initial_cap = remaining.min(READ_CHUNK as u64) as usize;
    futures_util::stream::unfold(
        Some((file.take(remaining), BytesMut::with_capacity(initial_cap))),
        |state| async move {
            let (mut reader, mut buf) = state?;
            if reader.limit() == 0 {
                return None;
            }
            let want = reader.limit().min(READ_CHUNK as u64) as usize;
            buf.reserve(want);
            match reader.read_buf(&mut buf).await {
                Ok(0) => None,
                Ok(_) => {
                    let chunk = buf.split().freeze();
                    Some((Ok(chunk), Some((reader, buf))))
                }
                Err(err) => Some((Err(err), None)),
            }
        },
    )
}

/// Forward upstream chunks to the client while buffering them for the write-through cache.
///
/// The buffer lives only as long as the client keeps streaming: a complete, non-aborted
/// download is stored via `RytmBackend::store_cached_audio` when the stream ends.
fn cache_tee_stream(
    upstream: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    backend: Arc<dyn RytmBackend>,
    id: String,
    mime_type: String,
    caching: bool,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
    futures_util::stream::unfold(
        (
            Box::pin(upstream),
            backend,
            id,
            mime_type,
            Vec::new(),
            caching,
        ),
        |mut state| async move {
            match state.0.next().await {
                Some(Ok(chunk)) => {
                    if state.5 {
                        if state.4.len() as u64 + chunk.len() as u64 <= MAX_CACHED_AUDIO_BYTES {
                            state.4.extend_from_slice(&chunk);
                        } else {
                            state.5 = false;
                            state.4 = Vec::new();
                        }
                    }
                    Some((Ok(chunk), state))
                }
                Some(Err(err)) => Some((Err(std::io::Error::other(err)), state)),
                None => {
                    if state.5 && !state.4.is_empty() {
                        let (_, backend, id, mime_type, buffer, _) = state;
                        if let Err(err) = backend.store_cached_audio(id, mime_type, buffer).await {
                            tracing::warn!(error = %err, "audio cache write-through failed");
                        }
                    }
                    None
                }
            }
        },
    )
}

/// Best-effort MIME lookup for cached files.
fn mime_for_path(path: &StdPath) -> String {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "m4a" | "m4b" | "mp4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "weba" => "audio/webm",
        "webm" => "video/webm",
        "mp4" | "m4v" => "video/mp4",
        "ogg" | "opus" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "mkv" => "video/x-matroska",
        other => mime_guess::from_ext(other)
            .first_raw()
            .unwrap_or("application/octet-stream"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use crate::{
        MockBackend, VIDEO_PRIMER_CAPACITY, VIDEO_PRIMER_MAX_ENTRY_BYTES, VIDEO_PRIMER_TTL,
        VideoPrimerCache, VideoPrimerEntry,
    };

    // -----------------------------------------------------------------------------------
    // VideoPrimerCache unit tests
    // -----------------------------------------------------------------------------------

    fn primer_entry(
        id: &str,
        itag: Option<u32>,
        max_height: Option<u32>,
        byte_len: usize,
    ) -> VideoPrimerEntry {
        VideoPrimerEntry {
            video_id: id.to_string(),
            itag,
            max_height,
            bytes: Bytes::from(vec![0u8; byte_len]),
            mime_type: "video/mp4; codecs=\"h264\"".to_string(),
            total_length: Some(byte_len as u64),
            created_at: Instant::now(),
        }
    }

    #[test]
    fn primer_cache_entry_limit_matching_dedupe_and_empty_drop() {
        let mut cache = VideoPrimerCache::new();
        assert!(cache.is_empty());

        // Oversized prefixes are clamped to the per-entry byte limit.
        cache.insert(primer_entry(
            "big",
            None,
            None,
            VIDEO_PRIMER_MAX_ENTRY_BYTES + 1,
        ));
        let cached = cache.get("big", None, None).expect("entry stored");
        assert_eq!(cached.bytes.len(), VIDEO_PRIMER_MAX_ENTRY_BYTES);

        // Key matching is exact across (video_id, itag, max_height).
        cache.insert(primer_entry("vid", Some(137), Some(1080), 16));
        assert!(cache.get("vid", Some(137), Some(1080)).is_some());
        assert!(cache.get("vid", Some(137), None).is_none());
        assert!(cache.get("vid", None, Some(1080)).is_none());
        assert!(cache.get("other", Some(137), Some(1080)).is_none());

        // Re-inserting the same variant replaces it instead of duplicating.
        cache.insert(primer_entry("vid", Some(137), Some(1080), 32));
        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache
                .get("vid", Some(137), Some(1080))
                .expect("re-primed")
                .bytes
                .len(),
            32
        );

        // Empty prefixes are dropped outright.
        cache.insert(primer_entry("empty", None, None, 0));
        assert!(cache.get("empty", None, None).is_none());
    }

    #[test]
    fn primer_cache_evicts_oldest_past_capacity() {
        let base = Instant::now();
        let mut cache = VideoPrimerCache::new();
        cache.insert(primer_entry("old", None, None, 8));
        for index in 1..VIDEO_PRIMER_CAPACITY {
            let mut entry = primer_entry(&format!("v{index}"), None, None, 8);
            entry.created_at = base + Duration::from_millis(index as u64);
            cache.insert(entry);
        }
        assert_eq!(cache.len(), VIDEO_PRIMER_CAPACITY);

        let mut overflow = primer_entry("overflow", None, None, 8);
        overflow.created_at = base + Duration::from_secs(3600);
        cache.insert(overflow);

        assert_eq!(cache.len(), VIDEO_PRIMER_CAPACITY);
        assert!(
            cache.get("old", None, None).is_none(),
            "oldest entry evicted"
        );
        assert!(cache.get("overflow", None, None).is_some());
    }

    #[test]
    fn primer_cache_ttl_expires_and_purges() {
        let mut cache = VideoPrimerCache::new();
        let mut stale = primer_entry("stale", None, None, 8);
        stale.created_at = Instant::now() - VIDEO_PRIMER_TTL - Duration::from_secs(1);
        cache.insert(stale);

        assert!(
            cache.get("stale", None, None).is_none(),
            "expired entry not served"
        );
        cache.insert(primer_entry("fresh", None, None, 8));
        assert_eq!(cache.len(), 1, "expired entry purged by the next insert");
        assert!(cache.get("fresh", None, None).is_some());
    }

    #[test]
    fn primer_range_parses_only_start_at_zero_shapes() {
        assert_eq!(
            PrimerRange::parse(Some("bytes=0-")),
            Some(PrimerRange::Open)
        );
        assert_eq!(
            PrimerRange::parse(Some("bytes=0-99")),
            Some(PrimerRange::Closed(99))
        );
        assert_eq!(PrimerRange::parse(None), None);
        assert_eq!(
            PrimerRange::parse(Some("bytes=5-")),
            Some(PrimerRange::Other)
        );
        assert_eq!(
            PrimerRange::parse(Some("bytes=-4")),
            Some(PrimerRange::Other)
        );
        assert_eq!(
            PrimerRange::parse(Some("bytes=0-1,5-6")),
            Some(PrimerRange::Other)
        );
        assert_eq!(
            PrimerRange::parse(Some("chunks=0-9")),
            Some(PrimerRange::Other)
        );
        assert_eq!(
            PrimerRange::parse(Some("bytes=abc")),
            Some(PrimerRange::Other)
        );
    }

    // -----------------------------------------------------------------------------------
    // Primer accelerator against a stub upstream (primer + fallback paths)
    // -----------------------------------------------------------------------------------

    fn media_pattern(total: usize) -> Vec<u8> {
        (0..total).map(|index| (index % 251) as u8).collect()
    }

    struct StubUpstream {
        total: usize,
        fail_tail: bool,
        ranges: parking_lot::Mutex<Vec<String>>,
        hits: AtomicU32,
    }

    impl StubUpstream {
        fn hit_count(&self) -> u32 {
            self.hits.load(Ordering::SeqCst)
        }

        fn requested_ranges(&self) -> Vec<String> {
            self.ranges.lock().clone()
        }
    }

    async fn spawn_stub_upstream(total: usize, fail_tail: bool) -> (u16, Arc<StubUpstream>) {
        async fn serve_stub_media(
            axum::extract::State(stub): axum::extract::State<Arc<StubUpstream>>,
            Path(_): Path<(String, String)>,
            headers: HeaderMap,
        ) -> Response {
            let range = headers
                .get(header::RANGE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string();
            stub.hits.fetch_add(1, Ordering::SeqCst);
            stub.ranges.lock().push(range.clone());

            let data = media_pattern(stub.total);
            match parse_range(Some(&range), stub.total as u64) {
                RangeParse::Partial(start, end) => {
                    if stub.fail_tail && start >= VIDEO_PRIMER_MAX_ENTRY_BYTES as u64 {
                        // Pretend the upstream stops speaking ranges here:
                        // the primer tail must fall back to the normal path.
                        return StatusCode::OK.into_response();
                    }
                    let take = (end - start + 1) as usize;
                    let slice = data[start as usize..start as usize + take].to_vec();
                    let mut response =
                        (StatusCode::PARTIAL_CONTENT, Body::from(slice)).into_response();
                    let response_headers = response.headers_mut();
                    response_headers
                        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
                    response_headers.insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes {start}-{end}/{}", stub.total))
                            .unwrap(),
                    );
                    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(take as u64));
                    response_headers
                        .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
                    response
                }
                RangeParse::Full => {
                    let mut response = (StatusCode::OK, Body::from(data)).into_response();
                    let response_headers = response.headers_mut();
                    response_headers
                        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
                    response_headers
                        .insert(header::CONTENT_LENGTH, HeaderValue::from(stub.total as u64));
                    response_headers
                        .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
                    response
                }
                RangeParse::Unsatisfiable => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
            }
        }

        let stub = Arc::new(StubUpstream {
            total,
            fail_tail,
            ranges: parking_lot::Mutex::new(Vec::new()),
            hits: AtomicU32::new(0),
        });
        let app = axum::Router::new()
            .route("/stream/{kind}/{id}", axum::routing::get(serve_stub_media))
            .with_state(stub.clone());
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("stub upstream binds");
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("stub upstream serves");
        });
        (port, stub)
    }

    fn primer_test_state(port: u16) -> (Arc<ServerState>, PathBuf) {
        let cache_dir = std::env::temp_dir()
            .join("rytm-proxy-tests")
            .join(uuid::Uuid::new_v4().to_string());
        let mut mock = MockBackend::new(&cache_dir);
        mock.upstream_base = format!("http://127.0.0.1:{port}");
        let state = Arc::new(
            ServerState::new(Arc::new(mock), "proxy-test-token")
                .with_allow_loopback_upstream_for_tests(true),
        );
        (state, cache_dir)
    }

    fn range_headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::RANGE,
            HeaderValue::from_str(value).expect("valid range header"),
        );
        headers
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn primed_video_serves_closed_range_without_upstream() {
        let total = 64 * 1024;
        let (port, stub) = spawn_stub_upstream(total, false).await;
        let (state, cache_dir) = primer_test_state(port);

        // Priming fetches exactly the requested 512 KiB window (clamped by
        // the stub to the stream total) and records the advertised total.
        state.prime_video_prefix("vid", None, None).await;
        {
            let cached = state
                .video_primer
                .lock()
                .get("vid", None, None)
                .expect("prefix primed");
            assert_eq!(cached.bytes.len(), total);
            assert_eq!(cached.total_length, Some(total as u64));
            assert_eq!(cached.mime_type, "video/mp4; codecs=\"h264\"");
        }
        assert_eq!(stub.hit_count(), 1, "priming is the only upstream hit");
        assert_eq!(stub.requested_ranges(), vec!["bytes=0-524287"]);

        // bytes=0-N fully covered by the prefix: instant 206 straight from RAM.
        let response = stream_media(
            &state,
            "vid",
            &range_headers("bytes=0-4095"),
            true,
            None,
            None,
        )
        .await
        .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-4095/{total}");
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "4096"
        );
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4; codecs=\"h264\""
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body reads");
        assert_eq!(bytes.as_ref(), &media_pattern(total)[..4096]);
        assert_eq!(stub.hit_count(), 1, "closed range served from RAM only");

        // A closed range beyond the prefix falls back to the upstream path.
        let response = stream_media(
            &state,
            "vid",
            &range_headers("bytes=0-999999"),
            true,
            None,
            None,
        )
        .await
        .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-{}/{total}", total - 1);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        assert_eq!(stub.hit_count(), 2);

        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn primer_matches_exact_itag_variant() {
        let total = 64 * 1024;
        let (port, stub) = spawn_stub_upstream(total, false).await;
        let (state, cache_dir) = primer_test_state(port);

        // Prime the concrete itag variant.
        state.prime_video_prefix("vid", Some(137), None).await;
        assert_eq!(stub.requested_ranges(), vec!["bytes=0-524287"]);

        // Streaming that same itag is served from the RAM prefix...
        let response = stream_media(
            &state,
            "vid",
            &range_headers("bytes=0-2047"),
            true,
            Some(137),
            None,
        )
        .await
        .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-2047/{total}");
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        assert_eq!(stub.hit_count(), 1);

        // ...while a different variant falls back to the upstream path.
        let response = stream_media(
            &state,
            "vid",
            &range_headers("bytes=0-2047"),
            true,
            None,
            None,
        )
        .await
        .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(stub.hit_count(), 2);

        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn primed_video_open_range_chains_prefix_with_upstream_tail() {
        let total = 600_000; // > 512 KiB: the primed prefix never covers it all
        let (port, stub) = spawn_stub_upstream(total, false).await;
        let (state, cache_dir) = primer_test_state(port);

        state.prime_video_prefix("vid", None, None).await;
        assert_eq!(stub.hit_count(), 1);

        let response = stream_media(&state, "vid", &range_headers("bytes=0-"), true, None, None)
            .await
            .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-{}/{}", total - 1, total);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        let expected_length = total.to_string();
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            expected_length.as_str()
        );
        let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .expect("body reads");
        assert_eq!(bytes.len(), total);
        assert_eq!(bytes.as_ref(), media_pattern(total).as_slice());

        // Exactly two upstream hits: the primer and the chained tail.
        assert_eq!(stub.hit_count(), 2);
        assert_eq!(
            stub.requested_ranges(),
            vec!["bytes=0-524287", "bytes=524288-"]
        );

        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn primer_open_range_falls_back_when_tail_is_not_206() {
        let total = 600_000;
        let (port, stub) = spawn_stub_upstream(total, true).await;
        let (state, cache_dir) = primer_test_state(port);

        state.prime_video_prefix("vid", None, None).await;
        let response = stream_media(&state, "vid", &range_headers("bytes=0-"), true, None, None)
            .await
            .expect("stream responds");

        // The non-206 tail made the fast path fall back to the normal
        // upstream path, which still answers the client correctly.
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-{}/{}", total - 1, total);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .expect("body reads");
        assert_eq!(bytes.as_ref(), media_pattern(total).as_slice());
        assert_eq!(
            stub.requested_ranges(),
            vec!["bytes=0-524287", "bytes=524288-", "bytes=0-"]
        );

        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unprimed_video_streams_normally_and_stays_unprimed() {
        let total = 64 * 1024;
        let (port, stub) = spawn_stub_upstream(total, false).await;
        let (state, cache_dir) = primer_test_state(port);

        let response = stream_media(&state, "vid", &range_headers("bytes=0-"), true, None, None)
            .await
            .expect("stream responds");
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let expected_range = format!("bytes 0-{}/{}", total - 1, total);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            expected_range.as_str()
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body reads");
        assert_eq!(bytes.as_ref(), media_pattern(total).as_slice());
        assert_eq!(stub.hit_count(), 1);
        assert_eq!(stub.requested_ranges(), vec!["bytes=0-"]);

        // Streaming does not implicitly prime the cache.
        assert!(state.video_primer.lock().is_empty());

        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[test]
    fn upstream_validator_blocks_private_and_loopback_urls_by_default() {
        for bad in [
            "http://127.0.0.1:8080/stream",
            "https://127.0.0.1/stream",
            "https://10.0.0.1/stream",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/stream",
            "https://[::ffff:127.0.0.1]/stream",
            "https://localhost/stream",
            "http://googlevideo.com/stream",
        ] {
            let parsed = reqwest::Url::parse(bad).unwrap();
            assert!(
                validate_upstream_url(&parsed, None, false).is_err(),
                "{bad} must be blocked"
            );
        }
        let ok =
            reqwest::Url::parse("https://rr1---sn-a5mlrn7z.googlevideo.com/videoplayback").unwrap();
        assert!(validate_upstream_url(&ok, None, false).is_ok());
        let local_inv = reqwest::Url::parse("http://127.0.0.1:3000/videoplayback").unwrap();
        assert!(validate_upstream_url(&local_inv, Some("http://127.0.0.1:3000"), false).is_ok());
    }

    #[tokio::test]
    async fn serve_file_range_streams_multi_chunk_and_partial_windows_without_truncation() {
        let dir = std::env::temp_dir()
            .join("rytm-proxy-file-stream")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();

        let empty_path = dir.join("empty.opus");
        std::fs::write(&empty_path, []).unwrap();
        let empty_resp = serve_file_range(&empty_path, 0, "audio/ogg", None)
            .await
            .unwrap();
        assert_eq!(empty_resp.status(), StatusCode::OK);
        let empty_body = axum::body::to_bytes(empty_resp.into_body(), 1024)
            .await
            .unwrap();
        assert!(empty_body.is_empty());

        let total = 200 * 1024 + 317;
        let pattern = media_pattern(total);
        let audio_path = dir.join("track.opus");
        std::fs::write(&audio_path, &pattern).unwrap();

        let full_resp = serve_file_range(&audio_path, total as u64, "audio/ogg", None)
            .await
            .unwrap();
        assert_eq!(full_resp.status(), StatusCode::OK);
        let full_bytes = axum::body::to_bytes(full_resp.into_body(), total + 1024)
            .await
            .unwrap();
        assert_eq!(full_bytes.as_ref(), pattern.as_slice());

        let partial_resp = serve_file_range(
            &audio_path,
            total as u64,
            "audio/ogg",
            Some("bytes=50000-150000"),
        )
        .await
        .unwrap();
        assert_eq!(partial_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            partial_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            format!("bytes 50000-150000/{total}").as_str()
        );
        let partial_bytes = axum::body::to_bytes(partial_resp.into_body(), total)
            .await
            .unwrap();
        assert_eq!(partial_bytes.as_ref(), &pattern[50_000..=150_000]);

        let _ = std::fs::remove_dir_all(dir);
    }
}
