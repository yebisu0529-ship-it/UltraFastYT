//! Each way an id or a name turns into a catalog page, against a local server standing in
//! for YouTube Music.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::error::InnerTubeError;
use crate::music::MusicClient;
use crate::search::ARTISTS_FILTER;

struct Fake {
    client: MusicClient,
    asked: Arc<Mutex<Vec<String>>>,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().clone()
    }
}

/// Answers a request with the first route for its endpoint whose marker is in the body,
/// anything else with an empty page. `asked` records `endpoint marker` per request.
async fn fake(routes: Vec<(&'static str, &'static str, Value)>) -> Fake {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = MusicClient::new("en-US")
        .with_api_base(format!("http://{}", listener.local_addr().unwrap()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                let n = socket.read(&mut chunk).await.unwrap_or(0);
                request.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&request);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(str::trim)
                                .and_then(|v| v.parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if body.len() >= length || n == 0 {
                        break body.to_string();
                    }
                }
                if n == 0 {
                    break String::new();
                }
            };
            let head = String::from_utf8_lossy(&request).into_owned();
            let route = routes.iter().find(|(endpoint, marker, _)| {
                head.starts_with(&format!("POST /{endpoint}?")) && body.contains(marker)
            });
            log.lock().push(match route {
                Some((endpoint, marker, _)) => format!("{endpoint} {marker}"),
                None => format!("unrouted {body}"),
            });
            seen.lock().push(body.clone());
            let answer = route
                .map(|(_, _, answer)| answer.clone())
                .unwrap_or_else(|| json!({ "microformat": {} }))
                .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    Fake {
        client,
        asked,
        bodies,
    }
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

const ALBUM: &str = "MPREb_kvF2OjEx8UG";
const ALBUM_LIST: &str = "OLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ";
const ALBUM_ROUTE: &str = "\"browseId\":\"MPREb_kvF2OjEx8UG\"";
const LIST_ROUTE: &str = "\"browseId\":\"VLOLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ\"";

fn album_page() -> Value {
    fixture(include_str!("../fixtures/album_en_many_artists.json"))
}

fn album_list() -> Value {
    fixture(include_str!("../fixtures/album_en_as_vlolak_playlist.json"))
}

#[tokio::test]
async fn an_album_id_fetches_the_page_then_the_audio_list_for_its_video_rows() {
    let fake = fake(vec![
        ("browse", ALBUM_ROUTE, album_page()),
        ("browse", LIST_ROUTE, album_list()),
    ])
    .await;

    let album = fake.client.album(ALBUM).await.unwrap();

    assert_eq!(album.tracks[1].track.id, "vdXsLt0o_9g");
    assert_eq!(
        fake.asked(),
        [
            format!("browse {ALBUM_ROUTE}"),
            format!("browse {LIST_ROUTE}")
        ]
    );
}

#[tokio::test]
async fn an_album_playlist_id_resolves_to_the_album_page() {
    let fake = fake(vec![
        ("browse", LIST_ROUTE, album_list()),
        ("browse", ALBUM_ROUTE, album_page()),
    ])
    .await;

    for id in [ALBUM_LIST.to_string(), format!("VL{ALBUM_LIST}")] {
        let album = fake.client.album(&id).await.unwrap();

        assert_eq!(album.id, ALBUM);
        assert_eq!(album.tracks[3].track.id, "GCvj5PNGL34");
    }
    // The list that named the album is reused for the audio versions.
    assert_eq!(fake.asked().len(), 4, "{:?}", fake.asked());
}

#[tokio::test]
async fn an_album_playlist_whose_list_is_empty_is_found_through_its_queue() {
    let queue = json!({ "contents": { "playlistPanelRenderer": { "contents": [
        { "playlistPanelVideoRenderer": {
            "videoId": "QpOkxBeng2I",
            "title": { "runs": [ { "text": "Black Panther" } ] },
            "longBylineText": { "runs": [
                { "text": "Kendrick Lamar" }, { "text": " • " },
                { "text": "Black Panther", "navigationEndpoint": { "browseEndpoint": { "browseId": ALBUM } } }
            ] }
        } }
    ] } } });
    let fake = fake(vec![
        (
            "next",
            "\"playlistId\":\"OLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ\"",
            queue,
        ),
        ("browse", ALBUM_ROUTE, album_page()),
    ])
    .await;

    let album = fake.client.album(ALBUM_LIST).await.unwrap();

    assert_eq!(album.id, ALBUM);
}

#[tokio::test]
async fn a_missing_album_is_not_found() {
    let fake = fake(Vec::new()).await;

    let error = fake.client.album("MPREb_gone").await.unwrap_err();

    assert!(matches!(error, InnerTubeError::NotFound(_)), "{error}");
}

fn kendrick() -> Value {
    fixture(include_str!("../fixtures/artist_en.json"))
}

const KENDRICK: &str = "UCprAFmT0C6O4X0ToEXpeFTQ";
const KENDRICK_ROUTE: &str = "\"browseId\":\"UCprAFmT0C6O4X0ToEXpeFTQ\"";

#[tokio::test]
async fn an_artist_id_is_one_request() {
    let fake = fake(vec![("browse", KENDRICK_ROUTE, kendrick())]).await;

    let artist = fake.client.artist(KENDRICK).await.unwrap();

    assert_eq!(artist.name, "Kendrick Lamar");
    assert_eq!(fake.asked().len(), 1);
}

#[tokio::test]
async fn an_artist_name_is_searched_among_artists_and_must_match_it() {
    let search = fixture(include_str!("../fixtures/search_filter_artists_en.json"));
    let fake = fake(vec![
        ("search", ARTISTS_FILTER, search),
        ("browse", KENDRICK_ROUTE, kendrick()),
    ])
    .await;

    let artist = fake.client.find_artist("kendrick  LAMAR").await.unwrap();

    assert_eq!(artist.id, KENDRICK);
    let error = fake.client.find_artist("Kendrick").await.unwrap_err();
    assert!(matches!(error, InnerTubeError::NotFound(_)), "{error}");
    // The near miss opened no page.
    assert_eq!(
        fake.asked(),
        [
            format!("search {ARTISTS_FILTER}"),
            format!("browse {KENDRICK_ROUTE}"),
            format!("search {ARTISTS_FILTER}"),
        ]
    );
}

#[tokio::test]
async fn a_shelf_with_more_releases_is_fetched_with_its_params() {
    let fake = fake(vec![(
        "browse",
        "\"params\":\"ggMIegYIAhoCAQI%3D\"",
        fixture(include_str!(
            "../fixtures/artist_discography_singles_ja.json"
        )),
    )])
    .await;

    let releases = fake
        .client
        .artist_releases(&rytm_core::CatalogMore {
            id: "MPADUCC_OGcKdYY-aWFvVMFVGbzw".into(),
            params: Some("ggMIegYIAhoCAQI%3D".into()),
        })
        .await
        .unwrap();

    assert_eq!(releases.len(), 3);
}

fn row(id: &str) -> Value {
    json!({ "musicResponsiveListItemRenderer": {
        "playlistItemData": { "videoId": id },
        "flexColumns": [ { "musicResponsiveListItemFlexColumnRenderer": {
            "text": { "runs": [ { "text": id } ] } } } ]
    } })
}

fn continuation(token: &str) -> Value {
    json!({ "continuationItemRenderer": { "continuationEndpoint": {
        "continuationCommand": { "token": token } } } })
}

#[tokio::test]
async fn a_long_playlist_is_read_to_its_last_page() {
    let first = json!({ "responseContext": { "visitorData": "visitor-1" },
        "contents": { "musicPlaylistShelfRenderer": {
        "contents": [ row("aaaaaaaaaaa"), continuation("page-2") ] } } });
    let second = json!({ "onResponseReceivedActions": [ { "appendContinuationItemsAction": {
        "continuationItems": [ row("bbbbbbbbbbb"), continuation("page-3") ] } } ] });
    let third = json!({ "continuationContents": { "musicPlaylistShelfContinuation": {
        "contents": [ row("ccccccccccc") ] } } });
    let fake = fake(vec![
        ("browse", "\"continuation\":\"page-2\"", second),
        ("browse", "\"continuation\":\"page-3\"", third),
        ("browse", "\"browseId\":\"VLPLlong\"", first),
    ])
    .await;

    let ids = |tracks: Vec<rytm_core::Track>| tracks.into_iter().map(|t| t.id).collect::<Vec<_>>();
    let whole = fake.client.playlist("PLlong").await.unwrap();
    let preview = fake.client.playlist_first_page("PLlong").await.unwrap();

    assert_eq!(
        ids(whole.tracks),
        ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"]
    );
    assert_eq!(ids(preview.tracks), ["aaaaaaaaaaa"]);
    let followups: Vec<_> = fake
        .bodies
        .lock()
        .iter()
        .filter(|body| body.contains("\"continuation\""))
        .cloned()
        .collect();
    assert_eq!(followups.len(), 2);
    assert!(
        followups
            .iter()
            .all(|body| body.contains("\"visitorData\":\"visitor-1\"")),
        "{followups:?}"
    );
}

#[tokio::test]
async fn an_empty_playlist_answer_is_not_an_empty_list() {
    let fake = fake(Vec::new()).await;

    let error = fake.client.playlist("MPREb_kH0IloslCQi").await.unwrap_err();

    assert!(matches!(error, InnerTubeError::NotFound(_)), "{error}");
}
