//! Recognises official YouTube and YouTube Music links typed or pasted into a search box.
//!
//! A query is parsed once, here, into a [`LinkQuery`]. Everything past this boundary sees only a
//! bare video id, a start time or a playlist id, so tracking parameters and unsupported links
//! never reach playback or the remote search providers.

use rytm_core::AppAxis;
use rytm_server::PlayRequest;
use url::Url;

/// The site a link was shared from. It decides which playback choice is listed first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Home {
    Music,
    Video,
}

/// One video behind an official link. `id` is the bare 11-character id in its original case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VideoLink {
    pub(super) id: String,
    pub(super) position_ms: Option<u64>,
    pub(super) home: Home,
}

impl VideoLink {
    /// Playback choices in display order. The site the link came from comes first, and music is
    /// the only choice while video playback is switched off.
    pub(super) fn axes(&self, video_enabled: bool) -> &'static [AppAxis] {
        match (self.home, video_enabled) {
            (_, false) => &[AppAxis::Music],
            (Home::Music, true) => &[AppAxis::Music, AppAxis::YouTube],
            (Home::Video, true) => &[AppAxis::YouTube, AppAxis::Music],
        }
    }

    /// The backend request. The id is bare, and the axis and start time are always explicit.
    pub(super) fn request(&self, axis: AppAxis) -> PlayRequest {
        PlayRequest {
            video_id: Some(self.id.clone()),
            axis: Some(axis),
            position_ms: self.position_ms,
            ..Default::default()
        }
    }
}

/// Why link-shaped text cannot be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unsupported {
    /// Not a YouTube or YouTube Music web link at all.
    Unrelated,
    /// An official link with no video or playlist to play, such as a channel, a results page
    /// or a damaged id.
    NoMedia,
}

/// What a search box query means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LinkQuery {
    /// Plain keywords for the normal search.
    Keywords,
    Video(VideoLink),
    /// A playlist link that names no video.
    Playlist(String),
    Unsupported(Unsupported),
}

impl LinkQuery {
    pub(super) fn is_keywords(&self) -> bool {
        matches!(self, Self::Keywords)
    }
}

pub(super) fn classify(query: &str) -> LinkQuery {
    let text = unwrapped(query.trim());
    if !is_link_shaped(text) {
        return LinkQuery::Keywords;
    }
    let Some(home) = official_home(text) else {
        return LinkQuery::Unsupported(Unsupported::Unrelated);
    };
    let parsed = rytm_innertube::parse_url(text);
    let position_ms = parsed.playback_start_ms();
    if let Some(id) = parsed.video_id {
        return LinkQuery::Video(VideoLink {
            id,
            position_ms,
            home,
        });
    }
    match parsed.playlist_id {
        Some(id) => LinkQuery::Playlist(id),
        None => LinkQuery::Unsupported(Unsupported::NoMedia),
    }
}

/// Chat apps often hand a link over as `<link>` or in quotes.
fn unwrapped(text: &str) -> &str {
    [('<', '>'), ('"', '"'), ('\'', '\'')]
        .into_iter()
        .find_map(|(open, close)| text.strip_prefix(open)?.strip_suffix(close))
        .map_or(text, str::trim)
}

/// Text that starts with `scheme://`, or that is an official host followed by a path. Bare ids
/// and host names stay ordinary keywords.
fn is_link_shaped(text: &str) -> bool {
    has_scheme(text) || is_schemeless_official(text)
}

fn has_scheme(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_schemeless_official(text: &str) -> bool {
    if text.contains(char::is_whitespace) {
        return false;
    }
    let host_end = text.find(['/', '?', '#']).unwrap_or(text.len());
    text[host_end..].starts_with('/') && home_of_host(&text[..host_end]).is_some()
}

/// The site of an http(s) link with an official host, no credentials and no custom port.
fn official_home(text: &str) -> Option<Home> {
    let url = if has_scheme(text) {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    }
    .ok()?;
    let plain = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none();
    home_of_host(url.host_str()?).filter(|_| plain)
}

/// The same hosts `rytm_innertube::parse_url` accepts.
fn home_of_host(host: &str) -> Option<Home> {
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "music.youtube.com" => Some(Home::Music),
        "youtu.be" | "youtube.com" | "youtube-nocookie.com" => Some(Home::Video),
        other if other.ends_with(".youtube.com") || other.ends_with(".youtube-nocookie.com") => {
            Some(Home::Video)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dQw4w9WgXcQ";
    const MIXED_CASE_ID: &str = "AbC-dEf_123";

    fn video(text: &str) -> VideoLink {
        match classify(text) {
            LinkQuery::Video(link) => link,
            other => panic!("expected a video link for {text:?}, got {other:?}"),
        }
    }

    fn start(text: &str) -> Option<u64> {
        video(text).position_ms
    }

    #[test]
    fn official_links_resolve_to_a_bare_id_and_their_home_site() {
        let video_home = [
            format!("https://www.youtube.com/watch?v={ID}"),
            format!("https://youtube.com/watch?v={ID}&feature=share"),
            format!("https://m.youtube.com/watch?v={ID}"),
            format!("http://www.youtube.com/watch?v={ID}"),
            format!("https://youtu.be/{ID}"),
            format!("https://youtu.be/{ID}/"),
            format!("https://www.youtube.com/shorts/{ID}"),
            format!("https://www.youtube.com/embed/{ID}"),
            format!("https://www.youtube-nocookie.com/embed/{ID}"),
            format!("https://www.youtube.com/live/{ID}"),
            format!("https://www.youtube.com/v/{ID}"),
            format!("youtu.be/{ID}"),
            format!("www.youtube.com/watch?v={ID}"),
        ];
        for text in video_home {
            let link = video(&text);
            assert_eq!(link.id, ID, "{text}");
            assert_eq!(link.home, Home::Video, "{text}");
        }
        for text in [
            format!("https://music.youtube.com/watch?v={ID}"),
            format!("music.youtube.com/watch?v={ID}&si=abc"),
        ] {
            let link = video(&text);
            assert_eq!(link.id, ID, "{text}");
            assert_eq!(link.home, Home::Music, "{text}");
        }
    }

    #[test]
    fn the_id_keeps_its_case_and_the_scheme_and_host_may_be_upper_case() {
        let link = video(&format!(
            "HTTPS://WWW.YOUTUBE.COM/watch?v={MIXED_CASE_ID}&t=5"
        ));
        assert_eq!(link.id, MIXED_CASE_ID);
        assert_eq!(link.position_ms, Some(5_000));
        assert_eq!(
            video(&format!("YouTu.be/{MIXED_CASE_ID}")).id,
            MIXED_CASE_ID
        );
        assert_eq!(video(&format!("  https://youtu.be/{ID}\r\n")).id, ID);
    }

    #[test]
    fn links_wrapped_by_chat_apps_are_still_links() {
        for text in [
            format!("<https://youtu.be/{ID}?si=abc&t=83>"),
            format!("\"https://youtu.be/{ID}?t=83\""),
            format!("'youtu.be/{ID}?t=83'"),
            format!(" < https://youtu.be/{ID}?t=83 > "),
        ] {
            let link = video(&text);
            assert_eq!(link.id, ID, "{text}");
            assert_eq!(link.position_ms, Some(83_000), "{text}");
        }
        assert_eq!(
            classify("<https://example.com/watch>"),
            LinkQuery::Unsupported(Unsupported::Unrelated)
        );
        for text in ["\"lofi hip hop\"", "<>", "'", "<lofi>"] {
            assert!(classify(text).is_keywords(), "{text}");
        }
    }

    #[test]
    fn start_time_comes_from_t_start_and_the_fragment() {
        let cases = [
            (format!("https://youtu.be/{ID}?t=83"), Some(83_000)),
            (format!("https://youtu.be/{ID}?t=83s"), Some(83_000)),
            (
                format!("https://youtu.be/{ID}?si=TRACK&t=1m23s"),
                Some(83_000),
            ),
            (format!("https://youtu.be/{ID}?t=1h2m3s"), Some(3_723_000)),
            (format!("https://youtu.be/{ID}?t=1:23"), Some(83_000)),
            (
                format!("https://www.youtube.com/embed/{ID}?start=83"),
                Some(83_000),
            ),
            (
                format!("https://www.youtube.com/watch?v={ID}#t=83"),
                Some(83_000),
            ),
            (
                format!("https://www.youtube.com/watch?v={ID}#t=1m23s"),
                Some(83_000),
            ),
            (
                format!("https://www.youtube.com/watch?v={ID}&t=15s#t=1m30s"),
                Some(15_000),
            ),
            (format!("https://www.youtube.com/watch?v={ID}"), None),
            (format!("https://www.youtube.com/watch?v={ID}&t=0"), Some(0)),
            (format!("https://www.youtube.com/watch?v={ID}&t=soon"), None),
            (
                format!("https://www.youtube.com/watch?v={ID}&t=99999999999"),
                None,
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(start(&text), expected, "{text}");
        }
    }

    #[test]
    fn the_play_request_carries_only_a_bare_id_an_axis_and_a_start_time() {
        let link = video(&format!(
            "https://youtu.be/{MIXED_CASE_ID}?si=SECRET-TOKEN&utm_source=share&feature=shared&t=83"
        ));
        for axis in [AppAxis::YouTube, AppAxis::Music] {
            let request = link.request(axis);
            assert_eq!(request.video_id.as_deref(), Some(MIXED_CASE_ID));
            assert_eq!(request.position_ms, Some(83_000));
            assert_eq!(request.axis, Some(axis));
            assert!(request.track.is_none() && request.video.is_none());
            assert!(request.append_queue.is_none());
        }
        let untimed = video(&format!("https://youtu.be/{ID}")).request(AppAxis::Music);
        assert_eq!(untimed.video_id.as_deref(), Some(ID));
        assert_eq!(untimed.position_ms, None);
    }

    #[test]
    fn choices_start_with_the_original_use_and_music_is_alone_when_video_is_off() {
        let watch = video(&format!("https://www.youtube.com/watch?v={ID}"));
        let music = video(&format!("https://music.youtube.com/watch?v={ID}"));
        assert_eq!(watch.axes(true), [AppAxis::YouTube, AppAxis::Music]);
        assert_eq!(music.axes(true), [AppAxis::Music, AppAxis::YouTube]);
        assert_eq!(watch.axes(false), [AppAxis::Music]);
        assert_eq!(music.axes(false), [AppAxis::Music]);
    }

    #[test]
    fn a_playlist_link_without_a_video_uses_the_playlist_flow() {
        let id = "PL1234567890abcdef";
        assert_eq!(
            classify(&format!(
                "https://www.youtube.com/playlist?list={id}&si=abc"
            )),
            LinkQuery::Playlist(id.into())
        );
        assert_eq!(
            classify(&format!("https://music.youtube.com/playlist?list={id}")),
            LinkQuery::Playlist(id.into())
        );
        assert_eq!(
            classify("https://music.youtube.com/playlist?list=OLAK5uy_kAbCdEfGhIjK"),
            LinkQuery::Playlist("OLAK5uy_kAbCdEfGhIjK".into())
        );
        let with_video = video(&format!("https://www.youtube.com/watch?v={ID}&list={id}"));
        assert_eq!(with_video.id, ID);
    }

    #[test]
    fn unrelated_and_unsafe_links_are_unsupported() {
        for text in [
            format!("https://example.com/watch?v={ID}"),
            format!("https://notyoutube.com/watch?v={ID}"),
            format!("https://youtube.com.example.test/watch?v={ID}"),
            format!("https://example.com/youtube.com/watch?v={ID}"),
            format!("https://www.youtube.com@example.test/watch?v={ID}"),
            format!("https://someone:secret@www.youtube.com/watch?v={ID}"),
            format!("https://www.youtube.com:8443/watch?v={ID}"),
            format!("ftp://www.youtube.com/watch?v={ID}"),
            format!("file://www.youtube.com/watch?v={ID}"),
            format!("javascript://www.youtube.com/%0aalert(1)?v={ID}"),
            "file:///etc/passwd".into(),
            "https://".into(),
            "http://exa mple.test".into(),
        ] {
            assert_eq!(
                classify(&text),
                LinkQuery::Unsupported(Unsupported::Unrelated),
                "{text}"
            );
        }
    }

    #[test]
    fn official_links_without_a_playable_target_have_no_media() {
        for text in [
            "https://www.youtube.com/",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/shorts/tooshort",
            "https://www.youtube.com/@someone",
            "https://www.youtube.com/results?search_query=lofi",
            "https://music.youtube.com/channel/UCuAXFkgcl1RQn6otC_SGg_w",
            "https://youtu.be/",
            "youtube.com/watch",
        ] {
            assert_eq!(
                classify(text),
                LinkQuery::Unsupported(Unsupported::NoMedia),
                "{text}"
            );
        }
    }

    #[test]
    fn plain_keywords_and_bare_ids_stay_normal_searches() {
        for text in [
            "",
            "   ",
            "lofi hip hop",
            "Rick Astley - Never Gonna Give You Up",
            "日本語のタイトル",
            "re:zero",
            "AC/DC",
            "https is a protocol",
            "youtube",
            "youtube.com",
            "youtu.be",
            "youtube.com lofi",
            "listen to youtu.be/dQw4w9WgXcQ",
            r"C:\Music\song.mp3",
            ID,
            "PL1234567890abcdef",
            "UCuAXFkgcl1RQn6otC_SGg_w",
        ] {
            assert!(classify(text).is_keywords(), "{text:?}");
        }
    }

    #[test]
    fn header_and_control_characters_never_reach_the_id() {
        for text in [
            format!("https://www.youtube.com/watch?v={ID}%0d%0aX-Injected:%201"),
            format!("https://www.youtube.com/watch?v={ID}%00"),
            format!("https://www.youtube.com/watch?v={ID}%20"),
            format!("https://www.youtube.com/watch?v={ID}\r\nX-Injected: 1"),
            format!("https://youtu.be/{ID}\r\nHost: example.test"),
            format!("https://youtu.be/{ID}:80"),
            format!("https://youtu.be/{ID}%2F..%2F"),
        ] {
            assert_eq!(
                classify(&text),
                LinkQuery::Unsupported(Unsupported::NoMedia),
                "{text:?}"
            );
        }
        let wrapped = video("https://youtu.be/dQw4w9\nWgXcQ\t?t=\n83");
        assert_eq!(wrapped.id, ID);
        assert_eq!(wrapped.position_ms, Some(83_000));
        assert!(
            wrapped
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        );
    }
}
