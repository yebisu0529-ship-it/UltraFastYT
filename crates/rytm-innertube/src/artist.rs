//! Artist and channel pages, and the pages behind their shelves.

use icu_normalizer::ComposingNormalizerBorrowed;
use rytm_core::{ArtistPage, ArtistShelf, CatalogCard, CatalogMore};
use serde_json::{Value, json};

use crate::cards;
use crate::error::{InnerTubeError, Result};
use crate::music::{MusicClient, locked_video_ids, track_from_list_item, visitor_of};
use crate::search::ARTISTS_FILTER;
use crate::util::{best_thumbnail_url, collect_by_keys, runs_text};

/// Pages of a long discography fetched before giving up (36 releases each).
const MAX_GRID_PAGES: usize = 10;

/// The artist page of `browseId`, or a plain channel's page (name, picture and its
/// shelves, no popular songs and no radio). `None` when the response is not a page.
pub fn parse_artist_page(root: &Value, id: &str) -> Option<ArtistPage> {
    let header = root.get("header")?;
    let header = header
        .get("musicImmersiveHeaderRenderer")
        .or_else(|| header.get("musicVisualHeaderRenderer"))?;
    // A channel's `thumbnail` is its banner; the picture of the channel sits in front.
    let thumbnail_url = header
        .pointer("/foregroundThumbnail/musicThumbnailRenderer")
        .and_then(best_thumbnail_url)
        .or_else(|| best_thumbnail_url(header))
        .unwrap_or_default();
    let mut page = ArtistPage {
        id: id.to_string(),
        name: text(header, "title")?,
        thumbnail_url,
        audience: text(header, "monthlyListenerCount"),
        description: text(header, "description"),
        shuffle_id: button_playlist(header, "playButton"),
        radio_id: button_playlist(header, "startRadioButton"),
        ..ArtistPage::default()
    };

    let sections = root
        .pointer(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
             /sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for section in sections {
        if let Some(shelf) = section.get("musicShelfRenderer") {
            if page.top_tracks.is_empty() {
                page.top_tracks = contents(shelf)
                    .filter_map(|row| row.get("musicResponsiveListItemRenderer"))
                    .filter_map(track_from_list_item)
                    .collect();
                page.top_tracks_id = shelf
                    .get("bottomEndpoint")
                    .and_then(cards::browse)
                    .map(|link| link.id.to_string());
            }
        } else if let Some(shelf) = section.get("musicCarouselShelfRenderer") {
            page.shelves.extend(carousel(shelf));
        } else if let Some(about) = section.get("musicDescriptionShelfRenderer") {
            page.description = text(about, "description").or(page.description);
        }
    }
    Some(page)
}

/// The releases of a "more" page, with the token of the next page.
pub fn parse_release_grid(root: &Value) -> (Vec<CatalogCard>, Option<String>) {
    let mut lists = Vec::new();
    for key in [
        "gridContinuation",
        "appendContinuationItemsAction",
        "gridRenderer",
    ] {
        collect_by_keys(root, &[key], &mut lists);
    }
    let Some(list) = lists.first() else {
        return (Vec::new(), None);
    };
    let items = list
        .get("items")
        .or_else(|| list.get("continuationItems"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let releases = items
        .iter()
        .filter_map(|item| item.get("musicTwoRowItemRenderer"))
        .filter_map(cards::catalog_card)
        .collect();
    (releases, cards::next_page(list, items))
}

fn carousel(shelf: &Value) -> Option<ArtistShelf> {
    let header = shelf.pointer("/header/musicCarouselShelfBasicHeaderRenderer")?;
    let items: Vec<CatalogCard> = contents(shelf)
        .filter_map(|item| {
            item.get("musicTwoRowItemRenderer")
                .or_else(|| item.get("musicResponsiveListItemRenderer"))
        })
        .filter_map(cards::catalog_card)
        .collect();
    if items.is_empty() {
        return None;
    }
    // Only lists and discographies can be loaded; a "more" that opens a channel sub-page
    // answers anonymous requests with an empty page.
    let more = header
        .pointer("/moreContentButton/buttonRenderer/navigationEndpoint")
        .and_then(cards::browse)
        .filter(|link| link.id.starts_with("MPADUC") || link.id.starts_with("VL"))
        .map(|link| CatalogMore {
            id: link.id.to_string(),
            params: link.params.map(str::to_string),
        });
    Some(ArtistShelf {
        title: text(header, "title")?,
        items,
        more,
    })
}

fn contents(shelf: &Value) -> impl Iterator<Item = &Value> {
    shelf
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn text(node: &Value, field: &str) -> Option<String> {
    let text = node.get(field).map(runs_text)?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn button_playlist(header: &Value, button: &str) -> Option<String> {
    header
        .get(button)?
        .pointer("/buttonRenderer/navigationEndpoint")
        .and_then(cards::watch_playlist_id)
        .map(str::to_string)
}

/// What two spellings of one artist name share: full-width letters, case, spacing,
/// punctuation and bracketed parts do not count.
fn name_key(name: &str) -> String {
    let folded = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(cards::strip_topic(name))
        .to_lowercase();
    let mut depth = 0u32;
    let mut key = String::new();
    for c in folded.chars() {
        match c {
            '(' | '[' | '【' => depth += 1,
            ')' | ']' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 && c.is_alphanumeric() => key.push(c),
            _ => {}
        }
    }
    // A name that is all brackets or symbols is compared as written.
    if key.is_empty() {
        return folded.split_whitespace().collect();
    }
    key
}

impl MusicClient {
    /// The artist or channel page of `id` (`UC…`).
    pub async fn artist(&self, id: &str) -> Result<ArtistPage> {
        let root = self.post("browse", json!({ "browseId": id })).await?;
        let mut page = parse_artist_page(&root, id)
            .ok_or_else(|| InnerTubeError::NotFound(format!("artist {id}")))?;
        if !self.is_premium() {
            // Signed-out and free accounts cannot play Premium-only / greyed-out songs.
            let locked = locked_video_ids(&root);
            page.top_tracks.retain(|t| !locked.contains(&t.id));
            for shelf in &mut page.shelves {
                shelf.items.retain(
                    |card| !matches!(card, CatalogCard::Track(t) if locked.contains(&t.id)),
                );
            }
        }
        Ok(page)
    }

    /// The artist called `name`, found through an artist search. A near miss is not taken:
    /// with no artist of exactly this name the answer is [`InnerTubeError::NotFound`].
    pub async fn find_artist(&self, name: &str) -> Result<ArtistPage> {
        let not_found = || InnerTubeError::NotFound(format!("artist {name}"));
        let wanted = name_key(name);
        if wanted.is_empty() {
            return Err(not_found());
        }
        let found = self.search_filtered(name, ARTISTS_FILTER).await?;
        let artist = found
            .artists
            .iter()
            .find(|artist| name_key(&artist.name) == wanted)
            .ok_or_else(not_found)?;
        self.artist(&artist.id).await
    }

    /// The rest of an artist shelf: every release of a discography, or every song or video
    /// of the list behind the shelf.
    pub async fn artist_releases(&self, more: &CatalogMore) -> Result<Vec<CatalogCard>> {
        if more.id.starts_with("VL") {
            let list = self.playlist(&more.id).await?;
            return Ok(list
                .tracks
                .into_iter()
                .map(|track| CatalogCard::Track(Box::new(track)))
                .collect());
        }
        let mut body = json!({ "browseId": more.id });
        if let Some(params) = &more.params {
            body["params"] = json!(params);
        }
        let first = self.post("browse", body).await?;
        let visitor = visitor_of(&first);
        let (mut releases, mut token) = parse_release_grid(&first);
        for _ in 1..MAX_GRID_PAGES {
            let Some(current) = token.take() else {
                break;
            };
            let page = self.post_continuation(&current, visitor.as_deref()).await?;
            let (next_releases, next) = parse_release_grid(&page);
            releases.extend(next_releases);
            token = next;
        }
        if releases.is_empty() {
            return Err(InnerTubeError::NotFound(format!("releases {}", more.id)));
        }
        Ok(releases)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str, id: &str) -> ArtistPage {
        parse_artist_page(&serde_json::from_str(text).unwrap(), id).unwrap()
    }

    fn albums(shelf: &ArtistShelf) -> Vec<&str> {
        shelf
            .items
            .iter()
            .filter_map(|card| match card {
                CatalogCard::Album(album) => Some(album.title.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_japanese_artist_page_has_popular_songs_and_shelves_in_order() {
        let page = page(
            include_str!("../fixtures/artist_ja.json"),
            "UCC_OGcKdYY-aWFvVMFVGbzw",
        );

        assert_eq!(page.name, "米津玄師");
        assert_eq!(page.audience.as_deref(), Some("月間視聴者数: 5410万 人"));
        assert_eq!(page.radio_id.as_deref(), Some("RDEMkgC1iDAF0gy_j4DIpgz7ew"));
        assert_eq!(
            page.shuffle_id.as_deref(),
            Some("RDAOkgC1iDAF0gy_j4DIpgz7ew")
        );
        assert_eq!(
            page.top_tracks_id.as_deref(),
            Some("VLOLAK5uy_nRQjWV3iNsmlEmaWyGzAplgaNpAC2DEFE")
        );
        assert_eq!(page.top_tracks.len(), 3);
        let duet = &page.top_tracks[2];
        assert_eq!(duet.title, "JANE DOE");
        assert_eq!(duet.artist, "米津玄師、宇多田ヒカル");
        let ids: Vec<_> = duet.artists.iter().map(|a| a.id.as_deref()).collect();
        assert_eq!(
            ids,
            [
                Some("UCC_OGcKdYY-aWFvVMFVGbzw"),
                Some("UCfDndVwpf3tOF-vDmFQveog")
            ]
        );
        assert_eq!(duet.album.as_deref(), Some("JANE DOE"));
        assert_eq!(duet.album_id.as_deref(), Some("MPREb_4dYKiwWNeBk"));

        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "アルバム",
                "シングルと EP",
                "動画",
                "おすすめのアーティスト"
            ]
        );
        assert_eq!(albums(&page.shelves[0]), ["LOST CORNER", "STRAY SHEEP"]);
        assert_eq!(page.shelves[0].more, None);
        assert_eq!(
            page.shelves[1].more,
            Some(CatalogMore {
                id: "MPADUCC_OGcKdYY-aWFvVMFVGbzw".into(),
                params: Some("ggMIegYIAhoCAQI%3D".into()),
            })
        );
        let CatalogCard::Album(single) = &page.shelves[1].items[0] else {
            panic!("not an album");
        };
        assert_eq!(single.release_kind.as_deref(), Some("シングル"));
        assert_eq!(single.year.as_deref(), Some("2026年"));
        assert_eq!(single.artist, None);
        assert!(
            matches!(&page.shelves[2].items[0], CatalogCard::Track(t) if t.id == "khwBi-fJ1Wo")
        );
        assert!(
            matches!(&page.shelves[3].items[1], CatalogCard::Artist(a) if a.name == "King Gnu")
        );
    }

    #[test]
    fn a_shelf_offers_more_only_when_more_can_be_loaded() {
        let shelf = |id: &str| {
            json!({ "header": { "musicCarouselShelfBasicHeaderRenderer": {
                    "title": { "runs": [ { "text": "Live performances" } ] },
                    "moreContentButton": { "buttonRenderer": { "navigationEndpoint": {
                        "browseEndpoint": { "browseId": id, "params": "6gPg" } } } } } },
                "contents": [ { "musicTwoRowItemRenderer": {
                    "title": { "runs": [ { "text": "Video" } ] },
                    "navigationEndpoint": { "watchEndpoint": { "videoId": "aaaaaaaaaaa" } } } } ] })
        };

        assert!(carousel(&shelf("VLOLAK5uy_x")).unwrap().more.is_some());
        assert_eq!(
            carousel(&shelf("UCprAFmT0C6O4X0ToEXpeFTQ")).unwrap().more,
            None
        );
    }

    #[test]
    fn an_english_artist_page_keeps_both_credits_of_a_duet() {
        let page = page(
            include_str!("../fixtures/artist_en.json"),
            "UCprAFmT0C6O4X0ToEXpeFTQ",
        );

        assert_eq!(page.name, "Kendrick Lamar");
        let first = &page.top_tracks[0];
        assert_eq!(first.artist, "Kendrick Lamar & SZA");
        let names: Vec<_> = first.artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Kendrick Lamar", "SZA"]);
        assert!(first.is_explicit);
        assert_eq!(page.shelves[0].title, "Albums");
    }

    #[test]
    fn an_official_channel_page_still_offers_the_radio() {
        let page = page(
            include_str!("../fixtures/artist_official_channel_ja.json"),
            "UCUCeZaZeJbEYAAzvMgrKOPQ",
        );

        assert_eq!(page.radio_id.as_deref(), Some("RDEMkgC1iDAF0gy_j4DIpgz7ew"));
        assert_eq!(page.name, "米津玄師");
    }

    #[test]
    fn a_plain_channel_has_a_name_and_picture_but_no_songs_or_radio() {
        let page = page(
            include_str!("../fixtures/user_channel_en.json"),
            "UCDVYQ4Zhbm3S2dlz7P1GBDg",
        );

        assert_eq!(page.name, "NFL");
        assert!(!page.thumbnail_url.is_empty());
        assert!(page.top_tracks.is_empty());
        assert_eq!(page.radio_id, None);
        assert_eq!(page.shuffle_id, None);
    }

    #[test]
    fn a_discography_page_lists_the_releases() {
        let root = serde_json::from_str(include_str!(
            "../fixtures/artist_discography_singles_ja.json"
        ))
        .unwrap();

        let (releases, next) = parse_release_grid(&root);

        assert_eq!(next, None);
        assert_eq!(releases.len(), 3);
        assert!(releases.iter().all(|card| matches!(card,
            CatalogCard::Album(a) if a.release_kind.as_deref() == Some("シングル"))));
    }

    #[test]
    fn an_empty_answer_is_not_a_page() {
        let empty =
            serde_json::from_str(include_str!("../fixtures/browse_empty_page.json")).unwrap();
        assert_eq!(parse_artist_page(&empty, "UC1"), None);
        assert!(parse_release_grid(&empty).0.is_empty());
    }

    #[test]
    fn names_compare_without_width_case_spacing_or_brackets() {
        assert_eq!(name_key("Ｈａｒａ　Ｎｏｄａ"), name_key("hara noda"));
        assert_eq!(name_key("ヨルシカ (Yorushika)"), name_key("ヨルシカ"));
        assert_eq!(name_key("ヨルシカ - Topic"), name_key("ヨルシカ"));
        assert_eq!(name_key("BUMP OF CHICKEN"), name_key("bumpofchicken"));
        assert_ne!(name_key("Utada"), name_key("Hikaru Utada"));
        assert_eq!(name_key("!!!"), "!!!");
    }
}
