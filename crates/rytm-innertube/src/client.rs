//! Unified [`InnerTubeClient`] — one handle over the music client, the
//! (feature-gated) YouTube client, the stream resolver and URL parsing,
//! all wired to one live auth slot.

use std::sync::Arc;
use std::time::Duration;

use crate::auth::{YouTubeAuthSession, shared_auth};
use crate::error::Result;
use crate::music::{MusicClient, RemotePlaylist};
use crate::resolver::{ResolvedStream, ResolverConfig, StreamResolver};
use crate::url_parser::{ParsedUrl, parse_url};
use rytm_core::{
    MusicChartsData, MusicHomeData, MusicSearchResults, MusicShelfPlaylist, Track,
    VideoStreamCatalog,
};

#[cfg(feature = "rustyoutube")]
use crate::youtube::YouTubeClient;
#[cfg(feature = "rustyoutube")]
use rytm_core::{ChannelVideosPage, VideoDetails, VideoItem, YouTubeComment, YouTubeHomeData};

/// The single entry point other crates should depend on.
pub struct InnerTubeClient {
    /// YouTube Music `WEB_REMIX` axis.
    pub music: MusicClient,
    /// YouTube `WEB` axis (cinema); present with the `rustyoutube` feature.
    #[cfg(feature = "rustyoutube")]
    pub youtube: YouTubeClient,
    /// 3-tier stream resolver with TTL cache.
    pub resolver: StreamResolver,
}

impl InnerTubeClient {
    /// Build with default resolver configuration.
    pub fn new(locale: &str) -> Self {
        Self::with_config(locale, ResolverConfig::default())
    }

    /// Build with a custom resolver configuration (yt-dlp path, cookies,
    /// Invidious base URL, cache TTL).
    ///
    /// Every axis shares one live auth slot, so [`Self::set_auth`] makes
    /// sign-in / sign-out effective on the very next request anywhere.
    pub fn with_config(locale: &str, config: ResolverConfig) -> Self {
        let auth = shared_auth();
        let http = crate::util::build_innertube_http_client(config.loopback_only);
        Self {
            #[cfg(feature = "rustyoutube")]
            music: MusicClient::with_http_and_auth(locale, http.clone(), auth.clone()),
            #[cfg(not(feature = "rustyoutube"))]
            music: MusicClient::with_http_and_auth(locale, http, auth.clone()),
            #[cfg(feature = "rustyoutube")]
            youtube: YouTubeClient::with_http_and_auth(locale, http, auth.clone()),
            resolver: StreamResolver::with_auth(config, auth),
        }
    }

    /// Point every axis at one live auth session (sign-in / sign-out).
    ///
    /// The stream cache is cleared whenever the session changes, so URLs
    /// resolved under the previous auth state are never replayed. When the
    /// clients share a single auth slot (the [`Self::with_config`] wiring)
    /// one write through the resolver updates every axis at once; otherwise
    /// each component's own slot is updated.
    pub fn set_auth(&self, session: Option<YouTubeAuthSession>) {
        let clear_premium = session.is_none();
        #[cfg(feature = "rustyoutube")]
        let shared = Arc::ptr_eq(self.music.auth_handle(), self.resolver.auth_handle())
            && Arc::ptr_eq(self.youtube.auth_handle(), self.resolver.auth_handle());
        #[cfg(not(feature = "rustyoutube"))]
        let shared = Arc::ptr_eq(self.music.auth_handle(), self.resolver.auth_handle());
        if shared {
            // One shared lock: a single write reaches music, youtube and the
            // resolver, and the resolver clears its cache on change.
            self.resolver.set_auth(session);
            if clear_premium {
                self.music.set_premium(false);
            }
        } else {
            self.music.set_auth(session.clone());
            #[cfg(feature = "rustyoutube")]
            self.youtube.set_auth(session.clone());
            self.resolver.set_auth(session);
        }
    }

    /// Record whether the signed-in account holds YouTube / Music Premium.
    pub fn set_premium(&self, is_premium: bool) {
        self.music.set_premium(is_premium);
    }

    /// True when the latest account check marked the account as Premium.
    pub fn is_premium(&self) -> bool {
        self.music.is_premium()
    }

    /// True while a signed-in session is loaded in the (shared) auth slot.
    pub fn is_authenticated(&self) -> bool {
        self.music.is_authenticated()
    }

    /// Parse a raw URL through [`crate::url_parser`].
    pub fn parse_url(&self, raw: &str) -> ParsedUrl {
        parse_url(raw)
    }

    // ----- music axis ------------------------------------------------------

    /// YouTube Music home page.
    pub async fn music_home(&self) -> Result<MusicHomeData> {
        self.music.home().await
    }

    /// YouTube Music charts.
    pub async fn music_charts(&self, country: &str) -> Result<MusicChartsData> {
        self.music.charts(country).await
    }

    /// YouTube Music genre/mood ranking page.
    pub async fn music_genre_charts(
        &self,
        country: &str,
        genre: &str,
        genre_params: Option<&str>,
    ) -> Result<MusicChartsData> {
        self.music.genre_charts(country, genre, genre_params).await
    }

    /// YouTube Music search.
    pub async fn music_search(&self, query: &str) -> Result<MusicSearchResults> {
        self.music.search(query).await
    }

    /// Radio queue seeded by a video.
    pub async fn music_radio(&self, video_id: &str) -> Result<Vec<Track>> {
        self.music.radio(video_id).await
    }

    /// Playlist by id (`PL...` / `VL...`).
    pub async fn music_playlist(&self, playlist_id: &str) -> Result<RemotePlaylist> {
        self.music.playlist(playlist_id).await
    }

    /// Explore mixes & mood-based playlists (`FEmusic_explore` + mood categories + curated mixes).
    pub async fn music_explore_mixes(&self, mood: Option<&str>) -> Result<Vec<MusicShelfPlaylist>> {
        self.music.explore_mixes(mood).await
    }

    /// Native YouTube Music lyrics (`MPLYt`) fallback for `video_id`.
    pub async fn music_lyrics(&self, video_id: &str) -> Result<Option<rytm_core::LyricsBundle>> {
        self.music.lyrics(video_id).await
    }

    /// Create a cloud playlist on the signed-in YouTube Music account (`playlist/create`).
    pub async fn music_create_cloud_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
        video_ids: &[String],
    ) -> Result<String> {
        self.music
            .create_cloud_playlist(title, description, privacy, video_ids)
            .await
    }

    /// Add one or more tracks to a signed-in cloud playlist (`browse/edit_playlist`).
    pub async fn music_add_to_cloud_playlist(
        &self,
        playlist_id: &str,
        video_ids: &[String],
    ) -> Result<usize> {
        self.music
            .add_tracks_to_cloud_playlist(playlist_id, video_ids)
            .await
    }

    /// Remove one track from a signed-in cloud playlist (`browse/edit_playlist`).
    pub async fn music_remove_from_cloud_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
        set_video_id: Option<&str>,
    ) -> Result<()> {
        self.music
            .remove_track_from_cloud_playlist(playlist_id, video_id, set_video_id)
            .await
    }

    // ----- youtube axis (feature `rustyoutube`) ----------------------------

    /// YouTube home feed (`FEwhat_to_watch` with trending/search fallbacks).
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_home(&self, hide_shorts: bool) -> Result<YouTubeHomeData> {
        self.youtube.home_feed(hide_shorts).await
    }

    /// Next YouTube Home page for a continuation token.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_home_continuation(
        &self,
        token: &str,
        hide_shorts: bool,
    ) -> Result<YouTubeHomeData> {
        let (items, continuation) = self
            .youtube
            .home_feed_continuation(token, hide_shorts)
            .await?;
        let sections = if items.is_empty() {
            Vec::new()
        } else {
            vec![rytm_core::YouTubeSection {
                title: "Home".to_string(),
                items,
            }]
        };
        Ok(YouTubeHomeData {
            sections,
            continuation,
        })
    }

    /// YouTube search; `hide_shorts` filters shorts out of the results.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_search(&self, query: &str, hide_shorts: bool) -> Result<Vec<VideoItem>> {
        self.youtube.search_videos(query, hide_shorts).await
    }

    /// YouTube video details with chapters and related videos.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_video_details(&self, video_id: &str) -> Result<VideoDetails> {
        self.youtube.video_details(video_id).await
    }

    /// Channel uploads via the public RSS feed.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_channel_feed(&self, channel_id: &str) -> Result<Vec<VideoItem>> {
        self.youtube.channel_rss_feed(channel_id).await
    }

    /// Channel Videos tab via InnerTube `browse` (RSS fallback), respecting `hide_shorts`.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_channel_videos(
        &self,
        channel_id: &str,
        hide_shorts: bool,
    ) -> Result<ChannelVideosPage> {
        self.youtube.channel_videos(channel_id, hide_shorts).await
    }

    /// Top-level comments for a YouTube video (`/next` comments continuation).
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_video_comments(
        &self,
        video_id: &str,
        limit: usize,
    ) -> Result<Vec<YouTubeComment>> {
        self.youtube.video_comments(video_id, limit).await
    }

    // ----- streams ----------------------------------------------------------

    /// Resolve the best audio stream (3-tier fallback, TTL-cached).
    pub async fn resolve_audio(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolver.resolve_audio(video_id).await
    }

    /// Resolve the best video stream (3-tier fallback, TTL-cached).
    pub async fn resolve_video(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolver.resolve_video(video_id).await
    }

    /// Resolve the full video stream catalog (direct formats, best audio itag, captions).
    pub async fn resolve_video_catalog(&self, video_id: &str) -> Result<VideoStreamCatalog> {
        self.resolver.resolve_video_catalog(video_id).await
    }

    /// Resolve a video stream by explicit `itag` or `max_height` cap.
    pub async fn resolve_video_by_itag(
        &self,
        video_id: &str,
        itag: Option<u32>,
        max_height: Option<u32>,
    ) -> Result<ResolvedStream> {
        self.resolver
            .resolve_video_by_itag(video_id, itag, max_height)
            .await
    }

    /// Pre-warm `visitorData` ahead of the first playback request.
    pub async fn warm_visitor_data(&self) {
        self.resolver.warm_visitor_data().await;
    }

    /// See [`StreamResolver::forget_bot_check`].
    pub fn forget_bot_check(&self, rest: Duration) {
        self.resolver.forget_bot_check(rest);
    }

    /// Invalidate cached audio, video, and catalog entries for `video_id`.
    pub fn invalidate_stream(&self, video_id: &str) {
        self.resolver.invalidate(video_id);
    }

    /// Fetch closed-caption subtitles for `video_id` as `WEBVTT` text.
    pub async fn fetch_captions_vtt(&self, video_id: &str, lang: Option<&str>) -> Result<String> {
        self.resolver.fetch_captions_vtt(video_id, lang).await
    }

    /// Fetch closed-caption subtitles matching `preferred_langs` as `WEBVTT` text.
    pub async fn fetch_captions_vtt_preferred(
        &self,
        video_id: &str,
        preferred_langs: &[&str],
        allow_any_fallback: bool,
    ) -> Result<String> {
        self.resolver
            .fetch_captions_vtt_preferred(video_id, preferred_langs, allow_any_fallback)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructs_and_delegates_url_parsing() {
        let client = InnerTubeClient::new("en-US");
        let parsed = client.parse_url("https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s");
        assert_eq!(parsed.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(parsed.position_ms, Some(90_000));
        assert_eq!(client.resolver.cache_len(), 0);
    }

    #[test]
    fn constructs_with_custom_config() {
        let client = InnerTubeClient::with_config(
            "de-AT",
            ResolverConfig {
                yt_dlp_path: Some("C:/tools/yt-dlp.exe".into()),
                cookies_path: Some("cookies.txt".into()),
                invidious_url: Some("https://inv.example".into()),
                cache_ttl: Some(std::time::Duration::from_secs(60)),
                cookie_export_dir: None,
                loopback_only: true,
            },
        );
        assert!(client.resolver.config().yt_dlp_path.is_some());
    }

    #[test]
    fn set_auth_reaches_every_client() {
        use crate::auth::AuthCookie;

        let client = InnerTubeClient::new("en-US");
        assert!(!client.is_authenticated());

        let session = YouTubeAuthSession {
            cookies: vec![AuthCookie {
                name: "SAPISID".into(),
                value: "wiring-test".into(),
                domain: "youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: Some(1_800_000_000),
            }],
            auth_user: 0,
        };
        client.set_auth(Some(session));
        assert!(client.is_authenticated());
        assert!(client.music.is_authenticated());
        assert!(client.resolver.is_authenticated());
        #[cfg(feature = "rustyoutube")]
        assert!(client.youtube.is_authenticated());

        client.set_auth(None);
        assert!(!client.is_authenticated());
        assert!(!client.music.is_authenticated());
        assert!(!client.resolver.is_authenticated());
        #[cfg(feature = "rustyoutube")]
        assert!(!client.youtube.is_authenticated());
    }

    #[cfg(feature = "rustyoutube")]
    #[tokio::test]
    async fn music_and_youtube_share_http_connection_pool() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().unwrap());

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("single connection");
            drop(listener);

            for keep_alive in [true, false] {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let expected = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(str::trim)
                                    .and_then(|v| v.parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if body.len() >= expected || n == 0 {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let conn_hdr = if keep_alive { "keep-alive" } else { "close" };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: {conn_hdr}\r\n\r\n{{}}"
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
            }
        });

        let mut client = InnerTubeClient::with_config(
            "en-US",
            ResolverConfig {
                loopback_only: true,
                ..ResolverConfig::default()
            },
        );
        client.music = client.music.with_api_base(&base);
        client.youtube = client.youtube.with_api_base(&base);

        client.music.home().await.expect("music request");
        client
            .youtube
            .search_videos("rust", true)
            .await
            .expect("youtube reuses music keep-alive connection");
        server.await.expect("server completed on single socket");
    }
}
