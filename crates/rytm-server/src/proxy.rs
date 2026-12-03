//! Streaming proxy for `/api/stream/audio/:id` and `/api/stream/video/:id`.
//!
//! Resolution order per request:
//!
//! 1. **Local cache hit (audio only):** serve the file straight from disk with full HTTP
//!    `Range` support (`206 Partial Content`, `Content-Range`, `Accept-Ranges: bytes`).
//! 2. **Cache miss:** resolve the upstream URL through the backend and stream it via
//!    `reqwest`, forwarding the client's `Range` header and passing through `206`/`200`
//!    status, `Content-Length` and `Content-Range`.
//! 3. **Write-through caching:** when proxying a *full* (non-range) audio stream whose size
//!    is at most [`MAX_CACHED_AUDIO_BYTES`] (64 MiB), the chunks forwarded to the client are
//!    simultaneously buffered and handed to `RytmBackend::store_cached_audio` once the
//!    upstream stream completes. Video is never cached.

use std::path::Path as StdPath;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde::Deserialize;

use crate::backend::{BackendError, RytmBackend, StreamResolution};
use crate::ServerState;

/// Audio streams up to this size are written through to the local cache.
pub const MAX_CACHED_AUDIO_BYTES: u64 = 64 * 1024 * 1024;

/// Chunk size used when streaming local files.
const READ_CHUNK: u64 = 256 * 1024;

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
fn format_content_type(mime_type: &str, codec: &str) -> String {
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

async fn send_upstream_request(
    http: &reqwest::Client,
    url: &str,
    id: &str,
    range_header: Option<&str>,
) -> Result<reqwest::Response, BackendError> {
    let mut request = http.get(url).header(header::ACCEPT_ENCODING, "identity");
    if let Some(range) = range_header {
        request = request.header(header::RANGE, range);
    }
    request
        .send()
        .await
        .map_err(|e| BackendError::Upstream(format!("upstream fetch for `{id}` failed: {e}")))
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

    // 1. Local cache hit for audio.
    if !is_video {
        if let Some(path) = state.backend.get_cached_audio_path(id.to_string()).await {
            if let Ok(metadata) = tokio::fs::metadata(&path).await {
                let mime = mime_for_path(&path);
                return serve_file_range(&path, metadata.len(), &mime, range_header.as_deref()).await;
            }
        }
    }

    // 2. Resolve and proxy upstream (with one-shot 403/410 self-healing).
    let mut resolution: StreamResolution = state
        .backend
        .resolve_stream_ex(id.to_string(), is_video, itag, max_height)
        .await?;
    if resolution.is_hls {
        return Ok(hls_not_implemented_response());
    }

    let mut upstream = send_upstream_request(
        &state.http,
        &resolution.url,
        id,
        range_header.as_deref(),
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
        resolution = state
            .backend
            .resolve_stream_ex(id.to_string(), is_video, itag, max_height)
            .await?;
        if resolution.is_hls {
            return Ok(hls_not_implemented_response());
        }
        upstream = send_upstream_request(
            &state.http,
            &resolution.url,
            id,
            range_header.as_deref(),
        )
        .await?;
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

    // 3. Write-through caching: only for full, un-ranged audio responses.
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
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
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
        let content_range =
            HeaderValue::from_str(&format!("bytes {start}-{end}/{len}"))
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

    futures_util::stream::unfold((file, remaining), |(mut file, mut remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let want = remaining.min(READ_CHUNK) as usize;
        let mut buffer = vec![0u8; want];
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(n) => {
                remaining -= n as u64;
                buffer.truncate(n);
                Some((Ok(Bytes::from(buffer)), (file, remaining)))
            }
            Err(err) => Some((Err(err), (file, remaining))),
        }
    })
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
        (Box::pin(upstream), backend, id, mime_type, Vec::new(), caching),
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
                        if let Err(err) = backend
                            .store_cached_audio(id, mime_type, buffer)
                            .await
                        {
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
