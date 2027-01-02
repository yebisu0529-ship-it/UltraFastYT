//! Typed parsing of YouTube / YouTube Music URLs and timestamp parameters.
//!
//! Supported forms:
//! - `youtube.com/watch?v=ID` (+ optional `list=` / `t=`)
//! - `youtu.be/ID`
//! - `music.youtube.com/watch?v=ID`
//! - `youtube.com/shorts/ID` (flagged as a short)
//! - `youtube.com/playlist?list=PL...`
//! - `youtube.com/channel/UC...` (and bare `UC...` ids)
//! - convenience: a bare 11-character video id
//!
//! Timestamps accept `90`, `90s`, `1m30s`, `1h2m3s`, `2m`, `1m30` and `1:30`
//! and are normalised to milliseconds.

use url::Url;

/// The parsed parts of a YouTube / YouTube Music URL.
///
/// Every field is optional; unexpected or non-YouTube URLs simply parse to the
/// empty default rather than erroring.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedUrl {
    /// 11-character video id, when the URL points at (or embeds) a video.
    pub video_id: Option<String>,
    /// Playlist id from `list=...` or a `/playlist` URL.
    pub playlist_id: Option<String>,
    /// `UC...` channel id, when the URL points at a channel.
    pub channel_id: Option<String>,
    /// True when the video id came from a `/shorts/` path.
    pub is_short: bool,
    /// Start position parsed from `t=` / `start=`.
    pub position_ms: Option<u64>,
}

impl ParsedUrl {
    /// Ignore implausible share-link offsets without losing an explicit seek to the start.
    pub fn playback_start_ms(&self) -> Option<u64> {
        self.position_ms.filter(|ms| *ms <= 24 * 60 * 60 * 1000)
    }

    /// True when nothing recognizable was found.
    pub fn is_empty(&self) -> bool {
        self.video_id.is_none() && self.playlist_id.is_none() && self.channel_id.is_none()
    }

    /// True when the URL identifies a playable video.
    pub fn has_video(&self) -> bool {
        self.video_id.is_some()
    }
}

/// True for canonical 11-character YouTube video ids.
pub fn is_video_id(s: &str) -> bool {
    s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// True for plausible playlist ids (`PL...`, `RD...`, `UU...`, `OL...`, `VL...`).
pub fn is_playlist_id(s: &str) -> bool {
    s.len() >= 10
        && (s.starts_with("PL")
            || s.starts_with("RD")
            || s.starts_with("OL")
            || s.starts_with("UU")
            || s.starts_with("VL")
            || s.starts_with("LL")
            || s.starts_with("FL"))
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// True for plausible `UC...` channel ids.
pub fn is_channel_id(s: &str) -> bool {
    s.starts_with("UC")
        && s.len() >= 20
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Parse a YouTube timestamp parameter (`90`, `1m30s`, `1h2m3s`, `1:30`, ...)
/// into milliseconds.
pub fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // `t=1:30` clock style also appears in the wild.
    if s.contains(':') {
        return crate::util::parse_hms_to_ms(s);
    }
    // Bare seconds: `t=90`.
    if s.chars().all(|c| c.is_ascii_digit()) {
        return s.parse::<u64>().ok().map(|sec| sec.saturating_mul(1000));
    }
    // Compound units: `1h2m3s`, `1m30s`, `2m`, `45s`, `1m30`.
    let mut total_ms: u64 = 0;
    let mut num = String::new();
    let mut matched = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
            continue;
        }
        let unit_ms = match ch.to_ascii_lowercase() {
            'h' => 3_600_000u64,
            'm' => 60_000,
            's' => 1_000,
            _ => return None,
        };
        let value: u64 = if num.is_empty() {
            return None;
        } else {
            num.parse().ok()?
        };
        total_ms = total_ms.saturating_add(value.saturating_mul(unit_ms));
        num.clear();
        matched = true;
    }
    if !num.is_empty() {
        // Trailing digits without a unit are seconds (`t=1m30`).
        total_ms = total_ms.saturating_add(num.parse::<u64>().ok()?.saturating_mul(1000));
        matched = true;
    }
    matched.then_some(total_ms)
}

/// Parse a raw YouTube / YouTube Music URL into typed parts.
///
/// Never panics and never errors: anything unrecognisable yields
/// [`ParsedUrl::default`].
pub fn parse_url(raw: &str) -> ParsedUrl {
    let mut out = ParsedUrl::default();
    let raw = raw.trim();
    if raw.is_empty() {
        return out;
    }

    // Bare-id conveniences.
    if is_video_id(raw) {
        out.video_id = Some(raw.to_string());
        return out;
    }
    if is_playlist_id(raw) {
        out.playlist_id = Some(raw.to_string());
        return out;
    }
    if is_channel_id(raw) {
        out.channel_id = Some(raw.to_string());
        return out;
    }

    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let Ok(url) = Url::parse(&with_scheme) else {
        return out;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return out;
    }

    let host = url.host_str().unwrap_or("").to_lowercase();
    let is_youtube = host == "youtu.be"
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com");
    if !is_youtube {
        return out;
    }

    let segments: Vec<String> = url
        .path_segments()
        .map(|s| s.map(|p| p.to_string()).collect())
        .unwrap_or_default();
    let first = segments.first().map(String::as_str).unwrap_or("");

    match first {
        "watch" => {
            if let Some(id) = query_param(&url, "v") {
                if is_video_id(&id) {
                    out.video_id = Some(id);
                }
            }
        }
        "shorts" => {
            if let Some(id) = segments.get(1).cloned() {
                if is_video_id(&id) {
                    out.video_id = Some(id);
                    out.is_short = true;
                }
            }
        }
        "live" | "embed" | "v" => {
            if let Some(id) = segments.get(1).cloned() {
                if is_video_id(&id) {
                    out.video_id = Some(id);
                }
            }
        }
        "channel" => {
            if let Some(id) = segments.get(1).cloned() {
                if is_channel_id(&id) {
                    out.channel_id = Some(id);
                }
            }
        }
        _ => {
            // youtu.be/ID (and any future single-segment form).
            if host == "youtu.be" {
                if let Some(id) = segments.first().cloned() {
                    if is_video_id(&id) {
                        out.video_id = Some(id);
                    }
                }
            }
        }
    }

    if let Some(list) = query_param(&url, "list") {
        if is_playlist_id(&list) {
            out.playlist_id = Some(list);
        }
    }

    let time_raw = query_param(&url, "t")
        .or_else(|| query_param(&url, "start"))
        .or_else(|| fragment_time_param(&url));
    if let Some(t) = time_raw {
        out.position_ms = parse_timestamp_ms(&t);
    }

    out
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v.to_string())
}

fn fragment_time_param(url: &Url) -> Option<String> {
    let frag = url.fragment()?;
    let frag = frag.strip_prefix('?').unwrap_or(frag);
    url::form_urlencoded::parse(frag.as_bytes())
        .find(|(k, v)| (k == "t" || k == "start") && !v.is_empty())
        .map(|(_, v)| v.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_watch_url() {
        let p = parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert!(!p.is_short);
        assert!(p.position_ms.is_none());
    }

    #[test]
    fn parses_music_watch_with_list_and_timestamp() {
        let p = parse_url("https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890ab&t=1m30s");
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(p.playlist_id.as_deref(), Some("PL1234567890ab"));
        assert_eq!(p.position_ms, Some(90_000));
    }

    #[test]
    fn parses_youtu_be_with_seconds() {
        let p = parse_url("https://youtu.be/dQw4w9WgXcQ?t=90");
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(p.position_ms, Some(90_000));
    }

    #[test]
    fn parses_shorts() {
        let p = parse_url("https://www.youtube.com/shorts/dQw4w9WgXcQ");
        assert!(p.is_short);
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
    }

    #[test]
    fn parses_embed_and_live() {
        assert_eq!(
            parse_url("https://www.youtube.com/embed/dQw4w9WgXcQ").video_id.as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            parse_url("https://www.youtube.com/live/dQw4w9WgXcQ").video_id.as_deref(),
            Some("dQw4w9WgXcQ")
        );
    }

    #[test]
    fn parses_playlist_url() {
        let p = parse_url("https://www.youtube.com/playlist?list=PL1234567890abcdef");
        assert_eq!(p.playlist_id.as_deref(), Some("PL1234567890abcdef"));
        assert!(p.video_id.is_none());
    }

    #[test]
    fn parses_channel_urls_and_bare_ids() {
        let p = parse_url("https://music.youtube.com/channel/UCuAXFkgcl1RQn6otC_SGg_w");
        assert_eq!(p.channel_id.as_deref(), Some("UCuAXFkgcl1RQn6otC_SGg_w"));

        let bare_channel = parse_url("UCuAXFkgcl1RQn6otC_SGg_w");
        assert_eq!(
            bare_channel.channel_id.as_deref(),
            Some("UCuAXFkgcl1RQn6otC_SGg_w")
        );

        let bare_video = parse_url("dQw4w9WgXcQ");
        assert_eq!(bare_video.video_id.as_deref(), Some("dQw4w9WgXcQ"));

        let bare_playlist = parse_url("RDdQw4w9WgXcQ1");
        assert_eq!(bare_playlist.playlist_id.as_deref(), Some("RDdQw4w9WgXcQ1"));
    }

    #[test]
    fn ignores_non_youtube_and_garbage() {
        assert!(parse_url("https://example.com/watch?v=dQw4w9WgXcQ")
            .video_id
            .is_none());
        assert!(parse_url("").is_empty());
        assert!(parse_url("::::").is_empty());
        assert!(parse_url("https://www.youtube.com/watch").video_id.is_none());
        assert!(parse_url("https://www.youtube.com/shorts/tooshort")
            .video_id
            .is_none());
    }

    #[test]
    fn handles_scheme_less_input() {
        let p = parse_url("youtu.be/dQw4w9WgXcQ");
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        let p = parse_url("music.youtube.com/watch?v=dQw4w9WgXcQ&t=2m");
        assert_eq!(p.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(p.position_ms, Some(120_000));
    }

    #[test]
    fn parses_timestamp_flavours() {
        assert_eq!(parse_timestamp_ms("90"), Some(90_000));
        assert_eq!(parse_timestamp_ms("90s"), Some(90_000));
        assert_eq!(parse_timestamp_ms("1m30s"), Some(90_000));
        assert_eq!(parse_timestamp_ms("1m30"), Some(90_000));
        assert_eq!(parse_timestamp_ms("2m"), Some(120_000));
        assert_eq!(parse_timestamp_ms("45s"), Some(45_000));
        assert_eq!(parse_timestamp_ms("1h2m3s"), Some(3_723_000));
        assert_eq!(parse_timestamp_ms("1H2M3S"), Some(3_723_000));
        assert_eq!(parse_timestamp_ms("1M30S"), Some(90_000));
        assert_eq!(parse_timestamp_ms("1:30"), Some(90_000));
        assert_eq!(parse_timestamp_ms(" 90 "), Some(90_000));
        assert_eq!(parse_timestamp_ms("abc"), None);
        assert_eq!(parse_timestamp_ms(""), None);
        assert_eq!(parse_timestamp_ms("s"), None);
        assert_eq!(parse_timestamp_ms("1x"), None);
    }

    #[test]
    fn rejects_non_http_schemes() {
        assert!(parse_url("javascript://youtube.com/%0aalert(1)?v=dQw4w9WgXcQ").is_empty());
        assert!(parse_url("ftp://youtube.com/watch?v=dQw4w9WgXcQ").is_empty());
        assert!(parse_url("file://youtube.com/watch?v=dQw4w9WgXcQ").is_empty());
    }

    #[test]
    fn parses_fragment_and_uppercase_timestamps() {
        let frag = parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=1m30s");
        assert_eq!(frag.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(frag.position_ms, Some(90_000));

        // Query timestamp takes precedence when both are present.
        let both = parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=15s#t=1m30s");
        assert_eq!(both.position_ms, Some(15_000));

        let upper = parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1M30S");
        assert_eq!(upper.position_ms, Some(90_000));
    }
}
