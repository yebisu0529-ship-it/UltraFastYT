//! Search results: YouTube Music's top card, then songs, albums, artists and playlists.

use std::collections::HashSet;

use rytm_core::{
    ArtistCard, ArtistRef, MediaSource, MusicSearchResults, MusicSearchTop, MusicShelfPlaylist,
    Track,
};
use serde_json::Value;

use crate::cards::{self, LinkKind};
use crate::music::{playlist_from_item, shelf_items, track_from_item};
use crate::util::{collect_by_keys, is_time_like, parse_hms_to_ms, runs_text};

/// `params` of a search that answers with albums only.
pub const ALBUMS_FILTER: &str = "EgWKAQIYAQ%3D%3D";
/// `params` of a search that answers with artists only.
pub const ARTISTS_FILTER: &str = "EgWKAQIgAQ%3D%3D";

/// Parse a search response, filtered or not. Albums and artists shown in the top card
/// are not listed again below; songs are, so the first song stays the first song.
pub fn parse_search_response(root: &Value) -> MusicSearchResults {
    let mut out = MusicSearchResults {
        query: root
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ..MusicSearchResults::default()
    };
    let mut seen = HashSet::new();

    let mut card = Vec::new();
    collect_by_keys(root, &["musicCardShelfRenderer"], &mut card);
    if let Some(card) = card.first() {
        match top_card(card) {
            Some(TopCard::Result(top)) => {
                match &top {
                    MusicSearchTop::Album(album) => seen.insert(album.id.clone()),
                    MusicSearchTop::Artist(artist) => seen.insert(artist.id.clone()),
                    MusicSearchTop::Track(_) => false,
                };
                out.top = Some(top);
            }
            Some(TopCard::Playlist(playlist)) => {
                seen.insert(playlist.id.clone());
                out.playlists.push(playlist);
            }
            None => {}
        }
    }

    let mut shelves = Vec::new();
    collect_by_keys(
        root,
        &[
            "musicShelfRenderer",
            "musicPlaylistShelfRenderer",
            "musicCarouselShelfRenderer",
            "musicCardShelfRenderer",
            "itemSectionRenderer",
        ],
        &mut shelves,
    );
    for item in shelves.into_iter().flat_map(shelf_items) {
        add_result(&mut out, &mut seen, item);
    }
    if let Some(MusicSearchTop::Artist(artist)) = &out.top {
        name_the_card_artist(&mut out.tracks, artist);
    }
    out
}

/// Songs under an artist's card name no artist in their columns, only in their play label.
/// One labelled with exactly the card's name is by that artist.
fn name_the_card_artist(tracks: &mut [Track], artist: &ArtistCard) {
    for track in tracks {
        if track.artists.is_empty() && track.artist == artist.name {
            track.artist_id = Some(artist.id.clone());
            track.artists = vec![ArtistRef {
                name: artist.name.clone(),
                id: Some(artist.id.clone()),
            }];
        }
    }
}

fn add_result(out: &mut MusicSearchResults, seen: &mut HashSet<String>, item: &Value) {
    let Some(link) = cards::item_browse(item) else {
        if let Some(track) = track_from_item(item) {
            if seen.insert(track.id.clone()) {
                out.tracks.push(track);
            }
        } else if let Some(playlist) = playlist_from_item(item)
            && seen.insert(playlist.id.clone())
        {
            out.playlists.push(playlist);
        }
        return;
    };
    match link.kind() {
        LinkKind::Album => {
            if let Some(album) = cards::album_card(item, link.id)
                && seen.insert(album.id.clone())
            {
                out.albums.push(album);
            }
        }
        LinkKind::Artist => {
            if let Some(artist) = cards::artist_card(item, link.id)
                && seen.insert(artist.id.clone())
            {
                out.artists.push(artist);
            }
        }
        LinkKind::Playlist => {
            if let Some(playlist) = playlist_from_item(item)
                && seen.insert(playlist.id.clone())
            {
                out.playlists.push(playlist);
            }
        }
        // Channels, podcasts and their episodes are not music results.
        LinkKind::Channel | LinkKind::Other => {}
    }
}

enum TopCard {
    Result(MusicSearchTop),
    Playlist(MusicShelfPlaylist),
}

fn top_card(card: &Value) -> Option<TopCard> {
    let title = card.get("title").map(runs_text)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let meta = card
        .get("subtitle")
        .map(cards::segments)
        .unwrap_or_default();
    let thumbnail_url = cards::thumbnail(card);
    let tap = card.get("onTap")?;
    if let Some(link) = cards::browse(tap) {
        return match link.kind() {
            LinkKind::Artist => Some(TopCard::Result(MusicSearchTop::Artist(ArtistCard {
                id: link.id.to_string(),
                name: title,
                subtitle: cards::joined(&meta),
                thumbnail_url,
            }))),
            LinkKind::Album => cards::album_card_from(title, &meta, link.id, thumbnail_url)
                .map(|album| TopCard::Result(MusicSearchTop::Album(album))),
            LinkKind::Playlist => Some(TopCard::Playlist(MusicShelfPlaylist {
                id: link.id.to_string(),
                title,
                subtitle: cards::joined(&meta),
                thumbnail_url,
            })),
            LinkKind::Channel | LinkKind::Other => None,
        };
    }
    let id = tap.pointer("/watchEndpoint/videoId")?.as_str()?.to_string();
    let byline = cards::byline(&meta);
    let duration_ms = meta
        .iter()
        .map(|segment| cards::segment_text(segment))
        .find(|text| is_time_like(text))
        .and_then(|text| parse_hms_to_ms(&text))
        .unwrap_or(0);
    let is_explicit = card.get("subtitleBadges").is_some_and(badges_are_explicit)
        || card.get("badges").is_some_and(badges_are_explicit);
    Some(TopCard::Result(MusicSearchTop::Track(Box::new(Track {
        id,
        title,
        artist_id: byline.artist_id(),
        artist: byline.artist,
        artists: byline.artists,
        album: byline.album,
        album_id: byline.album_id,
        duration_ms,
        thumbnail_url,
        is_explicit,
        source: MediaSource::YouTubeMusic,
        ..Track::default()
    }))))
}

fn badges_are_explicit(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.iter().any(|(k, val)| {
            let direct = match k.as_str() {
                "iconType" | "style" => val
                    .as_str()
                    .is_some_and(|s| s == "MUSIC_EXPLICIT_BADGE" || s.contains("EXPLICIT")),
                "label" => val
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("explicit")),
                _ => false,
            };
            direct || badges_are_explicit(val)
        }),
        Value::Array(arr) => arr.iter().any(badges_are_explicit),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(text: &str) -> MusicSearchResults {
        parse_search_response(&serde_json::from_str(text).unwrap())
    }

    #[test]
    fn a_japanese_artist_search_leads_with_the_artist_and_sorts_the_rest() {
        let out = fixture(include_str!("../fixtures/search_all_ja_top_artist.json"));

        let Some(MusicSearchTop::Artist(top)) = &out.top else {
            panic!("top was {:?}", out.top);
        };
        assert_eq!(top.id, "UCC_OGcKdYY-aWFvVMFVGbzw");
        assert_eq!(top.name, "米津玄師");
        assert_eq!(
            top.subtitle.as_deref(),
            Some("アーティスト • 月間視聴者数: 5410万 人")
        );
        assert!(!top.thumbnail_url.is_empty());

        let albums: Vec<_> = out.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(albums, ["MPREb_ipuNgUBADKP", "MPREb_kH0IloslCQi"]);
        assert_eq!(out.albums[1].title, "BOOTLEG");
        assert_eq!(out.albums[1].artist.as_deref(), Some("米津玄師"));
        assert_eq!(
            out.albums[1].artist_id.as_deref(),
            Some("UCC_OGcKdYY-aWFvVMFVGbzw")
        );
        assert_eq!(out.albums[1].year.as_deref(), Some("2017年"));
        assert_eq!(out.albums[1].release_kind.as_deref(), Some("アルバム"));

        assert_eq!(out.artists.len(), 1);
        assert_eq!(out.artists[0].id, "UCkY6iS6aXuwSbquSCcDODGQ");
        assert_eq!(out.artists[0].name, "菅田将暉");

        // The podcast episode is not a song, and certainly not one by its date.
        let songs: Vec<_> = out.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(songs, ["khwBi-fJ1Wo", "E4OM2WacaWY", "Dx_fKPBPYUI"]);
        assert_eq!(out.tracks[1].artist, "米津玄師");
        assert_eq!(out.playlists.len(), 1);
        assert_eq!(out.playlists[0].id, "VLPL4fGSI1pDJn5cKcVCiye7vSc7fpUkPVEi");
    }

    #[test]
    fn an_album_only_in_the_top_card_is_still_found() {
        let out = fixture(include_str!("../fixtures/search_all_en_top_album.json"));

        let Some(MusicSearchTop::Album(top)) = &out.top else {
            panic!("top was {:?}", out.top);
        };
        assert_eq!(top.id, "MPREb_wCND3crJyDP");
        assert_eq!(top.title, "GNX");
        assert_eq!(top.artist.as_deref(), Some("Kendrick Lamar"));
        assert_eq!(top.artist_id.as_deref(), Some("UCprAFmT0C6O4X0ToEXpeFTQ"));
        assert_eq!(top.year.as_deref(), Some("2024"));
        assert_eq!(top.release_kind.as_deref(), Some("Album"));

        let albums: Vec<_> = out.albums.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(albums, ["Mr. Morale & The Big Steppers"]);
        assert_eq!(out.artists[0].name, "Kendrick Lamar");
        // The NFL video is a video by a channel; the podcast is neither album nor playlist.
        let video = out.tracks.iter().find(|t| t.id == "KDorKy-13ak").unwrap();
        assert_eq!(video.artist, "NFL");
        assert!(out.playlists.is_empty(), "{:?}", out.playlists);
    }

    #[test]
    fn songs_under_an_artist_card_get_that_artists_link() {
        let row = |id: &str, label: &str| {
            serde_json::json!({ "musicResponsiveListItemRenderer": {
                "playlistItemData": { "videoId": id },
                "flexColumns": [
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [ { "text": id } ] } } },
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                        { "text": "曲" }, { "text": " • " }, { "text": "3:59" } ] } } }
                ],
                "overlay": { "musicItemThumbnailOverlayRenderer": { "content": { "musicPlayButtonRenderer": {
                    "accessibilityPlayData": { "accessibilityData": { "label": label } } } } } }
            } })
        };
        let root = serde_json::json!({ "contents": [ { "musicCardShelfRenderer": {
            "title": { "runs": [ { "text": "ヨルシカ" } ] },
            "onTap": { "browseEndpoint": { "browseId": "UCab" } },
            "contents": [
                row("aaaaaaaaaaa", "aaaaaaaaaaa - ヨルシカ を再生"),
                row("bbbbbbbbbbb", "bbbbbbbbbbb - n-buna を再生"),
            ]
        } } ] });

        let out = parse_search_response(&root);

        assert_eq!(out.tracks[0].artist_id.as_deref(), Some("UCab"));
        assert_eq!(out.tracks[0].artists[0].name, "ヨルシカ");
        assert_eq!(out.tracks[1].artist, "n-buna");
        assert_eq!(out.tracks[1].artist_id, None);
    }

    #[test]
    fn filtered_searches_answer_with_one_kind() {
        let albums = fixture(include_str!("../fixtures/search_filter_albums_ja.json"));
        let ids: Vec<_> = albums.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "MPREb_ipuNgUBADKP",
                "MPREb_kH0IloslCQi",
                "MPREb_NnSQrGZDyMk"
            ]
        );
        assert!(albums.tracks.is_empty() && albums.artists.is_empty() && albums.top.is_none());

        let artists = fixture(include_str!("../fixtures/search_filter_artists_en.json"));
        let names: Vec<_> = artists.artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Kendrick Lamar", "J. Cole", "SZA"]);
        assert!(artists.albums.is_empty() && artists.playlists.is_empty());
    }

    #[test]
    fn top_card_track_detects_explicit_badges_without_serialization() {
        let card_root = |badges: Value| {
            serde_json::json!({
                "contents": [{
                    "musicCardShelfRenderer": {
                        "title": { "runs": [{ "text": "Not Like Us" }] },
                        "subtitle": { "runs": [
                            { "text": "Song" },
                            { "text": " • " },
                            { "text": "Kendrick Lamar" },
                            { "text": " • " },
                            { "text": "4:34" }
                        ] },
                        "onTap": { "watchEndpoint": { "videoId": "T6eK-2OQtew" } },
                        "subtitleBadges": badges
                    }
                }]
            })
        };

        let explicit_icon = parse_search_response(&card_root(serde_json::json!([
            { "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } }
        ])));
        let Some(MusicSearchTop::Track(track)) = explicit_icon.top else {
            panic!("expected top track");
        };
        assert!(track.is_explicit);

        let explicit_label = parse_search_response(&card_root(serde_json::json!([
            { "musicInlineBadgeRenderer": {
                "accessibilityData": { "accessibilityData": { "label": "Explicit" } }
            } }
        ])));
        let Some(MusicSearchTop::Track(track)) = explicit_label.top else {
            panic!("expected top track");
        };
        assert!(track.is_explicit);

        let clean = parse_search_response(&card_root(serde_json::json!([
            { "musicInlineBadgeRenderer": {
                "icon": { "iconType": "MUSIC_PREMIUM" },
                "trackingParams": "EXPLICIT_LOOKING_TOKEN"
            } }
        ])));
        let Some(MusicSearchTop::Track(track)) = clean.top else {
            panic!("expected top track");
        };
        assert!(!track.is_explicit);
    }
}
