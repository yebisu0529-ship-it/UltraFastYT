//! Shared defensive helpers for InnerTube JSON walking and text normalisation.
//!
//! Everything here is deliberately panic-free: every accessor returns `Option`
//! and callers treat missing data as "skip this item".

use std::time::Duration;

use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::auth::YouTubeAuthSession;
use crate::error::{InnerTubeError, Result};

/// Browser-ish user agent used for the WEB / WEB_REMIX JSON clients.
pub(crate) const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Split a BCP-47-ish locale (`en-US`, `de`) into InnerTube `hl` / `gl` parts.
pub(crate) fn split_locale(locale: &str) -> (String, String) {
    let locale = locale.trim();
    if locale.is_empty() {
        return ("en".to_string(), "US".to_string());
    }
    match locale.split_once('-') {
        Some((lang, region)) if !region.trim().is_empty() => {
            (lang.to_string(), region.trim().to_uppercase())
        }
        _ => (locale.to_string(), "US".to_string()),
    }
}

/// Walk a path of keys (and numeric array indices) into `root`.
/// `"0"` indexes arrays; a missing key or index yields `None`, never a panic.
pub(crate) fn walk<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path {
        if let Some(arr) = cur.as_array() {
            let idx: usize = seg.parse().ok()?;
            cur = arr.get(idx)?;
        } else {
            cur = cur.get(*seg)?;
        }
    }
    Some(cur)
}

/// Recursively collect every object stored under one of `keys`, in document
/// order. This is intentionally shape-agnostic: InnerTube relocates renderers
/// between A/B tests, so hard-coded root paths break easily.
pub(crate) fn collect_by_keys<'a>(root: &'a Value, keys: &[&str], out: &mut Vec<&'a Value>) {
    match root {
        Value::Object(map) => {
            for (k, v) in map {
                if keys.contains(&k.as_str()) && v.is_object() {
                    out.push(v);
                }
                collect_by_keys(v, keys, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_by_keys(item, keys, out);
            }
        }
        _ => {}
    }
}

/// Join `runs` / `simpleText` / `text` / `content` text content into one plain string.
pub(crate) fn runs_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = v.get("text").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = v.get("content").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(runs) = v.get("runs").and_then(Value::as_array) {
        let mut out = String::new();
        for run in runs {
            if let Some(t) = run.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        return out;
    }
    String::new()
}

/// Coerce a JSON number-or-string into `u64` (InnerTube mixes both freely).
pub(crate) fn value_u64(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().and_then(|i| u64::try_from(i).ok()))
        .or_else(|| {
            v.as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f as u64)
        })
        .or_else(|| v.as_str()?.trim().parse::<u64>().ok())
}

/// Pick the highest-resolution thumbnail URL out of any common wrapper shape.
pub(crate) fn best_thumbnail_url(v: &Value) -> Option<String> {
    let arr = thumbnail_array(v)?;
    let best = arr
        .iter()
        .filter(|t| t.get("url").and_then(Value::as_str).is_some())
        .max_by_key(|t| t.get("width").and_then(value_u64).unwrap_or(0))?;
    best.get("url").and_then(Value::as_str).map(String::from)
}

fn thumbnail_array<'a>(v: &'a Value) -> Option<&'a Vec<Value>> {
    if let Some(a) = v.as_array() {
        return Some(a);
    }
    const PATHS: &[&[&str]] = &[
        &[
            "thumbnail",
            "musicThumbnailRenderer",
            "thumbnail",
            "thumbnails",
        ],
        &["thumbnail", "thumbnails"],
        &[
            "thumbnailRenderer",
            "musicThumbnailRenderer",
            "thumbnail",
            "thumbnails",
        ],
        &["thumbnails"],
    ];
    PATHS
        .iter()
        .find_map(|p| walk(v, p).and_then(Value::as_array))
}

/// Split `mime/type; codecs="a, b"` into `(mime, codec)`.
pub(crate) fn split_mime(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (String::new(), String::new());
    }
    let Some((base, rest)) = raw.split_once(';') else {
        return (raw.to_string(), String::new());
    };
    let base = base.trim().to_string();
    let codec = rest
        .split("codecs=")
        .nth(1)
        .map(|c| {
            c.trim()
                .trim_matches(|ch| ch == '"' || ch == ' ')
                .to_string()
        })
        .unwrap_or_default();
    (base, codec)
}

/// Parse `h:mm:ss` / `m:ss` clock text into milliseconds.
pub(crate) fn parse_hms_to_ms(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    if !parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let mut secs: u64 = 0;
    for p in parts {
        secs = secs.checked_mul(60)?.checked_add(p.parse::<u64>().ok()?)?;
    }
    secs.checked_mul(1000)
}

/// True for strings that are exactly a `m:ss` / `h:mm:ss` duration.
pub(crate) fn is_time_like(text: &str) -> bool {
    let text = text.trim();
    let parts = text.split(':').count();
    (2..=3).contains(&parts) && parse_hms_to_ms(text).is_some()
}

/// Maximum InnerTube JSON response body size (16 MiB).
pub(crate) const MAX_INNERTUBE_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn bounded_initial_capacity(content_length: Option<u64>, max_bytes: usize) -> usize {
    content_length
        .unwrap_or(16_384)
        .min(max_bytes as u64)
        .min(256 * 1024) as usize
}

pub(crate) async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<T> {
    let content_length = resp.content_length();
    if let Some(len) = content_length
        && len > max_bytes as u64
    {
        return Err(InnerTubeError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("innertube response Content-Length {len} exceeds {max_bytes} bytes"),
        )));
    }
    let mut buf = Vec::with_capacity(bounded_initial_capacity(content_length, max_bytes));
    while let Some(chunk) = resp.chunk().await? {
        if buf.len() + chunk.len() > max_bytes {
            return Err(InnerTubeError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("innertube response body exceeds {max_bytes} bytes"),
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&buf)?)
}

/// One shared InnerTube POST helper used by the music and youtube clients.
///
/// When `auth` holds a signed-in [`YouTubeAuthSession`] snapshot, the
/// `Cookie` / `Authorization` / `X-Goog-AuthUser` /
/// `X-Youtube-Bootstrap-Logged-In` headers are stamped onto the request for
/// the given `origin` before it is sent.
pub(crate) async fn innertube_post(
    http: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    headers: &HeaderMap,
    endpoint: &str,
    mut body: Value,
    context: Value,
    auth: Option<&YouTubeAuthSession>,
    origin: &str,
) -> Result<Value> {
    if let Some(obj) = body.as_object_mut() {
        obj.insert("context".to_string(), context);
    }
    let mut headers = headers.clone();
    if let Some(session) = auth {
        session.apply_auth_headers(&mut headers, origin);
    }
    let url = format!("{api_base}/{endpoint}?key={api_key}&prettyPrint=false");
    let cooldown_key = rytm_core::request_policy::cooldown_key_for_url(&url);
    if cooldown_key
        .as_deref()
        .and_then(|key| innertube_host_cooldown().remaining(key))
        .is_some()
    {
        return Err(InnerTubeError::HttpStatus(429));
    }
    let resp = http.post(url).headers(headers).json(&body).send().await?;
    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        if let Some(host) = cooldown_key.as_deref() {
            let explicit = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    rytm_core::request_policy::parse_retry_after(v, std::time::SystemTime::now())
                });
            if code == 429 || (code == 503 && explicit.is_some()) {
                innertube_host_cooldown().record_retry_after(
                    host,
                    explicit.unwrap_or(std::time::Duration::from_secs(5)),
                );
            }
        }
        return Err(InnerTubeError::HttpStatus(code));
    }
    read_bounded_json(resp, MAX_INNERTUBE_RESPONSE_BYTES).await
}

fn innertube_host_cooldown() -> &'static rytm_core::request_policy::HostCooldown {
    static COOLDOWN: std::sync::OnceLock<rytm_core::request_policy::HostCooldown> =
        std::sync::OnceLock::new();
    COOLDOWN.get_or_init(rytm_core::request_policy::HostCooldown::new)
}

/// Starts an HTTP client. With `loopback_only` it finds no host by its name, so it reaches the
/// servers of a test on this PC and nothing else. YouTube counts how often a connection asks.
pub fn http_client_builder(loopback_only: bool) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder()
        .pool_idle_timeout(Duration::from_secs(300))
        .tcp_keepalive(Duration::from_secs(45))
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_while_idle(true)
        .http2_adaptive_window(true);
    if loopback_only {
        builder
            .no_proxy()
            .dns_resolver(std::sync::Arc::new(NoNames))
    } else {
        builder
    }
}

pub(crate) fn build_innertube_http_client(loopback_only: bool) -> reqwest::Client {
    http_client_builder(loopback_only)
        .timeout(Duration::from_secs(20))
        .user_agent(DESKTOP_UA)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

struct NoNames;

impl reqwest::dns::Resolve for NoNames {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let refused = format!("{} is outside of this PC", name.as_str());
        Box::pin(async move { Err(refused.into()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_locale() {
        assert_eq!(split_locale("en-US"), ("en".to_string(), "US".to_string()));
        assert_eq!(split_locale("de-at"), ("de".to_string(), "AT".to_string()));
        assert_eq!(split_locale("en"), ("en".to_string(), "US".to_string()));
        assert_eq!(split_locale("  "), ("en".to_string(), "US".to_string()));
        assert_eq!(
            split_locale("ja-JP-x"),
            ("ja".to_string(), "JP-X".to_string())
        );
    }

    #[test]
    fn walks_paths_without_panicking() {
        let v = serde_json::json!({ "a": [ { "b": "x" } ], "n": 7 });
        assert_eq!(
            walk(&v, &["a", "0", "b"]).and_then(Value::as_str),
            Some("x")
        );
        assert_eq!(walk(&v, &["n"]).and_then(value_u64), Some(7));
        assert_eq!(walk(&v, &["a", "9"]), None);
        assert_eq!(walk(&v, &["missing"]), None);
        assert_eq!(walk(&v, &[]).is_some(), true);
    }

    #[test]
    fn joins_run_text() {
        let v = serde_json::json!({ "runs": [ { "text": "Hello " }, { "text": "world" } ] });
        assert_eq!(runs_text(&v), "Hello world");
        assert_eq!(
            runs_text(&serde_json::json!({ "simpleText": "3:45" })),
            "3:45"
        );
        assert_eq!(runs_text(&serde_json::json!("plain")), "plain");
        assert_eq!(runs_text(&serde_json::json!(null)), "");
    }

    #[test]
    fn coerces_numbers() {
        assert_eq!(value_u64(&serde_json::json!(129.0)), Some(129));
        assert_eq!(value_u64(&serde_json::json!("3400000")), Some(3_400_000));
        assert_eq!(value_u64(&serde_json::json!(-3)), None);
        assert_eq!(value_u64(&serde_json::json!(null)), None);
    }

    #[test]
    fn parses_hms_durations() {
        assert_eq!(parse_hms_to_ms("3:45"), Some(225_000));
        assert_eq!(parse_hms_to_ms("1:02:03"), Some(3_723_000));
        assert_eq!(parse_hms_to_ms("0:30"), Some(30_000));
        assert_eq!(parse_hms_to_ms("LIVE"), None);
        assert_eq!(parse_hms_to_ms(""), None);
        assert_eq!(parse_hms_to_ms("1:2:3:4"), None);
        assert_eq!(parse_hms_to_ms("12:34.5"), None);
        assert!(is_time_like("3:45"));
        assert!(!is_time_like("1,234 views"));
        assert!(!is_time_like("11"));
    }

    #[test]
    fn splits_mime() {
        assert_eq!(
            split_mime("audio/mp4; codecs=\"mp4a.40.2\""),
            ("audio/mp4".to_string(), "mp4a.40.2".to_string())
        );
        assert_eq!(
            split_mime("video/webm"),
            ("video/webm".to_string(), String::new())
        );
        assert_eq!(split_mime(""), (String::new(), String::new()));
    }

    #[test]
    fn read_bounded_json_rejects_oversized_responses() {
        use tokio::{
            io::{AsyncReadExt as _, AsyncWriteExt as _},
            net::TcpListener,
        };

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                // 1. Valid small JSON
                let (mut s1, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                let _ = s1.read(&mut buf).await;
                s1.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                )
                .await
                .unwrap();

                // 2. Oversized Content-Length
                let (mut s2, _) = listener.accept().await.unwrap();
                let _ = s2.read(&mut buf).await;
                s2.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 200\r\nConnection: close\r\n\r\n{}",
                )
                .await
                .unwrap();

                // 3. Oversized chunked stream
                let (mut s3, _) = listener.accept().await.unwrap();
                let _ = s3.read(&mut buf).await;
                s3.write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nA\r\n{\"a\":\"1234\r\nA\r\n56789012\"}\r\n0\r\n\r\n",
                )
                .await
                .unwrap();
            });

            let client = reqwest::Client::new();
            let ok_resp = client.get(format!("http://{addr}/1")).send().await.unwrap();
            let parsed: Value = read_bounded_json(ok_resp, 64).await.unwrap();
            assert_eq!(parsed["ok"], true);

            let cl_resp = client.get(format!("http://{addr}/2")).send().await.unwrap();
            assert!(read_bounded_json::<Value>(cl_resp, 64).await.is_err());

            let chunked_resp = client.get(format!("http://{addr}/3")).send().await.unwrap();
            assert!(read_bounded_json::<Value>(chunked_resp, 15).await.is_err());

            server.await.unwrap();
        });
    }

    #[test]
    fn bounded_initial_capacity_clamps_to_max_and_256k() {
        assert_eq!(
            bounded_initial_capacity(None, MAX_INNERTUBE_RESPONSE_BYTES),
            16_384
        );
        assert_eq!(bounded_initial_capacity(None, 64), 64);
        assert_eq!(
            bounded_initial_capacity(Some(0), MAX_INNERTUBE_RESPONSE_BYTES),
            0
        );
        assert_eq!(
            bounded_initial_capacity(Some(11), MAX_INNERTUBE_RESPONSE_BYTES),
            11
        );
        assert_eq!(
            bounded_initial_capacity(Some(1_000_000), MAX_INNERTUBE_RESPONSE_BYTES),
            256 * 1024
        );
        assert_eq!(
            bounded_initial_capacity(Some(1_000_000), 128 * 1024),
            128 * 1024
        );
    }

    #[test]
    fn http_client_builder_builds_in_both_modes() {
        assert!(http_client_builder(false).build().is_ok());
        assert!(http_client_builder(true).build().is_ok());
    }
}
