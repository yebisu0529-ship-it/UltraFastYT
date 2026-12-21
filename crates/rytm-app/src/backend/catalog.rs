//! Artist pages, album pages and search: fetched from YouTube Music, kept for a while, and
//! dressed with what this device knows (likes, downloads, songs that failed to play).

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::Mutex;
use rytm_core::{
    AlbumPage, ArtistPage, CatalogCard, CatalogMore, MusicSearchResults, MusicSearchTop, Playlist,
    Track,
};
use rytm_innertube::search::{ALBUMS_FILTER, ARTISTS_FILTER};
use rytm_server::{BackendError, BackendResult};

use super::{LiveBackend, map_innertube_err};

const ARTIST_TTL: Duration = Duration::from_secs(300);
const ALBUM_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_PAGES_KEPT: usize = 32;

pub(super) struct Catalog {
    artists: PageCache<ArtistPage>,
    releases: PageCache<Vec<CatalogCard>>,
    albums: PageCache<AlbumPage>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            artists: PageCache::new(ARTIST_TTL),
            releases: PageCache::new(ARTIST_TTL),
            albums: PageCache::new(ALBUM_TTL),
        }
    }
}

/// Pages by key: at most [`MAX_PAGES_KEPT`], each until it expires or the account or
/// language changes, with one request at a time per key.
struct PageCache<T> {
    ttl: Duration,
    slots: Mutex<HashMap<String, Slot<T>>>,
}

struct Slot<T> {
    used: Instant,
    page: Arc<tokio::sync::Mutex<Option<Fetched<T>>>>,
}

struct Fetched<T> {
    at: Instant,
    generation: u64,
    page: T,
}

impl<T: Clone> PageCache<T> {
    fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            slots: Mutex::default(),
        }
    }

    async fn get_or_fetch(
        &self,
        key: &str,
        generation: impl Fn() -> u64,
        fetch: impl Future<Output = BackendResult<T>>,
    ) -> BackendResult<T> {
        let slot = self.slot(key);
        let mut kept = slot.lock().await;
        let current = generation();
        if let Some(fetched) = kept.as_ref()
            && fetched.generation == current
            && fetched.at.elapsed() < self.ttl
        {
            return Ok(fetched.page.clone());
        }
        let page = fetch.await?;
        // A sign-in or language change while it was on its way makes it stale.
        if generation() == current {
            *kept = Some(Fetched {
                at: Instant::now(),
                generation: current,
                page: page.clone(),
            });
        }
        Ok(page)
    }

    fn slot(&self, key: &str) -> Arc<tokio::sync::Mutex<Option<Fetched<T>>>> {
        let mut slots = self.slots.lock();
        if !slots.contains_key(key)
            && slots.len() >= MAX_PAGES_KEPT
            && let Some(oldest) = slots
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .map(|(key, _)| key.clone())
        {
            slots.remove(&oldest);
        }
        let slot = slots.entry(key.to_string()).or_insert_with(|| Slot {
            used: Instant::now(),
            page: Arc::default(),
        });
        slot.used = Instant::now();
        slot.page.clone()
    }
}

impl LiveBackend {
    fn catalog_generation(&self) -> u64 {
        self.inner.feed_cache_gen.load(Ordering::Acquire)
    }

    pub(super) async fn catalog_search(
        &self,
        query: &str,
        filter: &str,
    ) -> BackendResult<MusicSearchResults> {
        if query.trim().is_empty() {
            return Ok(MusicSearchResults::default());
        }
        let filter = filter.trim().to_ascii_lowercase();
        let it = self.innertube();
        let mut results = match filter.as_str() {
            "albums" => it.music.search_filtered(query, ALBUMS_FILTER).await,
            "artists" => it.music.search_filtered(query, ARTISTS_FILTER).await,
            _ => it.music_search(query).await,
        }
        .map_err(map_innertube_err)?;

        if matches!(filter.as_str(), "songs" | "videos" | "playlists") {
            results.top = None;
            results.artists.clear();
            results.albums.clear();
        }
        match filter.as_str() {
            "songs" => results.playlists.clear(),
            "playlists" => results.tracks.clear(),
            _ => {}
        }
        self.filter_unplayable_tracks(&mut results.tracks);
        self.hydrate_tracks(&mut results.tracks);
        if let Some(MusicSearchTop::Track(track)) = &mut results.top {
            self.hydrate_tracks(std::slice::from_mut(track.as_mut()));
        }
        Ok(results)
    }

    /// By `id` when there is one, else the artist of exactly that `name`.
    pub(super) async fn catalog_artist(
        &self,
        id: Option<String>,
        name: Option<String>,
    ) -> BackendResult<ArtistPage> {
        let given = |value: Option<String>| {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let it = self.innertube();
        let generation = || self.catalog_generation();
        let artists = &self.inner.catalog.artists;
        let mut page = match (given(id), given(name)) {
            (Some(id), _) if id.starts_with("UC") => {
                let fetch = async { it.music.artist(&id).await.map_err(map_innertube_err) };
                artists.get_or_fetch(&id, generation, fetch).await?
            }
            (Some(id), _) => {
                return Err(BackendError::bad_request(format!("not an artist id: {id}")));
            }
            (None, Some(name)) => {
                let fetch = async { it.music.find_artist(&name).await.map_err(map_innertube_err) };
                artists
                    .get_or_fetch(&format!("name:{name}"), generation, fetch)
                    .await?
            }
            (None, None) => {
                return Err(BackendError::bad_request("an artist needs an id or a name"));
            }
        };
        self.filter_unplayable_tracks(&mut page.top_tracks);
        self.hydrate_tracks(&mut page.top_tracks);
        for shelf in &mut page.shelves {
            self.dress_cards(&mut shelf.items);
        }
        Ok(page)
    }

    pub(super) async fn catalog_releases(
        &self,
        more: CatalogMore,
    ) -> BackendResult<Vec<CatalogCard>> {
        if !more.id.starts_with("MPADUC") && !more.id.starts_with("VL") {
            return Err(BackendError::bad_request(format!(
                "not an artist shelf: {}",
                more.id
            )));
        }
        let it = self.innertube();
        let key = format!("{} {}", more.id, more.params.as_deref().unwrap_or_default());
        let fetch = async {
            it.music
                .artist_releases(&more)
                .await
                .map_err(map_innertube_err)
        };
        let mut cards = self
            .inner
            .catalog
            .releases
            .get_or_fetch(&key, || self.catalog_generation(), fetch)
            .await?;
        self.dress_cards(&mut cards);
        Ok(cards)
    }

    /// `id` is an album (`MPREb_…`) or an album's playlist (`OLAK5uy_…`, `VLOLAK5uy_…`).
    pub(super) async fn catalog_album(&self, id: &str) -> BackendResult<AlbumPage> {
        let id = id.trim();
        let playlist_id = id.strip_prefix("VL").unwrap_or(id);
        if !id.starts_with("MPRE") && !playlist_id.starts_with("OLAK") {
            return Err(BackendError::bad_request(format!("not an album id: {id}")));
        }
        let it = self.innertube();
        let fetch = async { it.music.album(id).await.map_err(map_innertube_err) };
        let mut page = self
            .inner
            .catalog
            .albums
            .get_or_fetch(id, || self.catalog_generation(), fetch)
            .await?;

        let mut tracks: Vec<Track> = page.tracks.iter().map(|row| row.track.clone()).collect();
        self.hydrate_tracks(&mut tracks);
        for (row, track) in page.tracks.iter_mut().zip(tracks) {
            row.track = track;
        }
        if !it.is_premium() {
            // Rows that already failed to play here stay on the page, greyed out.
            let unplayable = self.inner.unplayable_ids.read();
            for row in &mut page.tracks {
                row.playable &= !unplayable.contains(&row.track.id);
            }
        }
        Ok(page)
    }

    /// An album for callers that open playlists: its playable songs under its name and cover.
    pub(super) async fn catalog_album_playlist(&self, id: &str) -> BackendResult<Playlist> {
        let album = self.catalog_album(id).await?;
        let tracks: Vec<Track> = album
            .tracks
            .into_iter()
            .filter(|row| row.playable)
            .map(|row| row.track)
            .collect();
        if tracks.is_empty() {
            return Err(BackendError::not_found(format!(
                "playable songs in album {id}"
            )));
        }
        let now = Utc::now().to_rfc3339();
        Ok(Playlist {
            id: id.to_string(),
            name: album.title,
            description: album.description,
            cover_url: Some(album.thumbnail_url).filter(|url| !url.is_empty()),
            tracks,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Likes and downloads for the song cards; songs that failed to play are left out.
    fn dress_cards(&self, cards: &mut Vec<CatalogCard>) {
        if !self.innertube().is_premium() {
            let unplayable = self.inner.unplayable_ids.read();
            cards.retain(
                |card| !matches!(card, CatalogCard::Track(track) if unplayable.contains(&track.id)),
            );
        }
        let mut tracks: Vec<Track> = cards
            .iter()
            .filter_map(|card| match card {
                CatalogCard::Track(track) => Some(track.as_ref().clone()),
                _ => None,
            })
            .collect();
        self.hydrate_tracks(&mut tracks);
        let mut tracks = tracks.into_iter();
        for card in cards {
            if let CatalogCard::Track(track) = card
                && let Some(hydrated) = tracks.next()
            {
                **track = hydrated;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rytm_core::AppAxis;
    use rytm_core::config::ConfigManager;
    use rytm_innertube::{InnerTubeClient, MusicClient};
    use rytm_server::RytmBackend;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    const ALBUM: &str = "MPREb_kvF2OjEx8UG";
    const ALBUM_LIST: &str = "OLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ";
    const KENDRICK: &str = "UCprAFmT0C6O4X0ToEXpeFTQ";

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A backend whose YouTube Music is a local server: a request gets the first answer
    /// whose marker is in its body, else an empty page. Returns the request bodies seen.
    async fn backend(
        routes: Vec<(&'static str, Value)>,
    ) -> (LiveBackend, Arc<Mutex<Vec<String>>>, Scratch) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                let body = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    request.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&request);
                    let complete = text.split_once("\r\n\r\n").and_then(|(head, body)| {
                        let length: usize = head.lines().find_map(|line| {
                            let line = line.to_ascii_lowercase();
                            line.strip_prefix("content-length:")?.trim().parse().ok()
                        })?;
                        (body.len() >= length).then(|| body.to_string())
                    });
                    if let Some(body) = complete {
                        break body;
                    }
                    if n == 0 {
                        break String::new();
                    }
                };
                let answer = routes
                    .iter()
                    .find(|(marker, _)| body.contains(marker))
                    .map_or_else(|| json!({ "microformat": {} }), |(_, a)| a.clone())
                    .to_string();
                log.lock().push(body);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });

        let dir = std::env::temp_dir().join(format!("rytm-catalog-test-{}", uuid::Uuid::new_v4()));
        let backend = LiveBackend::new(
            ConfigManager::from_dir(&dir),
            dir.clone(),
            AppAxis::Music,
            true,
        )
        .unwrap();
        let mut client = InnerTubeClient::new("en-US");
        client.music = MusicClient::new("en-US").with_api_base(base);
        *backend.inner.innertube.write() = Arc::new(client);
        (backend, asked, Scratch(dir))
    }

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    fn album_routes() -> Vec<(&'static str, Value)> {
        vec![
            (
                "\"browseId\":\"MPREb_kvF2OjEx8UG\"",
                fixture(include_str!(
                    "../../../rytm-innertube/fixtures/album_en_many_artists.json"
                )),
            ),
            (
                "\"browseId\":\"VLOLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ\"",
                fixture(include_str!(
                    "../../../rytm-innertube/fixtures/album_en_as_vlolak_playlist.json"
                )),
            ),
        ]
    }

    fn kendrick_routes() -> Vec<(&'static str, Value)> {
        vec![
            (
                "\"params\":\"EgWKAQIgAQ%3D%3D\"",
                fixture(include_str!(
                    "../../../rytm-innertube/fixtures/search_filter_artists_en.json"
                )),
            ),
            (
                "\"browseId\":\"UCprAFmT0C6O4X0ToEXpeFTQ\"",
                fixture(include_str!("../../../rytm-innertube/fixtures/artist_en.json")),
            ),
        ]
    }

    #[tokio::test]
    async fn an_artist_opens_by_id_with_likes_marked_and_is_kept() {
        let (backend, asked, _scratch) = backend(kendrick_routes()).await;
        let liked = Track {
            id: "phLb_SoPBlA".into(),
            title: "Not Like Us".into(),
            artist: "Kendrick Lamar".into(),
            ..Track::default()
        };
        backend.inner.db.toggle_like(&liked).unwrap();

        let (first, second) = tokio::join!(
            backend.music_artist(Some(KENDRICK.into()), None),
            backend.music_artist(Some(KENDRICK.into()), Some("ignored".into())),
        );

        let page = first.unwrap();
        assert_eq!(page.name, "Kendrick Lamar");
        assert!(
            page.top_tracks
                .iter()
                .any(|t| t.id == "phLb_SoPBlA" && t.is_liked)
        );
        assert_eq!(second.unwrap(), page);
        assert_eq!(asked.lock().len(), 1, "the two calls shared one request");
    }

    #[tokio::test]
    async fn an_artist_opens_by_name_only_on_an_exact_match() {
        let (backend, _, _scratch) = backend(kendrick_routes()).await;

        let page = backend
            .music_artist(None, Some("Kendrick Lamar".into()))
            .await;
        let miss = backend.music_artist(None, Some("Kendrick".into())).await;

        assert_eq!(page.unwrap().id, KENDRICK);
        assert!(matches!(miss, Err(BackendError::NotFound(_))), "{miss:?}");
    }

    #[tokio::test]
    async fn an_album_opens_by_album_or_playlist_id_and_greys_out_what_failed() {
        let (backend, asked, _scratch) = backend(album_routes()).await;

        let page = backend.music_album(ALBUM.into()).await.unwrap();
        assert_eq!(page.tracks[1].track.id, "vdXsLt0o_9g");
        assert!(page.tracks.iter().all(|row| row.playable));
        backend
            .inner
            .unplayable_ids
            .write()
            .insert("vdXsLt0o_9g".into());
        let requests = asked.lock().len();

        let again = backend.music_album(ALBUM.into()).await.unwrap();
        assert!(!again.tracks[1].playable);
        assert_eq!(asked.lock().len(), requests, "the page was kept");

        let by_list = backend
            .music_album(format!("VL{ALBUM_LIST}"))
            .await
            .unwrap();
        assert_eq!(by_list.id, ALBUM);
    }

    #[tokio::test]
    async fn opening_an_album_id_as_a_playlist_gives_the_album() {
        let (backend, _, _scratch) = backend(album_routes()).await;

        for id in [ALBUM.to_string(), format!("VL{ALBUM}")] {
            let playlist = backend.music_playlist(id).await.unwrap();

            assert_eq!(playlist.id, ALBUM);
            assert_eq!(
                playlist.name,
                "Black Panther The Album Music From And Inspired By"
            );
            assert!(playlist.cover_url.is_some());
            assert_eq!(playlist.tracks.len(), 4);
        }
    }

    #[tokio::test]
    async fn an_empty_answer_is_not_found_not_an_empty_list() {
        let (backend, _, _scratch) = backend(Vec::new()).await;

        for id in ["MPREb_kH0IloslCQi", "VLPLgone"] {
            let outcome = backend.music_playlist(id.into()).await;
            assert!(
                matches!(outcome, Err(BackendError::NotFound(_))),
                "{outcome:?}"
            );
        }
        let album = backend.music_album("MPREb_gone".into()).await;
        assert!(matches!(album, Err(BackendError::NotFound(_))), "{album:?}");
    }

    #[tokio::test]
    async fn ids_of_the_wrong_kind_are_rejected_without_a_request() {
        let (backend, asked, _scratch) = backend(Vec::new()).await;

        let album = backend.music_album("PLnot-an-album".into()).await;
        let artist = backend.music_artist(Some("MPREb_x".into()), None).await;
        let nobody = backend.music_artist(None, Some("  ".into())).await;
        let shelf = backend
            .music_artist_releases(CatalogMore {
                id: "FEmusic_home".into(),
                params: None,
            })
            .await;

        assert!(matches!(album, Err(BackendError::BadRequest(_))));
        assert!(matches!(artist, Err(BackendError::BadRequest(_))));
        assert!(matches!(nobody, Err(BackendError::BadRequest(_))));
        assert!(matches!(shelf, Err(BackendError::BadRequest(_))));
        assert!(asked.lock().is_empty());
    }

    #[tokio::test]
    async fn album_and_artist_searches_use_their_filters() {
        let (backend, asked, _scratch) = backend(kendrick_routes()).await;

        let artists = backend
            .music_search("Kendrick Lamar".into(), "artists".into())
            .await
            .unwrap();
        let _ = backend
            .music_search("Kendrick Lamar".into(), "albums".into())
            .await
            .unwrap();

        assert_eq!(artists.artists[0].id, KENDRICK);
        assert!(asked.lock()[1].contains("EgWKAQIYAQ%3D%3D"));
    }
}
