# UltraFastYT (`YT & YTM UltraFast` — `rytm` / `ryt`) API Contract

Base URL: `http://127.0.0.1:<port>` (loopback only).
Auth: Every `/api/*` and `/ws` request requires either header `X-Rytm-Token: <session_token>` or query parameter `?token=<session_token>` (browser WebSocket and `<audio>`/`<video>` tags pass `?token=...`). Requests without a valid token (including `GET /api/health`) return `401 Unauthorized`.

When running inside the `wry` WebView2 desktop window, `main.rs` injects `window.__RYTM_BOOTSTRAP__ = { token, port, axis, rustyoutube_compiled, mini }` via `initialization_script`, OR when accessed via `--web` / `http://127.0.0.1:<port>/?token=<tok>`, `ui/js/api.js` reads `?token=` or `window.__RYTM_BOOTSTRAP__.token`.

## Authentication
- Required on EVERY `/api/*` route and `/ws`:
  - Header `X-Rytm-Token: <token>` OR query `?token=<token>`
  - Missing/invalid token returns `401 Unauthorized` JSON `{ "error": "unauthorized" }`.
  - `/` and static UI assets (`/styles/*`, `/js/*`, `/assets/*`) are served without token so the initial HTML can bootstrap.
  - Server HTTP tracing scrubs `?token=...` query values so bearer tokens are never emitted in logs.

## WebSocket `/ws?token=<token>`
Server pushes JSON-serialized `rytm_core::WsEvent` (`#[serde(tag = "type", content = "payload", rename_all = "snake_case")]`):
- `{ "type": "state", "payload": <PlaybackSnapshot> }`
- `{ "type": "spectrum", "payload": { "bands": [f32; 64], "peak": f32, "position_ms": u64 } }`
- `{ "type": "toast", "payload": { "level": "info|warn|error", "message": "..." } }`
- `{ "type": "handoff", "payload": <HandoffPayload> }`
- `{ "type": "sponsor_skipped", "payload": { "category": "...", "saved_ms": 12000 } }`
- `{ "type": "auth", "payload": <AccountStatus> }`
- `{ "type": "loudness", "payload": <LoudnessMeterSnapshot> }`
  - `LoudnessMeterSnapshot`: `{ "momentary_lufs": f32, "short_term_lufs": f32, "true_peak_dbtp": f32, "headroom_db": f32, "track_lkfs": Option<f32> }`
- `{ "type": "signal_path", "payload": <SignalPath> }`
  - `SignalPath`: `{ "overall_tier": String, "source_summary": String, "output_summary": String, "stages": Vec<SignalStage> }`
  - `SignalStage`: `{ "name": String, "detail": String, "quality_tier": "lossless" | "enhanced" | "high" | "source" }`
- `{ "type": "video_sync", "payload": <VideoSyncFrame> }`
  - `VideoSyncFrame`: `{ "media_id": String, "sync_epoch": u64, "seq": u64, "media_pts_ms": u64, "rate": f32, "running": bool }`

## Official YouTube Music Login & Cloud Library
- `GET /api/auth/status` -> `<AccountStatus>` (`{ signed_in, name, handle, email, avatar_url, is_premium, auth_source }`)
- `POST /api/auth/sign-in` -> `{ "ok": bool, "mode": "webview" | "web_hint", "message": String }` (opens isolated WebView2 login window in desktop mode)
- `POST /api/auth/sign-out` -> `<AccountStatus>` (clears DPAPI session and isolated WebView2 auth profile)
- `GET /api/music/cloud/liked` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/cloud/playlists` -> `{ "playlists": Vec<MusicShelfPlaylist> }`
- `GET /api/music/cloud/history` -> `{ "tracks": Vec<Track> }`

## Health, Settings & Audio Output
- `GET /api/health` -> `{ "ok": true, "version": "0.1.0", "ram_mb": f32, "rustyoutube_compiled": true, "youtube_axis_enabled": true, "axis": "music", "audio_engine": "rust-cpal-symphonia" }`
- `GET /api/settings` -> `<AppConfig>`
- `PUT /api/settings` (body `<AppConfig>`) -> `<AppConfig>` (normalizes legacy theme IDs `obsidian-vinyl`/`kyoto-paper`/`oled-pure`/`phosphor-studio` to their canonical IDs while allowing custom strings to round-trip, and applies live `audio_output_device` / `wasapi_exclusive` / `eq` changes)
  - `AppConfig` fields:
    - `locale: String` (default `"auto"`)
    - `theme: String` (default `"studio-noir"`)
    - `youtube_axis_enabled: bool` (default `true`)
    - `audio_engine: String` (default `"native"`)
    - `audio_quality: String` (default `"high"`)
    - `invidious_url: Option<String>`
    - `yt_dlp_path: Option<String>`
    - `cookies_path: Option<String>`
    - `sponsorblock_music_skip: bool` (default `true`)
    - `sponsorblock_video_categories: Vec<String>`
    - `discord_rpc_enabled: bool` (default `true`)
    - `tray_hibernate_webview: bool` (default `true`)
    - `cache_max_mb: u64` (default `2048`)
    - `eq: EqSettings` (`enabled`, `preset`, `bands_db`, `loudness_norm`, `crossfade_secs`, `bass_boost`, `pure_direct`, `true_peak_limiter`, `auto_headroom`, `crossfeed`)
    - `hide_shorts: bool` (`#[serde(default = "default_true")]`, default `true`)
    - `album_art_adaptive_tint: bool` (`#[serde(default)]`, default `false`)
    - `audio_output_device: Option<String>` (`#[serde(default)]`, default `null`)
    - `wasapi_exclusive: bool` (`#[serde(default)]`, default `false`)
    - `video_preferred_quality: String` (`#[serde(default = "default_video_quality")]`, default `"1080p"`)
    - `video_sync_native_audio: bool` (`#[serde(default = "default_true")]`, default `true`)
    - `ui_density: String` (`#[serde(default = "default_ui_density")]`, `"compact" | "standard" | "comfortable"`, default `"standard"`)
  - Canonical Themes (`CANONICAL_THEMES`, 12 total): `studio-noir`, `kyoto-washi`, `oled-ink`, `braun-atelier`, `mcintosh-blue`, `nord-frost`, `tokyo-rain`, `sakura-dusk`, `matcha-zen`, `amber-tape`, `swiss-gallery`, `catppuccin-mocha`.
  - Legacy theme normalization (`normalize_theme_id`): `obsidian-vinyl` -> `studio-noir`, `kyoto-paper` -> `kyoto-washi`, `oled-pure` -> `oled-ink`, `phosphor-studio` -> `amber-tape`; unknown IDs -> `studio-noir`.
- `GET /api/audio/devices` -> `{ "active_device": String, "exclusive_active": bool, "devices": Vec<AudioDeviceInfo> }`
  - `AudioDeviceInfo`: `{ "id": String, "name": String, "is_default": bool, "supported_rates": Vec<u32>, "supports_exclusive": bool }`
- `POST /api/audio/output` (body `{ "device_id": Option<String>, "exclusive": bool }`) -> `{ "active_device": String, "exclusive_active": bool, "devices": Vec<AudioDeviceInfo> }`

## Music Axis
- `GET /api/music/home` -> `<MusicHomeData>`
- `GET /api/music/charts?country=JP` -> `<MusicChartsData>`
- `GET /api/music/search?q=<query>&filter=<all|songs|videos|playlists>` -> `<MusicSearchResults>`
- `GET /api/music/radio/:id` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/playlist/:id` -> `<Playlist>`
- `GET /api/music/palette/:id?url=<encoded_thumb_url>` -> `<AdaptivePalette>`
- `GET /api/music/discover?mode=<unheard_radar|new_artists|taste_bridge>&mood=<mood>&new_artists_only=<bool>&reroll=<u64>` -> `<DiscoveryFeed>` (`{ "mode": String, "mood": Option<String>, "excluded_known_count": usize, "tracks": Vec<DiscoveryTrack>, "mixes": Vec<PopularMix> }`)
  - `DiscoveryTrack`: `{ "track": Track, "reason": String, "is_new_artist": bool, "seed_label": Option<String> }`
  - `PopularMix`: `{ "id": String, "title": String, "subtitle": String, "thumbnail_url": String, "mood": String, "track_count_hint": Option<u32>, "unheard_ratio": Option<f32>, "tracks": Vec<Track> }`
- `GET /api/music/mixes?mood=<mood>&country=<country>` -> `{ "mixes": Vec<PopularMix> }`

## YouTube Cinema Axis (`rustyoutube`)
Return `403 Forbidden` `{ "error": "youtube_axis_disabled" }` if `!youtube_axis_enabled` or compiled without `rustyoutube` feature.
- `GET /api/youtube/home?hide_shorts=<bool>` -> `<YouTubeHomeData>` (`{ "sections": [{ "title": String, "items": Vec<VideoItem> }] }`; `hide_shorts` defaults to `AppConfig.hide_shorts`, which is `true`)
- `GET /api/youtube/search?q=<query>&hide_shorts=<bool>` -> `{ "query": String, "items": Vec<VideoItem> }` (`hide_shorts` defaults to `AppConfig.hide_shorts`, which is `true`)
- `GET /api/youtube/video/:id` -> `<VideoDetails>` (`{ "video": VideoItem, "related": Vec<VideoItem>, "has_music_counterpart": bool, "captions": Vec<CaptionTrack>, "like_count_text": Option<String>, "subscriber_count_text": Option<String>, "is_live": bool }`; `related` respects `AppConfig.hide_shorts`)
- `GET /api/youtube/streams/:id` -> `<VideoStreamCatalog>` (`{ "video_id": String, "formats": Vec<VideoFormatInfo>, "best_audio_itag": Option<u32>, "captions": Vec<CaptionTrack>, "expires_in_secs": u64 }`)
  - `VideoFormatInfo`: `{ "itag": u32, "height": u32, "width": u32, "fps": u32, "bitrate": u64, "mime_type": String, "codec": String, "is_muxed": bool, "content_length": Option<u64> }`
  - `CaptionTrack`: `{ "lang_code": String, "name": String, "is_asr": bool, "base_url": String }`
- `GET /api/youtube/captions/:id?lang=<lang_code>` -> `text/vtt; charset=utf-8` (`WEBVTT` caption text)
- `GET /api/youtube/comments/:id?limit=20` -> `{ "comments": Vec<YouTubeComment> }`
  - `YouTubeComment`: `{ "id": String, "author": String, "author_channel_id": Option<String>, "avatar_url": Option<String>, "text": String, "like_count_text": String, "published_text": String, "reply_count_text": Option<String>, "is_creator": bool, "is_verified": bool }`
- `GET /api/youtube/channel/:channel_id/videos?hide_shorts=<bool>` -> `<ChannelVideosPage>` (`{ "channel_id": String, "channel_name": String, "items": Vec<VideoItem> }`; honors `AppConfig.hide_shorts` when `?hide_shorts=` is omitted)
- `GET /api/youtube/progress` -> `{ "items": Vec<VideoProgressItem> }`
  - `VideoProgressItem`: `{ "video_id": String, "position_ms": u64, "duration_ms": u64, "updated_at": String }`
- `POST /api/youtube/progress` (body `{ "video_id": String, "position_ms": u64, "duration_ms": u64 }`) -> `{ "ok": true, "item": Option<VideoProgressItem> }`
- `GET /api/youtube/subscriptions` -> `{ "subscriptions": Vec<ChannelSubscription> }`
- `POST /api/youtube/subscriptions` (body `{ "channel_id": String, "name": String, "avatar_url": Option<String> }`) -> `ChannelSubscription`
- `DELETE /api/youtube/subscriptions/:channel_id` -> `{ "ok": true }`
- `GET /api/youtube/subscriptions/feed` -> `{ "items": Vec<VideoItem> }` (filtered by `AppConfig.hide_shorts`)
- `GET /api/youtube/watch-later` -> `{ "items": Vec<VideoItem> }`
- `POST /api/youtube/watch-later` (body `<VideoItem>`) -> `{ "ok": true }`
- `DELETE /api/youtube/watch-later/:id` -> `{ "ok": true }`

## Player, Queue & Handoff
`PlaybackSnapshot` includes all base fields (`axis`, `status`, `current_track`, `current_video`, `position_ms`, `duration_ms`, `buffered_ms`, `volume`, `muted`, `playback_rate`, `ab_loop`, `audio_engine`, `codec_info`, `cache_hit`, `ram_mb`, `palette`, `eq`, `queue`) plus backward-compatible (`#[serde(default)]`) additions:
- `signal_path: Option<SignalPath>`
- `loudness: Option<LoudnessMeterSnapshot>`
- `video_mode: Option<CinemaVideoMode>` (`"synced_native" | "muxed_browser" | "audio_only"`)
- `sync_epoch: u64`
- `audio_media_id: Option<String>`
- `output_device: Option<String>`
- `wasapi_exclusive_active: bool`

Endpoints:
- `GET /api/player/state` -> `<PlaybackSnapshot>`
- `POST /api/player/play` (body `{ "track": Option<Track>, "video": Option<VideoItem>, "video_id": Option<String>, "axis": Option<AppAxis>, "position_ms": Option<u64>, "append_queue": Option<bool> }`) -> `<PlaybackSnapshot>`
- `POST /api/player/pause` -> `<PlaybackSnapshot>`
- `POST /api/player/resume` -> `<PlaybackSnapshot>`
- `POST /api/player/next` -> `<PlaybackSnapshot>`
- `POST /api/player/prev` -> `<PlaybackSnapshot>`
- `POST /api/player/seek` (body `{ "position_ms": u64 }`) -> `<PlaybackSnapshot>`
- `POST /api/player/volume` (body `{ "volume": Option<f32>, "muted": Option<bool>, "playback_rate": Option<f32> }`) -> `<PlaybackSnapshot>`
- `POST /api/player/eq` (body `<EqSettings>`) -> `<PlaybackSnapshot>`
- `POST /api/player/ab-loop` (body `{ "a_ms": Option<u64>, "b_ms": Option<u64>, "clear": Option<bool> }`) -> `<PlaybackSnapshot>`
- `POST /api/player/prefetch` (body `{ "id": String, "is_video": bool }`) -> `200 OK`
- `POST /api/player/video-ended` (body `{ "media_id": String, "sync_epoch": u64 }`) -> `<PlaybackSnapshot>`
- `GET /api/player/sleep-timer` -> `<SleepTimerStatus>` (`{ "active": bool, "mode": String, "remaining_ms": u64, "fading": bool }`)
- `POST /api/player/sleep-timer` (body `{ "mode": String, "minutes": Option<u32> }`) -> `<SleepTimerStatus>`
- `POST /api/player/play-file` (body `{ "path": String }`) -> `<PlaybackSnapshot>`
- `GET /api/player/queue` -> `<QueueState>`
- `POST /api/player/queue` (body `{ "tracks": Vec<Track>, "play_now": Option<bool>, "shuffle": Option<bool>, "repeat": Option<RepeatMode>, "autoplay_radio": Option<bool> }`) -> `<QueueState>`
- `PUT /api/player/queue` (body `{ "from_index": usize, "to_index": usize }`) -> `<QueueState>`
- `DELETE /api/player/queue/:index` -> `<QueueState>`
- `POST /api/handoff` (body `{ "to_axis": AppAxis, "media_id": Option<String>, "position_ms": Option<u64> }`) -> `<PlaybackSnapshot>` (omitting `position_ms` during a same-ID `Music <-> YouTube` switch preserves the running native audio clock, queue, and A-B loop with zero restart)

## Streaming Proxy (Range / Caching)
- `GET /api/stream/audio/:id?token=...` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` audio stream (`audio/mp4`, `audio/webm`, etc., with `codecs="..."` when available). Serves from local LRU cache when hit (`Cache-Control: private, max-age=3600`), or proxies upstream (`Accept-Encoding: identity`, `Cache-Control: no-store`) with write-through caching and automatic 403/410 stream invalidation + retry.
- `GET /api/stream/video/:id?token=...&itag=<u32>&quality=<string>` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` video stream (`video/mp4`, `video/webm`, with `codecs="..."` when available; returns `501 Not Implemented` `{ "error": "hls_manifest_not_direct" }` if only HLS is available). Accepts optional `?itag=` or `?quality=` (e.g., `1080p`, `1440p`, `2160p`), `Cache-Control: no-store`, and automatic 403/410 stream invalidation + retry.

## Library & External Services
- `GET /api/library/liked` -> `{ "tracks": Vec<Track> }`
- `POST /api/library/liked` (body `{ "track": Track }`) -> `{ "liked": bool }`
- `GET /api/library/playlists` -> `{ "playlists": Vec<Playlist> }`
- `POST /api/library/playlists` (body `{ "name": String, "description": Option<String>, "tracks": Option<Vec<Track>> }`) -> `<Playlist>`
- `POST /api/library/playlists/:id/tracks` (body `{ "track": Track }`) -> `<Playlist>`
- `DELETE /api/library/playlists/:id` -> `{ "ok": true }`
- `GET /api/library/playlists/:id/export?format=m3u8|json` -> text/m3u8 or json download
- `GET /api/library/history` -> `{ "tracks": Vec<Track> }`
- `GET /api/library/stats` -> `<ListeningStats>`
- `GET /api/library/cache` -> `<CacheSummary>`
- `DELETE /api/library/cache` -> `<CacheSummary>`
- `GET /api/lyrics/:id?title=...&artist=...&duration_ms=...` -> `<LyricsBundle>`
- `GET /api/sponsorblock/:id?axis=music|youtube` -> `{ "segments": Vec<SponsorSegment> }`

## Native Desktop Bridge (WebView2 `window.ipc.postMessage`)
UI sends JSON string `{ "cmd": "...", ... }` to `wry` IPC handler:
- `minimize`
- `maximize`
- `close` (minimizes to tray if `tray_hibernate_webview` or hides window, unless `{ "force": true }`)
- `drag` (calls `window.drag_window()`)
- `mini_mode` (`{ "enabled": bool }`) -> resizes/positions window to `360x112` always-on-top compact pill, or restores normal size
- `hibernate` -> destroys WebView2 instance while keeping Rust audio/tray/SMTC alive
- `open_login` -> opens the isolated official Google/YouTube Music sign-in WebView2 window
- `sign_out` -> clears the DPAPI session and isolated login WebView2 browsing data
