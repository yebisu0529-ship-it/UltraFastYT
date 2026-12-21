//! Discovery replies as the Copilot sees them.
//!
//! `search_music`, `search_youtube` and `get_charts` answer with thumbnails, descriptions and
//! chapters. [`compact`] keeps the playable ID, the labels and the length, and fits the reply
//! in [`MAX_BYTES`] by dropping whole entries, never by cutting the JSON text. [`media`] reads
//! the playable candidates back out of a reply.

use serde_json::{Map, Value, json};

use super::reported_failure;

/// Largest compact reply as `serde_json::to_string` writes it, under `MAX_TOOL_OUTPUT_BYTES`.
const MAX_BYTES: usize = 10 * 1024;
const MAX_ENTRIES: usize = 30;
const MAX_ID_BYTES: usize = 64;
const ECHO_CHARS: usize = 120;
const TITLE_CHARS: usize = 80;
const BYLINE_CHARS: usize = 40;
const SUBTITLE_CHARS: usize = 60;
const LABELS: [(&str, usize); 5] = [
    ("title", TITLE_CHARS),
    ("name", BYLINE_CHARS),
    ("artist", BYLINE_CHARS),
    ("channel", BYLINE_CHARS),
    ("subtitle", SUBTITLE_CHARS),
];

/// The echoed `query` or `country` key, then each list in reply order with the axis its
/// entries play on. Playlists play on none.
type Shape = (
    &'static str,
    &'static [(&'static str, Option<&'static str>)],
);

fn shape(name: &str) -> Option<Shape> {
    Some(match name {
        "search_music" => (
            "query",
            &[
                ("tracks", Some("music")),
                ("albums", None),
                ("artists", None),
                ("playlists", None),
            ],
        ),
        "search_youtube" => ("query", &[("items", Some("youtube"))]),
        "get_charts" => (
            "country",
            &[
                ("top_tracks", Some("music")),
                ("trending_videos", Some("youtube")),
            ],
        ),
        _ => return None,
    })
}

/// Shrinks a successful `search_music`, `search_youtube` or `get_charts` reply in place.
///
/// Entries keep `id`, `title` or `name`, `artist` or `channel`, `subtitle`, `duration_ms` and the
/// `is_explicit` and `is_short` flags when true. Everything else goes: URLs, images, descriptions,
/// chapters, like and cache state, local paths and local files. Every list keeps its first
/// entries, cut from the tail until the whole reply fits in 10 KiB, and `truncated` at the end
/// gives `shown` and `total` for each list that lost entries. Failures and other tools stay as
/// they are.
pub(crate) fn compact(name: &str, value: &mut Value) {
    let Some((echo, lists)) = shape(name) else {
        return;
    };
    if failed(value) {
        return;
    }
    let Some(source) = value.as_object() else {
        return;
    };

    let mut doc = Map::new();
    if let Some(text) = source.get(echo).and_then(Value::as_str) {
        doc.insert(echo.into(), plain(text, ECHO_CHARS).into());
    }
    let mut totals = Vec::new();
    for &(key, _) in lists {
        if let Some(entries) = source.get(key).and_then(Value::as_array) {
            totals.push((key, entries.len()));
            let kept = entries.iter().filter_map(entry).take(MAX_ENTRIES);
            doc.insert(key.into(), Value::Array(kept.collect()));
        }
    }
    if totals.is_empty() {
        return;
    }
    fit(&mut doc, &totals);
    *value = Value::Object(doc);
}

/// The songs and videos a reply really offers as `{axis, id, title, byline, duration_ms}`, in
/// reply order and without any limit on their number.
///
/// `byline` is the artist or the channel. Failures, unknown tools, Shorts, local files and
/// entries without a title, a whole `duration_ms` or an 11 character video ID give nothing.
/// Text is plain and as short as [`compact`] makes it.
pub(crate) fn media(name: &str, value: &Value) -> Vec<Value> {
    let Some((_, lists)) = shape(name) else {
        return Vec::new();
    };
    if failed(value) {
        return Vec::new();
    }
    lists
        .iter()
        .filter_map(|&(key, axis)| Some((value.get(key)?.as_array()?, axis?)))
        .flat_map(|(entries, axis)| entries.iter().filter_map(move |raw| candidate(axis, raw)))
        .collect()
}

fn failed(value: &Value) -> bool {
    reported_failure(value).is_some() || value.get("error").is_some_and(|e| !e.is_null())
}

fn flag(raw: &Map<String, Value>, key: &str) -> bool {
    raw.get(key).and_then(Value::as_bool) == Some(true)
}

fn is_local(raw: &Map<String, Value>) -> bool {
    let local_source = raw.get("source").and_then(Value::as_str) == Some("local");
    local_source || raw.get("local_path").is_some_and(|path| !path.is_null())
}

/// IDs are never shortened, so the ones too odd to copy whole drop their entry instead.
fn readable_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|b| b.is_ascii_graphic())
}

fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn entry(raw: &Value) -> Option<Value> {
    let raw = raw.as_object()?;
    let id = raw.get("id")?.as_str().filter(|id| readable_id(id))?;
    if is_local(raw) {
        return None;
    }
    let mut out = Map::new();
    out.insert("id".into(), id.into());
    for (key, max) in LABELS {
        if let Some(text) = raw.get(key).and_then(Value::as_str) {
            let label = plain(text, max);
            if !label.is_empty() {
                out.insert(key.into(), label.into());
            }
        }
    }
    if let Some(ms) = raw.get("duration_ms").and_then(Value::as_u64) {
        out.insert("duration_ms".into(), ms.into());
    }
    for key in ["is_explicit", "is_short"] {
        if flag(raw, key) {
            out.insert(key.into(), true.into());
        }
    }
    Some(out.into())
}

fn candidate(axis: &str, raw: &Value) -> Option<Value> {
    let raw = raw.as_object()?;
    let id = raw.get("id")?.as_str().filter(|id| is_video_id(id))?;
    if is_local(raw) || flag(raw, "is_short") {
        return None;
    }
    let title = plain(raw.get("title")?.as_str()?, TITLE_CHARS);
    let byline = ["artist", "channel"]
        .iter()
        .filter_map(|key| raw.get(*key)?.as_str())
        .map(|name| plain(name, BYLINE_CHARS))
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    let duration_ms = raw.get("duration_ms")?.as_u64()?;
    (!title.is_empty()).then(|| {
        json!({ "axis": axis, "id": id, "title": title, "byline": byline, "duration_ms": duration_ms })
    })
}

/// Drops entries from the tail of the longest list until the reply fits. Each list keeps its
/// head, and none is emptied while another still has plenty.
fn fit(doc: &mut Map<String, Value>, totals: &[(&str, usize)]) {
    loop {
        note_cuts(doc, totals);
        if size(doc) <= MAX_BYTES {
            return;
        }
        let longest = totals
            .iter()
            .max_by_key(|&&(key, _)| doc.get(key).map_or(0, size));
        let popped = longest.and_then(|&(key, _)| doc.get_mut(key)?.as_array_mut()?.pop());
        if popped.is_none() {
            return;
        }
    }
}

fn note_cuts(doc: &mut Map<String, Value>, totals: &[(&str, usize)]) {
    doc.remove("truncated");
    let cuts: Map<String, Value> = totals
        .iter()
        .filter_map(|&(key, total)| {
            let shown = doc.get(key)?.as_array()?.len();
            (shown < total).then(|| (key.to_string(), json!({ "shown": shown, "total": total })))
        })
        .collect();
    if !cuts.is_empty() {
        doc.insert("truncated".into(), cuts.into());
    }
}

fn size(value: &impl serde::Serialize) -> usize {
    serde_json::to_string(value).map_or(usize::MAX, |json| json.len())
}

/// One line of plain text with at most `max` characters, and `…` where it was cut.
///
/// Control, bidi and zero-width characters go and whitespace collapses. A cut never separates
/// a character from the joiner, selector or mark that belongs to it. Cutting text this function
/// has already cut changes nothing.
fn plain(raw: &str, max: usize) -> String {
    let visible: String = raw
        .chars()
        .filter(|&c| !is_invisible(c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((mut end, _)) = text.char_indices().nth(max) else {
        return text;
    };
    while end > 0 && (text[end..].starts_with(attaches) || text[..end].ends_with('\u{200D}')) {
        end = text[..end].char_indices().next_back().map_or(0, |(i, _)| i);
    }
    format!("{}…", text[..end].trim_end())
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Joiners, variation selectors, combining marks and skin tones.
fn attaches(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{200D}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{3099}'
            | '\u{309A}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{1F3FB}'..='\u{1F3FF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::{
        AlbumCard, ArtistCard, Chapter, MediaSource, MusicChartsData, MusicSearchResults,
        MusicShelfPlaylist, Track, VideoItem,
    };
    use rytm_server::MockBackend;

    /// A song whose labels are far longer than the model needs, in Japanese and English.
    fn track(n: usize) -> Track {
        Track {
            id: format!("trk{n:08}"),
            title: format!(
                "夜に駆ける {n} Night Drive 〜{}〜",
                "とても長いタイトル long title ".repeat(30)
            ),
            artist: format!("アーティスト{n} & The Long Name Band {}", "あ".repeat(80)),
            artist_id: Some("UCartist".into()),
            artists: Vec::new(),
            album: Some("アルバム Album".into()),
            album_id: Some("MPREb".into()),
            duration_ms: 180_000 + n as u64,
            thumbnail_url: format!("https://i.ytimg.com/vi/{n}/hqdefault.jpg"),
            is_explicit: n.is_multiple_of(2),
            is_liked: true,
            is_cached: true,
            source: MediaSource::YouTubeMusic,
            local_path: None,
        }
    }

    fn video(n: usize) -> VideoItem {
        VideoItem {
            id: format!("vid{n:08}"),
            title: format!(
                "【公式】Official MV {n} 〜 {}",
                "フルバージョン full ".repeat(30)
            ),
            channel: format!("チャンネル{n} Official {}", "ch ".repeat(40)),
            channel_id: Some("UCchannel".into()),
            channel_avatar: Some("https://yt3.ggpht.com/avatar".into()),
            duration_ms: 240_000,
            view_count_text: Some("1.2億 回視聴".into()),
            published_text: Some("3 years ago".into()),
            thumbnail_url: "https://i.ytimg.com/vi/x/hqdefault.jpg".into(),
            description: Some("説明 description ".repeat(500)),
            is_short: n.is_multiple_of(5),
            chapters: vec![Chapter {
                title: "Intro".into(),
                start_ms: 0,
                end_ms: None,
                thumbnail_url: None,
            }],
        }
    }

    fn song(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms: 261_000,
            thumbnail_url: "https://i.ytimg.com/vi/x/hqdefault.jpg".into(),
            is_liked: true,
            ..Track::default()
        }
    }

    fn wire(value: impl serde::Serialize) -> Value {
        serde_json::to_value(value).unwrap()
    }

    fn sorted_keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn huge_chart_keeps_the_head_of_both_lists_within_the_budget() {
        let top: Vec<Track> = (0..300).map(track).collect();
        let trending: Vec<Track> = (1000..1300).map(track).collect();
        let mut reply = wire(MusicChartsData {
            country: "JP".into(),
            top_tracks: top.clone(),
            trending_videos: trending.clone(),
            genres: vec!["pop".into(); 200],
            ..MusicChartsData::default()
        });
        assert!(reply.to_string().len() > 20 * MAX_BYTES);

        compact("get_charts", &mut reply);

        let json = reply.to_string();
        assert!(json.len() <= 10 * 1024, "{} bytes", json.len());
        assert_eq!(
            sorted_keys(&reply),
            ["country", "top_tracks", "trending_videos", "truncated"]
        );
        for (key, source) in [("top_tracks", &top), ("trending_videos", &trending)] {
            let kept = reply[key].as_array().unwrap();
            assert!(kept.len() >= 10, "{key} kept {}", kept.len());
            for (got, want) in kept.iter().zip(source) {
                assert_eq!(got["id"], want.id.as_str());
                for (label, max) in [("title", TITLE_CHARS), ("artist", BYLINE_CHARS)] {
                    let text = got[label].as_str().unwrap();
                    assert!(text.ends_with('…') && text.chars().count() <= max + 1);
                }
            }
            let cut = json!({ "shown": kept.len(), "total": 300 });
            assert_eq!(reply["truncated"][key], cut);
        }
        for leaked in [
            "http",
            "thumbnail",
            "is_liked",
            "album",
            "genres",
            "\u{FFFD}",
        ] {
            assert!(!json.contains(leaked), "{leaked} leaked");
        }
    }

    #[test]
    fn small_search_keeps_every_entry_in_result_order() {
        let mut explicit = song("abcdefghijk", "夜に駆ける", "YOASOBI");
        explicit.is_explicit = true;
        let mut reply = wire(MusicSearchResults {
            query: "夜に駆ける\nYOASOBI".into(),
            tracks: vec![explicit, song("lmnopqrstuv", "Lemon", "米津玄師")],
            playlists: vec![MusicShelfPlaylist {
                id: "VLPL123".into(),
                title: "Night Drive".into(),
                subtitle: Some("Playlist • 50 songs".into()),
                thumbnail_url: "https://i.ytimg.com/p.jpg".into(),
            }],
            albums: vec![AlbumCard {
                id: "MPREb_1".into(),
                title: "THE BOOK".into(),
                artist: Some("YOASOBI".into()),
                thumbnail_url: "https://i.ytimg.com/a.jpg".into(),
                ..AlbumCard::default()
            }],
            artists: vec![ArtistCard {
                id: "UC1".into(),
                name: "米津玄師".into(),
                subtitle: None,
                thumbnail_url: "https://i.ytimg.com/b.jpg".into(),
            }],
            ..Default::default()
        });

        compact("search_music", &mut reply);

        assert_eq!(
            reply,
            json!({
                "query": "夜に駆ける YOASOBI",
                "tracks": [
                    {"id": "abcdefghijk", "title": "夜に駆ける", "artist": "YOASOBI",
                     "duration_ms": 261000, "is_explicit": true},
                    {"id": "lmnopqrstuv", "title": "Lemon", "artist": "米津玄師",
                     "duration_ms": 261000},
                ],
                "albums": [{"id": "MPREb_1", "title": "THE BOOK", "artist": "YOASOBI"}],
                "artists": [{"id": "UC1", "name": "米津玄師"}],
                "playlists": [
                    {"id": "VLPL123", "title": "Night Drive", "subtitle": "Playlist • 50 songs"},
                ],
            })
        );
    }

    #[test]
    fn youtube_search_flags_shorts_and_media_leaves_them_out() {
        let videos: Vec<VideoItem> = (1..=12).map(video).collect();
        let mut reply = json!({ "query": "official mv", "items": wire(&videos) });

        compact("search_youtube", &mut reply);

        assert_eq!(sorted_keys(&reply), ["items", "query"]);
        let items = reply["items"].as_array().unwrap();
        assert_eq!(items.len(), 12);
        for (got, want) in items.iter().zip(&videos) {
            assert_eq!(got["is_short"] == true, want.is_short);
            let channel = got["channel"].as_str().unwrap();
            assert!(channel.ends_with('…') && channel.chars().count() <= BYLINE_CHARS + 1);
            for dropped in [
                "description",
                "chapters",
                "channel_avatar",
                "view_count_text",
            ] {
                assert!(got.get(dropped).is_none());
            }
        }
        let offered = media("search_youtube", &reply);
        let shorts = videos.iter().filter(|v| v.is_short).count();
        assert_eq!(offered.len(), 12 - shorts);
        assert!(offered.iter().all(|m| m["axis"] == "youtube"));
        assert!(
            offered
                .iter()
                .all(|m| m["id"] != "vid00000005" && m["id"] != "vid00000010")
        );
    }

    #[test]
    fn failures_other_tools_and_foreign_shapes_stay_as_they_are() {
        let tracks = wire(vec![track(1), track(2)]);
        let untouched = [
            (
                "search_music",
                json!({"ok": false, "error": "offline", "tracks": tracks}),
            ),
            (
                "search_youtube",
                json!({"error": "YouTube is off", "items": tracks}),
            ),
            ("get_charts", json!({"ok": false})),
            ("get_charts", json!({"country": "JP"})),
            ("search_music", json!(["tracks"])),
            ("get_player_state", json!({"tracks": tracks})),
        ];
        for (name, reply) in untouched {
            let mut compacted = reply.clone();
            compact(name, &mut compacted);
            assert_eq!(compacted, reply, "{name}");
            assert!(media(name, &reply).is_empty(), "{name}");
        }
    }

    #[test]
    fn media_lists_every_candidate_of_a_compact_chart_by_axis() {
        let top: Vec<Track> = (0..300).map(track).collect();
        let trending: Vec<Track> = (1000..1300).map(track).collect();
        let mut reply = wire(MusicChartsData {
            country: "US".into(),
            top_tracks: top,
            trending_videos: trending,
            ..MusicChartsData::default()
        });
        compact("get_charts", &mut reply);
        let music = reply["top_tracks"].as_array().unwrap().len();
        let youtube = reply["trending_videos"].as_array().unwrap().len();

        let offered = media("get_charts", &reply);

        assert_eq!(offered.len(), music + youtube);
        for (i, item) in offered.iter().enumerate() {
            assert_eq!(
                sorted_keys(item),
                ["axis", "byline", "duration_ms", "id", "title"]
            );
            assert_eq!(item["axis"], if i < music { "music" } else { "youtube" });
            assert!(item["duration_ms"].is_u64());
        }
        assert_eq!(offered[0]["id"], "trk00000000");
        assert_eq!(offered[music]["id"], "trk00001000");
        assert_eq!(offered[0]["title"], reply["top_tracks"][0]["title"]);
        assert_eq!(offered[0]["byline"], reply["top_tracks"][0]["artist"]);
    }

    #[test]
    fn media_skips_what_cannot_be_played_and_reads_plain_text() {
        let good = |id: &str| json!({"id": id, "title": "t", "channel": "c", "duration_ms": 1});
        let reply = json!({"query": "x", "items": [
            {"id": "abcdefghijk", "title": "Line1\nLine2\t\u{202E}Evil\u{200B}Split   tail",
             "channel": "  Chan\r\nnel  ", "duration_ms": 61_000},
            good("short"), good("abcdefghijkl"), good("abcdefghi k"), good("abcdefghij日"),
            good(""), good("abc/efghijk"),
            {"title": "no id", "channel": "c", "duration_ms": 1},
            {"id": 12345678901u64, "title": "numeric id", "channel": "c", "duration_ms": 1},
            {"id": "mmmmmmmmmmm", "title": "short video", "channel": "c", "duration_ms": 1,
             "is_short": true},
            {"id": "nnnnnnnnnnn", "title": "local", "artist": "a", "duration_ms": 1,
             "source": "local", "local_path": "C:\\Users\\owner\\Music\\a.mp3"},
            {"id": "ooooooooooo", "title": " \n ", "channel": "c", "duration_ms": 1},
            {"id": "ppppppppppp", "title": "no length", "channel": "c"},
            {"id": "qqqqqqqqqqq", "title": "text length", "channel": "c", "duration_ms": "3:20"},
            null, 7, "rrrrrrrrrrr",
            {"id": "A_-0Zz9_-aB", "title": "last", "duration_ms": 0},
        ]});

        let offered = media("search_youtube", &reply);

        assert_eq!(
            offered,
            [
                json!({"axis": "youtube", "id": "abcdefghijk",
                       "title": "Line1 Line2 EvilSplit tail", "byline": "Chan nel",
                       "duration_ms": 61000}),
                json!({"axis": "youtube", "id": "A_-0Zz9_-aB", "title": "last", "byline": "",
                       "duration_ms": 0}),
            ]
        );
        assert!(media("get_charts", &reply).is_empty());
        assert!(media("unknown_tool", &reply).is_empty());
    }

    #[test]
    fn mock_ids_pass_through_compact_but_are_not_offered_and_local_files_never_are() {
        let mut local = song("localhashid", "秘密 secret", "me");
        local.source = MediaSource::Local;
        local.local_path = Some(r"C:\Users\owner\Music\秘密 secret.mp3".into());
        let mut tracks = MockBackend::seed_tracks();
        tracks.insert(1, local);
        let mut reply = wire(MusicSearchResults {
            query: "mock".into(),
            tracks,
            ..Default::default()
        });

        assert!(media("search_music", &reply).is_empty());
        compact("search_music", &mut reply);

        let ids: Vec<_> = reply["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| &t["id"])
            .collect();
        assert_eq!(ids, ["t1", "t2", "t3", "t4"]);
        assert_eq!(reply["tracks"][1]["is_explicit"], true);
        assert_eq!(
            reply["truncated"]["tracks"],
            json!({"shown": 4, "total": 5})
        );
        assert!(!reply.to_string().contains("owner"));
        assert!(media("search_music", &reply).is_empty());
    }

    #[test]
    fn cuts_keep_whole_characters_and_are_stable() {
        let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
        let samples = [
            "あ".repeat(100),
            family.repeat(12),
            "e\u{301}".repeat(60),
            "か\u{3099}".repeat(60),
            "Hello 世界 ".repeat(30),
        ];
        for sample in &samples {
            let once = plain(sample, TITLE_CHARS);
            assert!(once.ends_with('…') && once.chars().count() <= TITLE_CHARS + 1);
            assert!(!once.ends_with("\u{200D}…") && !once.contains('\u{FFFD}'));
            assert_eq!(plain(&once, TITLE_CHARS), once);
        }
        assert_eq!(
            plain(&family.repeat(12), TITLE_CHARS),
            format!("{}…", family.repeat(11))
        );
        assert_eq!(plain(&"あ".repeat(80), TITLE_CHARS), "あ".repeat(80));
    }
}
