//! SponsorBlock (https://sponsor.ajay.app) client: fetch skip segments for a
//! video and pure helpers to look up the segment active at a position.

use std::time::Duration;

use rytm_core::SponsorSegment;
use serde::Deserialize;

use crate::error::{Result, ServiceError};

const SPONSORBLOCK_BASE: &str = "https://sponsor.ajay.app";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SPONSORBLOCK_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SPONSORBLOCK_ERROR_BYTES: usize = 64 * 1024;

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

/// HTTP client for the SponsorBlock community API.
pub struct SponsorBlockClient {
    http: reqwest::Client,
    base_url: String,
}

impl SponsorBlockClient {
    /// Wrap an existing `reqwest::Client` (shared with the rest of the app).
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: SPONSORBLOCK_BASE.to_string(),
        }
    }

    /// Point the client at a different SponsorBlock deployment (tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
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

        let url = build_skip_segments_url(&self.base_url, video_id, categories)?;
        let response = match self.http.get(&url).timeout(REQUEST_TIMEOUT).send().await {
            Ok(response) => response,
            Err(err) => return Err(ServiceError::Http(err)),
        };

        let status = response.status().as_u16();
        if status == 404 {
            return Ok(Vec::new());
        }
        if !(200..300).contains(&status) {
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
        parse_segments_json(&body)
    }
}

/// Build the `skipSegments` request URL with the categories JSON-encoded and
/// percent-escaped, e.g.
/// `.../api/skipSegments?videoID=dQw4&categories=%5B%22sponsor%22%5D`.
pub fn build_skip_segments_url(
    base_url: &str,
    video_id: &str,
    categories: &[String],
) -> Result<String> {
    let video_id = video_id.trim();
    let categories_json = serde_json::to_string(categories)?;
    Ok(format!(
        "{}/api/skipSegments?videoID={}&categories={}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(video_id),
        urlencoding::encode(&categories_json),
    ))
}

/// Parse the JSON array returned by `/api/skipSegments`, converting the
/// seconds-based segment windows into milliseconds.
pub fn parse_segments_json(body: &str) -> Result<Vec<SponsorSegment>> {
    let items: Vec<SkipSegmentDto> = serde_json::from_str(body)?;
    Ok(items.into_iter().map(to_segment).collect())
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

        assert_eq!(
            url,
            "https://sponsor.ajay.app/api/skipSegments?videoID=dQw4w9WgXcQ&categories=%5B%22sponsor%22%2C%22selfpromo%22%5D"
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
        let base = testutil::spawn(vec![(200, sample_body())]);

        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base.clone())
            .fetch_segments("vid", &[])
            .await
            .unwrap();

        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].start_ms, 11_230);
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
        assert_eq!(
            url,
            "https://sponsor.ajay.app/api/skipSegments?videoID=dQw4w9WgXcQ&categories=%5B%22sponsor%22%5D"
        );
    }

    #[tokio::test]
    async fn fetch_accepts_whitespace_padded_video_id() {
        let base = testutil::spawn(vec![(200, sample_body())]);
        let segments = SponsorBlockClient::new(reqwest::Client::new())
            .with_base_url(base)
            .fetch_segments("  vid \t", &[])
            .await
            .unwrap();
        assert_eq!(segments.len(), 3);
    }
}
