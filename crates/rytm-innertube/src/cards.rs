//! Pieces of YouTube Music responses shared by the track, search, artist and album
//! parsers: bylines, credited artists, links and the cards of a shelf.

use rytm_core::{AlbumCard, ArtistCard, ArtistRef, CatalogCard, MusicShelfPlaylist};
use serde_json::Value;

use crate::music::{is_noise_meta_token, track_from_item};
use crate::util::{best_thumbnail_url, runs_text, walk};

const PAGE_TYPE_PATH: [&str; 3] = [
    "browseEndpointContextSupportedConfigs",
    "browseEndpointContextMusicConfig",
    "pageType",
];

#[derive(Debug, Clone, Copy)]
pub(crate) struct Browse<'a> {
    pub id: &'a str,
    pub page_type: &'a str,
    pub params: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkKind {
    Album,
    Artist,
    /// A channel that uploads videos but is not an artist.
    Channel,
    Playlist,
    /// Podcasts and other pages the music catalog does not show.
    Other,
}

impl Browse<'_> {
    pub(crate) fn kind(&self) -> LinkKind {
        match self.page_type {
            "MUSIC_PAGE_TYPE_ALBUM" => LinkKind::Album,
            "MUSIC_PAGE_TYPE_ARTIST" => LinkKind::Artist,
            "MUSIC_PAGE_TYPE_USER_CHANNEL" => LinkKind::Channel,
            "MUSIC_PAGE_TYPE_PLAYLIST" => LinkKind::Playlist,
            "" if self.id.starts_with("MPRE") => LinkKind::Album,
            "" if self.id.starts_with("UC") => LinkKind::Artist,
            "" if ["VL", "PL", "RD", "OLAK"]
                .iter()
                .any(|p| self.id.starts_with(p)) =>
            {
                LinkKind::Playlist
            }
            _ => LinkKind::Other,
        }
    }
}

/// The page an `navigationEndpoint` or `onTap` object opens.
pub(crate) fn browse(endpoint: &Value) -> Option<Browse<'_>> {
    let target = endpoint.get("browseEndpoint")?;
    Some(Browse {
        id: target
            .get("browseId")?
            .as_str()
            .filter(|id| !id.is_empty())?,
        page_type: walk(target, &PAGE_TYPE_PATH)
            .and_then(Value::as_str)
            .unwrap_or_default(),
        params: target.get("params").and_then(Value::as_str),
    })
}

/// The page a card or row opens: its own link, else the link on its title.
pub(crate) fn item_browse(item: &Value) -> Option<Browse<'_>> {
    item.get("navigationEndpoint").and_then(browse).or_else(|| {
        flex_runs(item, 0)
            .first()?
            .get("navigationEndpoint")
            .and_then(browse)
    })
}

pub(crate) fn watch_playlist_id(endpoint: &Value) -> Option<&str> {
    ["watchEndpoint", "watchPlaylistEndpoint"]
        .iter()
        .find_map(|key| endpoint.get(key)?.get("playlistId")?.as_str())
}

pub(crate) fn runs(text: &Value) -> &[Value] {
    text.get("runs")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn flex_column(item: &Value, column: usize) -> Option<&Value> {
    item.get("flexColumns")?
        .get(column)?
        .pointer("/musicResponsiveListItemFlexColumnRenderer/text")
}

fn flex_runs(item: &Value, column: usize) -> &[Value] {
    flex_column(item, column).map_or(&[], runs)
}

/// One run of a byline, or the part of a run between two bullets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Piece<'a> {
    pub text: &'a str,
    pub link: Option<Browse<'a>>,
}

/// A byline split at its bullets: artists, then album, then year or play count.
pub(crate) type Segments<'a> = Vec<Vec<Piece<'a>>>;

pub(crate) fn segments(text: &Value) -> Segments<'_> {
    let mut out: Segments<'_> = vec![Vec::new()];
    if let Some(plain) = text.as_str() {
        push_pieces(&mut out, plain, None);
    } else if let Some(simple) = text.get("simpleText").and_then(Value::as_str) {
        push_pieces(&mut out, simple, None);
    }
    for run in runs(text) {
        let Some(value) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        push_pieces(
            &mut out,
            value,
            run.get("navigationEndpoint").and_then(browse),
        );
    }
    out.retain(|segment| !segment.is_empty());
    out
}

fn push_pieces<'a>(out: &mut Segments<'a>, text: &'a str, link: Option<Browse<'a>>) {
    let split = text.contains(['•', '·']);
    for (index, part) in text.split(['•', '·']).enumerate() {
        if index > 0 {
            out.push(Vec::new());
        }
        let part = if split { part.trim() } else { part };
        if !part.is_empty()
            && let Some(segment) = out.last_mut()
        {
            segment.push(Piece { text: part, link });
        }
    }
}

/// The meta columns of a list row (everything after the title), or the subtitle of a card.
pub(crate) fn item_meta(item: &Value) -> Segments<'_> {
    match item.get("flexColumns").and_then(Value::as_array) {
        Some(columns) => (1..columns.len())
            .filter_map(|column| flex_column(item, column))
            .flat_map(segments)
            .collect(),
        None => item.get("subtitle").map(segments).unwrap_or_default(),
    }
}

pub(crate) fn item_title(item: &Value) -> Option<String> {
    let title = match item.get("flexColumns") {
        Some(_) => flex_column(item, 0).map(runs_text),
        None => item.get("title").map(runs_text),
    }?;
    let title = title.trim();
    (!title.is_empty()).then(|| title.to_string())
}

pub(crate) fn segment_text(segment: &[Piece<'_>]) -> String {
    let joined: String = segment.iter().map(|piece| piece.text).collect();
    joined.trim().to_string()
}

pub(crate) fn strip_topic(name: &str) -> &str {
    name.strip_suffix(" - Topic").unwrap_or(name).trim()
}

pub(crate) fn is_year(text: &str) -> bool {
    let digits = text.trim().trim_end_matches('年');
    digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit())
}

fn channel_id<'a>(piece: &Piece<'a>) -> Option<&'a str> {
    piece
        .link
        .map(|link| link.id)
        .filter(|id| id.starts_with("UC"))
}

pub(crate) fn names_a_channel(segment: &[Piece<'_>]) -> bool {
    segment.iter().any(|piece| channel_id(piece).is_some())
}

/// A `、`, `, ` or ` & ` run between two names.
fn is_joiner(text: &str) -> bool {
    !text.chars().any(char::is_alphanumeric)
        || (text.starts_with(char::is_whitespace) && text.ends_with(char::is_whitespace))
}

/// The artists a byline segment names one by one. A name without a link has no id.
pub(crate) fn credits(segment: &[Piece<'_>]) -> Vec<ArtistRef> {
    segment
        .iter()
        .filter_map(|piece| {
            let id = channel_id(piece);
            if id.is_none() && is_joiner(piece.text) {
                return None;
            }
            let name = strip_topic(piece.text.trim());
            (!name.is_empty()).then(|| ArtistRef {
                name: name.to_string(),
                id: id.map(str::to_string),
            })
        })
        .collect()
}

#[derive(Debug, Default)]
pub(crate) struct Byline {
    pub artist: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<String>,
    pub album_id: Option<String>,
}

impl Byline {
    pub(crate) fn artist_id(&self) -> Option<String> {
        self.artists.iter().find_map(|artist| artist.id.clone())
    }
}

/// `segments` of a track's byline or meta columns, without its title.
///
/// The artists are the segment that links a channel, else the first one that is not a kind
/// ("Song"), a length or a play count. The album is a linked album, else the segment after
/// the artists.
pub(crate) fn byline(segments: &[Vec<Piece<'_>>]) -> Byline {
    let at = segments
        .iter()
        .position(|segment| names_a_channel(segment))
        .or_else(|| {
            segments
                .iter()
                .position(|segment| !is_noise_meta_token(&segment_text(segment)))
        });
    let linked_album = segments.iter().flatten().find(|piece| {
        piece
            .link
            .is_some_and(|link| link.id.starts_with("MPRE") || link.id.starts_with("OLAK"))
    });
    let (album, album_id) = match linked_album {
        Some(piece) => (
            Some(piece.text.trim().to_string()),
            piece.link.map(|link| link.id.to_string()),
        ),
        None => (
            at.and_then(|at| {
                segments[at + 1..]
                    .iter()
                    .map(|segment| segment_text(segment))
                    .find(|text| !is_noise_meta_token(text) && !is_year(text))
            }),
            None,
        ),
    };
    Byline {
        artist: at
            .map(|at| strip_topic(&segment_text(&segments[at])).to_string())
            .unwrap_or_default(),
        artists: at.map(|at| credits(&segments[at])).unwrap_or_default(),
        album,
        album_id,
    }
}

/// A card or row as what it links to: an album, an artist, a playlist or a song.
pub(crate) fn catalog_card(item: &Value) -> Option<CatalogCard> {
    let Some(link) = item_browse(item) else {
        return track_from_item(item).map(|track| CatalogCard::Track(Box::new(track)));
    };
    match link.kind() {
        LinkKind::Album => album_card(item, link.id).map(CatalogCard::Album),
        LinkKind::Artist | LinkKind::Channel => artist_card(item, link.id).map(CatalogCard::Artist),
        LinkKind::Playlist => playlist_card(item, link.id).map(CatalogCard::Playlist),
        LinkKind::Other => None,
    }
}

pub(crate) fn album_card(item: &Value, id: &str) -> Option<AlbumCard> {
    let meta = item_meta(item);
    album_card_from(item_title(item)?, &meta, id, thumbnail(item))
}

/// `meta` is `kind • artists • year`; any of the three may be missing.
pub(crate) fn album_card_from(
    title: String,
    meta: &[Vec<Piece<'_>>],
    id: &str,
    thumbnail_url: String,
) -> Option<AlbumCard> {
    let mut year = None;
    let rest: Vec<&Vec<Piece<'_>>> = meta
        .iter()
        .filter(|segment| {
            let text = segment_text(segment);
            let dated = is_year(&text);
            if dated {
                year = Some(text);
            }
            !dated
        })
        .collect();
    let linked = rest.iter().position(|segment| names_a_channel(segment));
    let release_kind = rest
        .first()
        .filter(|_| linked != Some(0))
        .map(|segment| segment_text(segment));
    let artist = linked
        .or_else(|| (rest.len() > 1).then_some(1))
        .map(|at| rest[at].as_slice());
    Some(AlbumCard {
        id: id.to_string(),
        title,
        artist: artist.map(segment_text),
        artist_id: artist.and_then(|segment| credits(segment).into_iter().find_map(|a| a.id)),
        year,
        release_kind,
        thumbnail_url,
    })
}

pub(crate) fn artist_card(item: &Value, id: &str) -> Option<ArtistCard> {
    Some(ArtistCard {
        id: id.to_string(),
        name: item_title(item)?,
        subtitle: joined(&item_meta(item)),
        thumbnail_url: thumbnail(item),
    })
}

pub(crate) fn playlist_card(item: &Value, id: &str) -> Option<MusicShelfPlaylist> {
    Some(MusicShelfPlaylist {
        id: id.to_string(),
        title: item_title(item)?,
        subtitle: joined(&item_meta(item)),
        thumbnail_url: thumbnail(item),
    })
}

/// The segments of a subtitle back as one line.
pub(crate) fn joined(segments: &[Vec<Piece<'_>>]) -> Option<String> {
    let line = segments
        .iter()
        .map(|segment| segment_text(segment))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");
    (!line.is_empty()).then_some(line)
}

pub(crate) fn thumbnail(item: &Value) -> String {
    best_thumbnail_url(item).unwrap_or_default()
}

/// The token of the page after this one: `items` are the rows of `list`, the newer shape
/// puts a `continuationItemRenderer` last, the older one hangs `continuations` on the list.
pub(crate) fn next_page(list: &Value, items: &[Value]) -> Option<String> {
    items
        .last()
        .and_then(|item| {
            item.pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
        })
        .or_else(|| list.pointer("/continuations/0/nextContinuationData/continuation"))
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_audience_of_a_live_stream_is_not_its_album() {
        for audience in ["6407 人が視聴中", "6.4K watching"] {
            let channel = json!({ "browseEndpoint": { "browseId": "UCSJ4gkVC6NrvII8umztf0Ow" } });
            let card = json!({ "subtitle": { "runs": [
                { "text": "Lofi Girl", "navigationEndpoint": channel },
                { "text": " • " },
                { "text": audience },
            ] } });
            let line = byline(&item_meta(&card));
            assert_eq!(line.artist, "Lofi Girl");
            assert_eq!(line.album, None);
        }
    }
}
