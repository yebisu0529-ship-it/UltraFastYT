//! Unified [`InnerTubeClient`] — one handle over the music client, the
//! (feature-gated) YouTube client, the stream resolver and URL parsing.

use crate::error::Result;
use crate::music::{MusicClient, RemotePlaylist};
use crate::resolver::{ResolvedStream, ResolverConfig, StreamResolver};
use crate::url_parser::{parse_url, ParsedUrl};
use rytm_core::{MusicChartsData, MusicHomeData, MusicSearchResults, Track};

#[cfg(feature = "rustyoutube")]
use crate::youtube::YouTubeClient;
#[cfg(feature = "rustyoutube")]
use rytm_core::{VideoDetails, VideoItem};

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
    pub fn with_config(locale: &str, config: ResolverConfig) -> Self {
        Self {
            music: MusicClient::new(locale),
            #[cfg(feature = "rustyoutube")]
            youtube: YouTubeClient::new(locale),
            resolver: StreamResolver::new(config),
        }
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

    // ----- youtube axis (feature `rustyoutube`) ----------------------------

    /// YouTube search; `hide_shorts` filters shorts out of the results.
    #[cfg(feature = "rustyoutube")]
    pub async fn youtube_search(
        &self,
        query: &str,
        hide_shorts: bool,
    ) -> Result<Vec<VideoItem>> {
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

    // ----- streams ----------------------------------------------------------

    /// Resolve the best audio stream (3-tier fallback, TTL-cached).
    pub async fn resolve_audio(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolver.resolve_audio(video_id).await
    }

    /// Resolve the best video stream (3-tier fallback, TTL-cached).
    pub async fn resolve_video(&self, video_id: &str) -> Result<ResolvedStream> {
        self.resolver.resolve_video(video_id).await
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
            },
        );
        assert!(client.resolver.config().yt_dlp_path.is_some());
    }
}
