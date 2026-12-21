//! Album pages (`MPREb…`), and the audio versions of the rows they list as videos.

use std::collections::HashMap;

use rytm_core::{AlbumPage, AlbumTrack, MediaSource, Track};
use serde_json::{Value, json};

use crate::cards;
use crate::error::{InnerTubeError, Result};
use crate::music::{
    MusicClient, extract_video_id, item_is_explicit, item_is_unplayable_or_premium_locked,
    parse_radio_response, playlist_header, playlist_rows, track_from_list_item,
};
use crate::util::{best_thumbnail_url, collect_by_keys, parse_hms_to_ms, runs_text, walk};

/// Rows of an album's own track list are fetched in at most this many pages.
const MAX_ALBUM_PAGES: usize = 5;

const VIDEO_TYPE_PATH: [&str; 9] = [
    "overlay",
    "musicItemThumbnailOverlayRenderer",
    "content",
    "musicPlayButtonRenderer",
    "playNavigationEndpoint",
    "watchEndpoint",
    "watchEndpointMusicSupportedConfigs",
    "watchEndpointMusicConfig",
    "musicVideoType",
];
const AUDIO_TRACK: &str = "MUSIC_VIDEO_TYPE_ATV";

/// A parsed album page, with the rows that YouTube Music lists as music videos.
#[derive(Debug, Clone, Default)]
pub struct ParsedAlbum {
    pub page: AlbumPage,
    /// `(index into page.tracks, playlistSetVideoId)` of each video row.
    pub videos: Vec<(usize, String)>,
}

/// Parse an album page. `None` when the response holds no album: no header or no rows.
/// Greyed-out rows stay, with `playable: false`.
pub fn parse_album_page(root: &Value, id: &str) -> Option<ParsedAlbum> {
    let header = playlist_header(root)?;
    let title = header.get("title").map(runs_text)?.trim().to_string();
    let rows = album_rows(root);
    if title.is_empty() || rows.is_empty() {
        return None;
    }

    let subtitle = header
        .get("subtitle")
        .map(cards::segments)
        .unwrap_or_default();
    let mut year = None;
    let mut release_kind = None;
    for segment in &subtitle {
        let text = cards::segment_text(segment);
        if cards::is_year(&text) {
            year = Some(text);
        } else if release_kind.is_none() && !cards::names_a_channel(segment) {
            release_kind = Some(text);
        }
    }
    // Current headers name the artists above the title; older ones in the subtitle.
    let strapline = header.get("straplineTextOne").map(cards::segments);
    let credit = strapline
        .as_ref()
        .and_then(|segments| segments.first())
        .or_else(|| subtitle.iter().find(|s| cards::names_a_channel(s)));
    let artists = credit.map(|s| cards::credits(s)).unwrap_or_default();
    let artist = credit.map(|s| cards::segment_text(s)).unwrap_or_default();

    let mut page = AlbumPage {
        id: id.to_string(),
        title,
        artist_id: artists.iter().find_map(|a| a.id.clone()),
        artist,
        artists,
        year,
        release_kind,
        description: header
            .pointer("/description/musicDescriptionShelfRenderer/description")
            .map(runs_text)
            .filter(|d| !d.is_empty()),
        thumbnail_url: header
            .get("thumbnail")
            .and_then(best_thumbnail_url)
            .or_else(|| {
                header
                    .pointer("/thumbnail/musicThumbnailRenderer")
                    .and_then(best_thumbnail_url)
            })
            .unwrap_or_default(),
        playlist_id: album_playlist_id(root, header),
        tracks: Vec::new(),
    };

    let mut videos = Vec::new();
    for row in rows {
        let Some((track, video_set_id)) = album_track(row, page.tracks.len(), &page) else {
            continue;
        };
        if let Some(set_id) = video_set_id {
            videos.push((page.tracks.len(), set_id));
        }
        page.tracks.push(track);
    }
    (!page.tracks.is_empty()).then_some(ParsedAlbum { page, videos })
}

/// The album's rows: the first track shelf, not the "other versions" shelves below it.
fn album_rows(root: &Value) -> Vec<&Value> {
    let sections = root
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents")
        .or_else(|| {
            root.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content")
        })
        .and_then(|content| content.pointer("/sectionListRenderer/contents"))
        .and_then(Value::as_array);
    sections
        .into_iter()
        .flatten()
        .find_map(|section| {
            section
                .get("musicShelfRenderer")
                .or_else(|| section.get("musicPlaylistShelfRenderer"))?
                .get("contents")?
                .as_array()
        })
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("musicResponsiveListItemRenderer"))
        .collect()
}

fn album_track(
    row: &Value,
    position: usize,
    album: &AlbumPage,
) -> Option<(AlbumTrack, Option<String>)> {
    let id = extract_video_id(row)?;
    let title = cards::item_title(row)?;
    let column = row
        .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
        .map(cards::segments)
        .unwrap_or_default();
    // A row without its own artists is by the album's.
    let (artist, artists) = match column.first() {
        Some(segment) if !cards::segment_text(segment).is_empty() => {
            (cards::segment_text(segment), cards::credits(segment))
        }
        _ => (album.artist.clone(), album.artists.clone()),
    };
    let number = row
        .get("index")
        .map(runs_text)
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(position as u32 + 1);
    let duration_ms = row
        .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
        .map(runs_text)
        .and_then(|text| parse_hms_to_ms(&text))
        .unwrap_or(0);
    let video_set_id = walk(row, &VIDEO_TYPE_PATH)
        .and_then(Value::as_str)
        .filter(|kind| *kind != AUDIO_TRACK)
        .and_then(|_| {
            row.pointer("/playlistItemData/playlistSetVideoId")?
                .as_str()
        })
        .map(str::to_string);

    let track = Track {
        id,
        title,
        artist_id: artists.iter().find_map(|a| a.id.clone()),
        artist,
        artists,
        album: Some(album.title.clone()),
        album_id: Some(album.id.clone()),
        duration_ms,
        thumbnail_url: album.thumbnail_url.clone(),
        is_explicit: item_is_explicit(row),
        source: MediaSource::YouTubeMusic,
        ..Track::default()
    };
    let playable = !item_is_unplayable_or_premium_locked(row);
    Some((
        AlbumTrack {
            number,
            playable,
            track,
        },
        video_set_id,
    ))
}

/// The album as a playlist: from its play button, else from the page's canonical URL.
fn album_playlist_id(root: &Value, header: &Value) -> Option<String> {
    let mut buttons = Vec::new();
    collect_by_keys(header, &["musicPlayButtonRenderer"], &mut buttons);
    buttons
        .iter()
        .filter_map(|button| button.get("playNavigationEndpoint"))
        .filter_map(cards::watch_playlist_id)
        .find(|id| id.starts_with("OLAK"))
        .or_else(|| {
            root.pointer("/microformat/microformatDataRenderer/urlCanonical")?
                .as_str()?
                .split_once("list=")
                .map(|(_, list)| list.split('&').next().unwrap_or(list))
        })
        .map(str::to_string)
}

/// Puts the audio recording in place of each video row, taken from the album's own track
/// list (`VL` + [`AlbumPage::playlist_id`]) and matched by `playlistSetVideoId`. A row the
/// list has no audio for keeps its video.
pub fn apply_audio_versions(album: &mut ParsedAlbum, track_list: &[Value]) {
    let mut audio: HashMap<&str, (String, u64)> = HashMap::new();
    for row in track_list.iter().flat_map(|page| playlist_rows(page).0) {
        let is_audio = walk(row, &VIDEO_TYPE_PATH).and_then(Value::as_str) == Some(AUDIO_TRACK);
        let set_id = row
            .pointer("/playlistItemData/playlistSetVideoId")
            .and_then(Value::as_str);
        if let (true, Some(set_id), Some(track)) = (is_audio, set_id, track_from_list_item(row)) {
            audio.insert(set_id, (track.id, track.duration_ms));
        }
    }
    for (index, set_id) in &album.videos {
        if let Some((id, duration_ms)) = audio.get(set_id.as_str())
            && let Some(row) = album.page.tracks.get_mut(*index)
        {
            row.track.id = id.clone();
            if *duration_ms > 0 {
                row.track.duration_ms = *duration_ms;
            }
        }
    }
}

/// The album every song of a playlist or queue links to, when they all link the same one.
pub fn album_of_tracks(root: &Value) -> Option<String> {
    let listed = playlist_rows(root)
        .0
        .into_iter()
        .filter_map(track_from_list_item);
    let mut albums = listed
        .chain(parse_radio_response(root))
        .filter_map(|track| track.album_id)
        .filter(|id| id.starts_with("MPRE"));
    let album = albums.next()?;
    albums.all(|other| other == album).then_some(album)
}

impl MusicClient {
    /// The album page of `id`: an album (`MPREb…`), or the playlist id of an album
    /// (`OLAK5uy_…`, with or without `VL`).
    pub async fn album(&self, id: &str) -> Result<AlbumPage> {
        let not_found = || InnerTubeError::NotFound(format!("album {id}"));
        let list_id = id.strip_prefix("VL").unwrap_or(id);
        let mut track_list = None;
        let browse_id = if id.starts_with("MPRE") {
            id.to_string()
        } else {
            let pages = self
                .list_pages(&format!("VL{list_id}"), MAX_ALBUM_PAGES)
                .await?;
            match pages.first().and_then(album_of_tracks) {
                Some(album) => {
                    track_list = Some(pages);
                    album
                }
                // Some albums answer the list with an empty page; their queue still
                // names the album.
                None => {
                    let queue = self.post("next", json!({ "playlistId": list_id })).await?;
                    album_of_tracks(&queue).ok_or_else(not_found)?
                }
            }
        };

        let root = self
            .post("browse", json!({ "browseId": browse_id }))
            .await?;
        let mut album = parse_album_page(&root, &browse_id).ok_or_else(not_found)?;
        if !album.videos.is_empty()
            && let Some(own_list) = &album.page.playlist_id
        {
            let pages = match track_list.filter(|_| own_list == list_id) {
                Some(pages) => pages,
                None => self
                    .list_pages(&format!("VL{own_list}"), MAX_ALBUM_PAGES)
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!(album = %browse_id, %error, "album audio list failed");
                        Vec::new()
                    }),
            };
            apply_audio_versions(&mut album, &pages);
        }
        if self.is_premium() {
            for row in &mut album.page.tracks {
                row.playable = true;
            }
        }
        Ok(album.page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str, id: &str) -> ParsedAlbum {
        parse_album_page(&serde_json::from_str(text).unwrap(), id).unwrap()
    }

    #[test]
    fn a_japanese_album_keeps_its_greyed_out_rows_and_credits() {
        let album = parsed(
            include_str!("../fixtures/album_ja_greyed_out.json"),
            "MPREb_kH0IloslCQi",
        )
        .page;

        assert_eq!(album.title, "BOOTLEG");
        assert_eq!(album.artist, "米津玄師");
        assert_eq!(album.artist_id.as_deref(), Some("UCC_OGcKdYY-aWFvVMFVGbzw"));
        assert_eq!(album.year.as_deref(), Some("2017年"));
        assert_eq!(album.release_kind.as_deref(), Some("アルバム"));
        assert!(album.description.is_some());
        assert_eq!(
            album.playlist_id.as_deref(),
            Some("OLAK5uy_lsxmNNuF91TkS_BbZgZRhbRB4Zz-Yoaiw")
        );

        let numbers: Vec<_> = album
            .tracks
            .iter()
            .map(|t| (t.number, t.playable))
            .collect();
        assert_eq!(numbers, [(1, false), (2, true), (4, true), (9, false)]);
        for row in &album.tracks {
            assert_eq!(row.track.album.as_deref(), Some("BOOTLEG"));
            assert_eq!(row.track.album_id.as_deref(), Some("MPREb_kH0IloslCQi"));
            assert_eq!(row.track.thumbnail_url, album.thumbnail_url);
        }
        assert_eq!(album.tracks[0].track.duration_ms, 244_000);
        let linked: Vec<_> = album.tracks[2]
            .track
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(linked, ["米津玄師", "初音ミク"]);
        let unlinked = &album.tracks[3].track.artists;
        assert_eq!(unlinked.len(), 2);
        assert_eq!(unlinked[1].name, "池田\u{3000}エライザ");
        assert!(unlinked.iter().all(|a| a.id.is_none()));
    }

    #[test]
    fn an_english_album_swaps_video_rows_for_the_audio_recordings() {
        let mut album = parsed(
            include_str!("../fixtures/album_en_many_artists.json"),
            "MPREb_kvF2OjEx8UG",
        );
        assert_eq!(album.page.artist, "Kendrick Lamar & SZA");
        assert_eq!(album.page.artists.len(), 2);
        assert_eq!(
            album.videos.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(album.page.tracks[3].track.artists.len(), 4);
        assert!(
            album
                .page
                .tracks
                .iter()
                .all(|t| t.track.is_explicit && t.playable)
        );

        let list =
            serde_json::from_str(include_str!("../fixtures/album_en_as_vlolak_playlist.json"))
                .unwrap();
        apply_audio_versions(&mut album, &[list]);

        let ids: Vec<_> = album
            .page
            .tracks
            .iter()
            .map(|t| t.track.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["QpOkxBeng2I", "vdXsLt0o_9g", "rAAdQQhEc2I", "GCvj5PNGL34"]
        );
        assert_eq!(album.page.tracks[1].track.duration_ms, 233_000);
    }

    #[test]
    fn a_video_row_without_an_audio_version_keeps_its_video() {
        let mut album = parsed(
            include_str!("../fixtures/album_en_many_artists.json"),
            "MPREb_kvF2OjEx8UG",
        );
        let empty =
            serde_json::from_str(include_str!("../fixtures/browse_empty_page.json")).unwrap();

        apply_audio_versions(&mut album, &[empty]);

        assert_eq!(album.page.tracks[1].track.id, "JQbjS0_ZfJ0");
    }

    #[test]
    fn a_playlist_names_its_album_only_when_every_row_agrees() {
        let list: Value =
            serde_json::from_str(include_str!("../fixtures/album_en_as_vlolak_playlist.json"))
                .unwrap();
        assert_eq!(album_of_tracks(&list).as_deref(), Some("MPREb_kvF2OjEx8UG"));
        let queue: Value =
            serde_json::from_str(include_str!("../fixtures/next_artist_radio_ja.json")).unwrap();
        assert_eq!(album_of_tracks(&queue), None);
    }

    #[test]
    fn an_empty_answer_is_not_an_album() {
        let empty =
            serde_json::from_str(include_str!("../fixtures/browse_empty_page.json")).unwrap();
        assert!(parse_album_page(&empty, "MPREb_kH0IloslCQi").is_none());
    }
}
