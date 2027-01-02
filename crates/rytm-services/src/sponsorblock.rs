//! SponsorBlock (https://sponsor.ajay.app) client: fetch skip segments for a
//! video and pure helpers to look up the segment active at a position.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rytm_core::SponsorSegment;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{Result, ServiceError};

const SPONSORBLOCK_BASE: &str = "https://sponsor.ajay.app";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SPONSORBLOCK_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SPONSORBLOCK_ERROR_BYTES: usize = 64 * 1024;
const SPONSORBLOCK_CACHE_CAPACITY: usize = 256;
const SPONSORBLOCK_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

/// One segment as sent by the `/api/skipSegments` endpoint.
#[derive(Debug, Deserialize)]
struct SkipSegmentDto {
    /// The API spells this field in all caps.
    #[serde(default, rename = "UUID")]
    uuid: String,
    #[serde(default)]
    category: String,
    #[serde(default, rename = "actionType")]
    action_type: String,
    /// `[start_seconds, end_seconds]`.
    #[serde(default)]
    segment: Vec<f64>,
}

/// One video bucket returned by the k-anonymous `/api/skipSegments/{hashPrefix}`
/// endpoint.
#[derive(Debug, Deserialize)]
struct VideoSegmentsBucketDto {
    #[serde(default, rename = "videoID")]
    video_id: String,
    #[serde(default)]
    segments: Vec<SkipSegmentDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SegmentCacheKey {
    video_id: String,
    sorted_categories: Vec<String>,
}

impl SegmentCacheKey {
    fn new(video_id: &str, categories: &[String]) -> Self {
        let mut sorted_categories = categories.to_vec();
        sorted_categories.sort_unstable();
        sorted_categories.dedup();
        Self {
            video_id: video_id.to_string(),
            sorted_categories,
        }
    }
}

struct SegmentCacheEntry {
    segments: Vec<SponsorSegment>,
    expires_at: Instant,
    last_used: u64,
}

struct SegmentLruCache {
    entries: HashMap<SegmentCacheKey, SegmentCacheEntry>,
    clock: u64,
}

impl SegmentLruCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }

    fn get(&mut self, key: &SegmentCacheKey, now: Instant) -> Option<Vec<SponsorSegment>> {
        if self
            .entries
            .get(key)
            .is_some_and(|entry| now >= entry.expires_at)
        {
            self.entries.remove(key);
            return None;
        }
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.last_used = self.clock;
        Some(entry.segments.clone())
    }

    fn insert(
        &mut self,
        key: SegmentCacheKey,
        segments: Vec<SponsorSegment>,
        ttl: Duration,
        now: Instant,
    ) {
        let expires_at = now + ttl;
        self.clock = self.clock.wrapping_add(1);
        let last_used = self.clock;

        if let Some(existing) = self.entries.get_mut(&key) {
            existing.segments = segments;
            existing.expires_at = expires_at;
            existing.last_used = last_used;
            return;
        }

        if self.entries.len() >= SPONSORBLOCK_CACHE_CAPACITY {
            self.entries.retain(|_, entry| now < entry.expires_at);
        }
        if self.entries.len() >= SPONSORBLOCK_CACHE_CAPACITY
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }

        self.entries.insert(
            key,
            SegmentCacheEntry {
                segments,
                expires_at,
                last_used,
            },
        );
    }
}

/// Client for the SponsorBlock community API.
#[derive(Clone)]
pub struct SponsorBlockClient {
    http: reqwest::Client,
    base_url: String,
    cooldown: Arc<crate::request_policy::HostCooldown>,
    cache: Arc<Mutex<SegmentLruCache>>,
}

impl SponsorBlockClient {
    /// Wrap an existing `reqwest::Client` (shared with the rest of the app).
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: SPONSORBLOCK_BASE.to_string(),
            cooldown: Arc::new(crate::request_policy::HostCooldown::new()),
            cache: Arc::new(Mutex::new(SegmentLruCache::new())),
        }
    }

    /// Point the client at a different SponsorBlock deployment (tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        let next = base_url.into().trim_end_matches('/').to_string();
        if self.base_url != next {
            self.base_url = next;
            self.cache = Arc::new(Mutex::new(SegmentLruCache::new()));
        }
        self
    }

    fn get_cached(&self, key: &SegmentCacheKey) -> Option<Vec<SponsorSegment>> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(key, Instant::now())
    }

    fn put_cached(&self, key: SegmentCacheKey, segments: Vec<SponsorSegment>) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(key, segments, SPONSORBLOCK_CACHE_TTL, Instant::now());
    }

    /// Fetch skip segments for a video.
    ///
    /// A `404` from the API means "no segments submitted for this video" and
    /// is reported as an empty vec — not an error. An empty `video_id` also
    /// short-circuits to an empty vec. Unexpected statuses (5xx, 403, ...)
    /// surface as [`ServiceError::Status`]; transport failures as
    /// [`ServiceError::Http`].
    pub async fn fetch_segments(
        &self,
        video_id: &str,
        categories: &[String],
    ) -> Result<Vec<SponsorSegment>> {
        let video_id = video_id.trim();
        if video_id.is_empty() {
            tracing::trace!("sponsorblock: empty video id, skipping lookup");
            return Ok(Vec::new());
        }

        let cache_key = SegmentCacheKey::new(video_id, categories);
        if let Some(cached) = self.get_cached(&cache_key) {
            return Ok(cached);
        }

        let url = build_skip_segments_url(&self.base_url, video_id, categories)?;
        let cooldown_key = crate::request_policy::cooldown_key_for_url(&url);
        if cooldown_key
            .as_deref()
            .and_then(|key| self.cooldown.remaining(key))
            .is_some()
        {
            tracing::debug!("sponsorblock skipped during Retry-After cooldown");
            return Ok(Vec::new());
        }

        let response = match self.http.get(&url).timeout(REQUEST_TIMEOUT).send().await {
            Ok(response) => response,
            Err(err) => return Err(ServiceError::Http(err)),
        };

        let status = response.status().as_u16();
        if status == 404 {
            self.put_cached(cache_key, Vec::new());
            return Ok(Vec::new());
        }
        if !(200..300).contains(&status) {
            if let Some(host) = cooldown_key.as_deref() {
                let explicit = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| {
                        crate::request_policy::parse_retry_after(v, std::time::SystemTime::now())
                    });
                if status == 429 || (status == 503 && explicit.is_some()) {
                    self.cooldown.record_retry_after(
                        host,
                        explicit.unwrap_or(std::time::Duration::from_secs(5)),
                    );
                }
            }
            let body = crate::lyrics::read_bounded_text(response, MAX_SPONSORBLOCK_ERROR_BYTES)
                .await
                .unwrap_or_default();
            return Err(ServiceError::Status {
                status,
                body: truncate_body(&body),
            });
        }

        let body =
            crate::lyrics::read_bounded_text(response, MAX_SPONSORBLOCK_RESPONSE_BYTES).await?;
        let segments = parse_hash_segments_json(&body, video_id)?;
        self.put_cached(cache_key, segments.clone());
        Ok(segments)
    }
}

/// Compute the 4-character lowercase SHA-256 hex prefix of `video_id` used for
/// k-anonymous SponsorBlock lookups.
pub fn video_id_hash_prefix(video_id: &str) -> String {
    let digest = Sha256::digest(video_id.trim().as_bytes());
    format!("{:02x}{:02x}", digest[0], digest[1])
}

/// Build the k-anonymous `skipSegments/{sha256Prefix}` request URL with
/// JSON-encoded categories, e.g.
/// `.../api/skipSegments/a1b2?categories=%5B%22sponsor%22%5D`.
pub fn build_skip_segments_url(
    base_url: &str,
    video_id: &str,
    categories: &[String],
) -> Result<String> {
    let prefix = video_id_hash_prefix(video_id);
    let categories_json = serde_json::to_string(categories)?;
    Ok(format!(
        "{}/api/skipSegments/{}?categories={}",
        base_url.trim_end_matches('/'),
        prefix,
        urlencoding::encode(&categories_json),
    ))
}

/// Parse the JSON array returned by `/api/skipSegments` for a single video,
/// converting seconds-based segment windows into milliseconds.
pub fn parse_segments_json(body: &str) -> Result<Vec<SponsorSegment>> {
    let items: Vec<SkipSegmentDto> = serde_json::from_str(body)?;
    Ok(items.into_iter().map(to_segment).collect())
}

/// Parse the k-anonymous `/api/skipSegments/{hashPrefix}` bucket array and
/// extract only the segments belonging to `video_id`.
pub fn parse_hash_segments_json(body: &str, video_id: &str) -> Result<Vec<SponsorSegment>> {
    let target = video_id.trim();
    if target.is_empty() {
        return Ok(Vec::new());
    }
    let buckets: Vec<VideoSegmentsBucketDto> = serde_json::from_str(body)?;
    Ok(buckets
        .into_iter()
        .filter(|bucket| bucket.video_id == target)
        .flat_map(|bucket| bucket.segments.into_iter().map(to_segment))
        .collect())
}

fn is_skippable(segment: &SponsorSegment) -> bool {
    segment.action_type.is_empty() || segment.action_type.eq_ignore_ascii_case("skip")
}

/// Pure lookup: the skippable segment whose `[start_ms, end_ms)` window contains
/// `position_ms`. On overlaps the earliest-starting segment wins. `None`
/// outside every skippable window (or for an empty slice).
pub fn find_active_segment<'a>(
    segments: &'a [SponsorSegment],
    position_ms: u64,
) -> Option<&'a SponsorSegment> {
    segments
        .iter()
        .filter(|segment| {
            is_skippable(segment) && position_ms >= segment.start_ms && position_ms < segment.end_ms
        })
        .min_by_key(|segment| segment.start_ms)
}

/// Resolve the effective skip destination for `position_ms`, extending across
/// overlapping or abutting skippable segments until a fixed point.
pub fn skip_target_ms(segments: &[SponsorSegment], position_ms: u64) -> Option<u64> {
    let mut target = segments
        .iter()
        .filter(|segment| {
            is_skippable(segment) && position_ms >= segment.start_ms && position_ms < segment.end_ms
        })
        .map(|segment| segment.end_ms)
        .max()?;

    loop {
        let next = segments
            .iter()
            .filter(|segment| {
                is_skippable(segment) && segment.start_ms <= target && segment.end_ms > target
            })
            .map(|segment| segment.end_ms)
            .max();
        match next {
            Some(extended) if extended > target => target = extended,
            _ => return Some(target),
        }
    }
}

fn to_segment(dto: SkipSegmentDto) -> SponsorSegment {
    let start_ms = seconds_to_ms(dto.segment.first().copied().unwrap_or(0.0));
    let end_ms = seconds_to_ms(dto.segment.get(1).copied().unwrap_or(0.0)).max(start_ms);
    SponsorSegment {
        uuid: dto.uuid,
        category: dto.category,
        start_ms,
        end_ms,
        action_type: dto.action_type,
    }
}

fn seconds_to_ms(seconds: f64) -> u64 {
    if !seconds.is_finite() || seconds <= 0.0 {
        0
    } else {
        (seconds * 1000.0).round() as u64
    }
}

fn truncate_body(body: &str) -> String {
    body.chars().take(256).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn sample_body() -> String {
        serde_json::json!([
            {
                "category": "sponsor",
                "actionType": "skip",
                "segment": [11.23, 21.32],
                "UUID": "abc-1",
                "videoDuration": 212.32,
                "locked": 1
            },
            {
                "category": "music_offtopic",
                "actionType": "skip",
                "segment": [100.0, 140.5],
                "UUID": "def-2"
            },
            {
                "category": "chapter",
                "actionType": "chapter",
                "segment": [0.0, 8.0],
                "UUID": "ghi-3"
            }
        ])
        .to_string()
    }

    fn sample_hash_bucket(video_id: &str) -> String {
        serde_json::json!([
            {
                "videoID": "other-id",
                "segments": [
                    {
                        "category": "sponsor",
                        "actionType": "skip",
                        "segment": [1.0, 2.0],
                        "UUID": "other-1"
                    }
                ]
            },
            {
                "videoID": video_id,
                "segments": serde_json::from_str::<serde_json::Value>(&sample_body()).unwrap()
            }
        ])
        .to_string()
    }

    fn seg(uuid: &str, start_ms: u64, end_ms: u64) -> SponsorSegment {
        SponsorSegment {
            uuid: uuid.to_string(),
            category: "sponsor".to_string(),
            start_ms,
            end_ms,
            action_type: "skip".to_string(),
        }
    }

    #[test]
    fn parses_segments_json() {
        let segments = parse_segments_json(&sample_body()).unwrap();

        assert_eq!(segments.len(), 3);

        assert_eq!(segments[0].uuid, "abc-1");
        assert_eq!(segments[0].category, "sponsor");
        assert_eq!(segments[0].action_type, "skip");
        assert_eq!(segments[0].start_ms, 11_230);
        assert_eq!(segments[0].end_ms, 21_320);

        assert_eq!(segments[1].uuid, "def-2");
        assert_eq!(segments[1].category, "music_offtopic");
        assert_eq!(segments[1].start_ms, 100_000);
        assert_eq!(segments[1].end_ms, 140_500);

        assert_eq!(segments[2].category, "chapter");
        assert_eq!(segments[2].action_type, "chapter");
        assert_eq!(segments[2].start_ms, 0);
        assert_eq!(segments[2].end_ms, 8_000);
    }

    #[test]
    fn parses_malformed_input_as_error() {
        assert!(parse_segments_json("not json").is_err());
        assert!(parse_segments_json("{\"oops\":true}").is_err());
    }

    #[test]
    fn segment_lookup_respects_half_open_window() {
        let segments = parse_segments_json(&sample_body()).unwrap();

        assert!(find_active_segment(&segments, 500).is_none());
        assert_eq!(
            find_active_segment(&segments, 11_500).map(|s| s.category.as_str()),
            Some("sponsor")
        );
        assert!(find_active_segment(&segments, 21_320).is_none()); // end is exclusive
        assert_eq!(
            find_active_segment(&segments, 120_000).map(|s| s.category.as_str()),
            Some("music_offtopic")
        );
        assert!(find_active_segment(&segments, 999_999).is_none());
        assert!(find_active_segment(&[], 100).is_none());
    }

    #[test]
    fn overlap_prefers_earliest_start() {
        let segments = vec![seg("late", 10_000, 20_000), seg("early", 5_000, 12_000)];
        assert_eq!(
            find_active_segment(&segments, 11_000).map(|s| s.uuid.as_str()),
            Some("early")
        );
    }

    #[test]
    fn builds_encoded_url() {
        let url = build_skip_segments_url(
            "https://sponsor.ajay.app/",
            "dQw4w9WgXcQ",
            &["sponsor".to_string(), "selfpromo".to_string()],
        )
        .unwrap();

        let prefix = video_id_hash_prefix("dQw4w9WgXcQ");
        assert_eq!(prefix.len(), 4);
        assert!(!url.contains("dQw4w9WgXcQ"));
        assert_eq!(
            url,
            format!(
                "https://sponsor.ajay.app/api/skipSegments/{prefix}?categories=%5B%22sponsor%22%2C%22selfpromo%22%5D"
            )
        );
    }

    #[tokio::test]
    async fn fetch_returns_empty_on_404() {
        let base = testutil::spawn(vec![(404, String::new())]);

        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base.clone())
            .fetch_segments("vid", &["sponsor".to_string()])
            .await
            .unwrap();

        assert!(segments.is_empty());
    }

    #[tokio::test]
    async fn fetch_returns_empty_for_blank_video_id() {
        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url("http://127.0.0.1:1") // never contacted
            .fetch_segments("  ", &[])
            .await
            .unwrap();
        assert!(segments.is_empty());
    }

    #[tokio::test]
    async fn fetch_parses_segments() {
        let base = testutil::spawn(vec![(200, sample_hash_bucket("vid"))]);

        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base.clone())
            .fetch_segments("vid", &[])
            .await
            .unwrap();

        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].start_ms, 11_230);
    }

    #[tokio::test]
    async fn fetch_ignores_bucket_without_requested_video_id_and_rejects_oversized_reply() {
        let miss_body = serde_json::json!([
            {
                "videoID": "different-video",
                "segments": [
                    { "category": "sponsor", "actionType": "skip", "segment": [0.0, 5.0], "UUID": "x" }
                ]
            }
        ])
        .to_string();
        let base = testutil::spawn(vec![(200, miss_body)]);
        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base)
            .fetch_segments("vid", &[])
            .await
            .unwrap();
        assert!(segments.is_empty());

        let pad = "a".repeat(MAX_SPONSORBLOCK_RESPONSE_BYTES + 64);
        let oversized_body = format!(r#"[{{"videoID":"vid","segments":[],"extra":"{pad}"}}]"#);
        let base_big = testutil::spawn(vec![(200, oversized_body)]);
        assert!(
            SponsorBlockClient::new(reqwest::Client::new())
                .with_base_url(base_big)
                .fetch_segments("vid", &[])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn fetch_surfaces_unexpected_status() {
        let base = testutil::spawn(vec![(500, "boom".to_string())]);

        let err = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base.clone())
            .fetch_segments("vid", &[])
            .await
            .unwrap_err();

        match err {
            ServiceError::Status { status, body } => {
                assert_eq!(status, 500);
                assert_eq!(body, "boom");
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    fn seg_with_action(
        uuid: &str,
        start_ms: u64,
        end_ms: u64,
        action_type: &str,
    ) -> SponsorSegment {
        SponsorSegment {
            uuid: uuid.to_string(),
            category: "sponsor".to_string(),
            start_ms,
            end_ms,
            action_type: action_type.to_string(),
        }
    }

    #[test]
    fn non_skip_action_types_never_trigger_skip() {
        let segments = vec![
            seg_with_action("m", 1_000, 2_000, "mute"),
            seg_with_action("c", 2_000, 3_000, "chapter"),
            seg_with_action("f", 3_000, 4_000, "full"),
            seg_with_action("p", 4_000, 5_000, "poi"),
            seg_with_action("empty-action", 5_000, 6_000, ""),
            seg_with_action("upper-skip", 6_000, 7_000, "Skip"),
        ];

        assert!(find_active_segment(&segments, 1_500).is_none());
        assert!(find_active_segment(&segments, 2_500).is_none());
        assert!(find_active_segment(&segments, 3_500).is_none());
        assert!(find_active_segment(&segments, 4_500).is_none());
        assert!(skip_target_ms(&segments, 1_500).is_none());
        assert!(skip_target_ms(&segments, 2_500).is_none());
        assert!(skip_target_ms(&segments, 3_500).is_none());
        assert!(skip_target_ms(&segments, 4_500).is_none());

        assert_eq!(
            find_active_segment(&segments, 5_500).map(|s| s.uuid.as_str()),
            Some("empty-action")
        );
        assert_eq!(skip_target_ms(&segments, 5_500), Some(7_000));
    }

    #[test]
    fn skip_target_ms_chains_overlapping_and_abutting_segments() {
        let segments = vec![
            seg("third", 20_000, 25_000),
            seg("second", 15_000, 20_000),
            seg("first", 10_000, 16_000),
            seg_with_action("mute-tail", 24_000, 30_000, "mute"),
            seg("disjoint", 40_000, 45_000),
        ];

        assert_eq!(skip_target_ms(&segments, 9_999), None);
        assert_eq!(skip_target_ms(&segments, 10_000), Some(25_000));
        assert_eq!(skip_target_ms(&segments, 15_500), Some(25_000));
        assert_eq!(skip_target_ms(&segments, 25_000), None);
        assert_eq!(skip_target_ms(&segments, 42_000), Some(45_000));
    }

    #[test]
    fn trims_whitespace_padded_video_id_in_url_and_fetch() {
        let url = build_skip_segments_url(
            "https://sponsor.ajay.app",
            "  dQw4w9WgXcQ \n",
            &["sponsor".to_string()],
        )
        .unwrap();
        let prefix = video_id_hash_prefix("dQw4w9WgXcQ");
        assert_eq!(
            url,
            format!(
                "https://sponsor.ajay.app/api/skipSegments/{prefix}?categories=%5B%22sponsor%22%5D"
            )
        );
    }

    #[tokio::test]
    async fn fetch_accepts_whitespace_padded_video_id() {
        let base = testutil::spawn(vec![(200, sample_hash_bucket("vid"))]);
        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base)
            .fetch_segments("  vid \t", &[])
            .await
            .unwrap();
        assert_eq!(segments.len(), 3);
    }

    #[tokio::test]
    async fn repeat_lookups_hit_zero_http_requests_including_404_and_never_cache_errors() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&requests);

        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let idx = server_requests.fetch_add(1, Ordering::SeqCst);
                let mut buf = Vec::with_capacity(512);
                let mut chunk = [0u8; 512];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 4096 {
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let (status, body) = match idx {
                    0 => ("200 OK", sample_hash_bucket("vid-hit")),
                    1 => ("404 Not Found", String::new()),
                    2 => ("500 Internal Server Error", "transient".to_string()),
                    _ => ("200 OK", sample_hash_bucket("vid-err")),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let client =
            SponsorBlockClient::new(reqwest::Client::new()).with_base_url(format!("http://{addr}"));
        let cats_a = vec!["sponsor".to_string(), "selfpromo".to_string()];
        let cats_b = vec!["selfpromo".to_string(), "sponsor".to_string()];

        let segs1 = client.fetch_segments("vid-hit", &cats_a).await.unwrap();
        assert_eq!(segs1.len(), 3);
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        let segs2 = client
            .clone()
            .fetch_segments("  vid-hit  ", &cats_b)
            .await
            .unwrap();
        assert_eq!(segs2.len(), 3);
        assert_eq!(segs2[0].uuid, segs1[0].uuid);
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        let miss1 = client.fetch_segments("vid-404", &cats_a).await.unwrap();
        assert!(miss1.is_empty());
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        let miss2 = client.fetch_segments("vid-404", &cats_b).await.unwrap();
        assert!(miss2.is_empty());
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        assert!(client.fetch_segments("vid-err", &cats_a).await.is_err());
        assert_eq!(requests.load(Ordering::SeqCst), 3);

        let recovered = client.fetch_segments("vid-err", &cats_a).await.unwrap();
        assert_eq!(recovered.len(), 3);
        assert_eq!(requests.load(Ordering::SeqCst), 4);

        server.abort();

        let mut cache = SegmentLruCache::new();
        let t0 = Instant::now();
        let k = SegmentCacheKey::new("v", &cats_a);
        cache.insert(
            k.clone(),
            vec![seg("u1", 0, 1_000)],
            SPONSORBLOCK_CACHE_TTL,
            t0,
        );
        assert!(
            cache
                .get(&k, t0 + Duration::from_secs(15 * 60 - 1))
                .is_some()
        );
        assert!(cache.get(&k, t0 + SPONSORBLOCK_CACHE_TTL).is_none());

        for idx in 0..(SPONSORBLOCK_CACHE_CAPACITY + 5) {
            cache.insert(
                SegmentCacheKey::new(&format!("v-{idx}"), &cats_a),
                Vec::new(),
                SPONSORBLOCK_CACHE_TTL,
                t0,
            );
            assert!(cache.entries.len() <= SPONSORBLOCK_CACHE_CAPACITY);
        }
        assert_eq!(cache.entries.len(), SPONSORBLOCK_CACHE_CAPACITY);
    }
}
