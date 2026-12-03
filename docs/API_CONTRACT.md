# RustYouTubeMusic (`rytm`) + RustYoutube (`ryt`) API Contract

Base URL: `http://127.0.0.1:<port>` (loopback only).
Auth: All `/api/*` and `/ws` requests require either header `X-Rytm-Token: <session_token>` or query parameter `?token=<session_token>` (browser WebSocket & `<audio>`/`<video>` tags pass `?token=...`). `/api/health` requires auth as well unless noted otherwise (wait: `/api/health` is ALSO protected OR public? Let's require auth token on ALL `/api/*` except `/api/auth/bootstrap` is NOT needed because embedded UI loads from `/` or `?token=...`, wait: let's define `/api/health` to require `X-Rytm-Token` OR allow localhost `GET /api/health`? Plan says: "Unauthorized request (no token) returns `401`. `/api/health` returns `200 OK` with real RAM MB and `rustyoutube: true`." So `/api/health` MUST require the auth token so testing `GET /api/health` without token returns `401` and with token returns `200`! Let's specify that explicitly here!).

When running inside the `wry` WebView2 desktop window, `main.rs` injects `window.__RYTM_BOOTSTRAP__ = { token, port, axis, rustyoutube_compiled, mini }` via `initialization_script`, OR when accessed via `--web` / `http://127.0.0.1:<port>/?token=<tok>`, `ui/js/api.js` reads `?token=` or `window.__RYTM_BOOTSTRAP__.token`.

## Authentication
- Required on EVERY `/api/*` route and `/ws`:
  - Header `X-Rytm-Token: <token>` OR query `?token=<token>`
  - Missing/invalid token returns `401 Unauthorized` JSON `{ "error": "unauthorized" }`.
  - `/` and static UI assets (`/styles/*`, `/js/*`, `/assets/*`) are served without token so the initial HTML can bootstrap.

## WebSocket `/ws?token=<token>`
Server pushes JSON-serialized `rytm_core::WsEvent` (`#[serde(tag = "type", content = "payload", rename_all = "snake_case")]`):
- `{ "type": "state", "payload": <PlaybackSnapshot> }`
- `{ "type": "spectrum", "payload": { "bands": [f32; 64], "peak": f32, "position_ms": u64 } }`
- `{ "type": "toast", "payload": { "level": "info|warn|error", "message": "..." } }`
- `{ "type": "handoff", "payload": <HandoffPayload> }`
- `{ "type": "sponsor_skipped", "payload": { "category": "...", "saved_ms": 12000 } }`
- `{ "type": "auth", "payload": <AccountStatus> }`

## Official YouTube Music Login & Cloud Library
- `GET /api/auth/status` -> `<AccountStatus>` (`{ signed_in, name, handle, email, avatar_url, is_premium, auth_source }`)
- `POST /api/auth/sign-in` -> `{ "ok": bool, "mode": "webview" | "web_hint", "message": String }` (opens isolated WebView2 login window in desktop mode)
- `POST /api/auth/sign-out` -> `<AccountStatus>` (clears DPAPI session and isolated WebView2 auth profile)
- `GET /api/music/cloud/liked` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/cloud/playlists` -> `{ "playlists": Vec<MusicShelfPlaylist> }`
- `GET /api/music/cloud/history` -> `{ "tracks": Vec<Track> }`

## Health & Settings
- `GET /api/health` -> `{ "ok": true, "version": "0.1.0", "ram_mb": 34.2, "rustyoutube_compiled": true, "youtube_axis_enabled": true, "axis": "music", "audio_engine": "rust-cpal-symphonia" }`
- `GET /api/settings` -> `<AppConfig>`
- `PUT /api/settings` (body `<AppConfig>`) -> `<AppConfig>`

## Music Axis
- `GET /api/music/home` -> `<MusicHomeData>`
- `GET /api/music/charts?country=JP` -> `<MusicChartsData>`
- `GET /api/music/search?q=<query>&filter=<all|songs|videos|playlists>` -> `<MusicSearchResults>`
- `GET /api/music/radio/:id` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/playlist/:id` -> `<Playlist>`
- `GET /api/music/palette/:id?url=<encoded_thumb_url>` -> `<AdaptivePalette>`

## RustYoutube Axis (Separate Video Axis)
Return `403 Forbidden` `{ "error": "youtube_axis_disabled" }` if `!youtube_axis_enabled` or compiled without `rustyoutube` feature.
- `GET /api/youtube/search?q=<query>&hide_shorts=<bool>` -> `{ "query": String, "items": Vec<VideoItem> }`
- `GET /api/youtube/video/:id` -> `<VideoDetails>`
- `GET /api/youtube/subscriptions` -> `{ "subscriptions": Vec<ChannelSubscription> }`
- `POST /api/youtube/subscriptions` (body `{ "channel_id": String, "name": String, "avatar_url": Option<String> }`) -> `ChannelSubscription`
- `DELETE /api/youtube/subscriptions/:channel_id` -> `{ "ok": true }`
- `GET /api/youtube/subscriptions/feed` -> `{ "items": Vec<VideoItem> }`
- `GET /api/youtube/watch-later` -> `{ "items": Vec<VideoItem> }`
- `POST /api/youtube/watch-later` (body `<VideoItem>`) -> `{ "ok": true }`
- `DELETE /api/youtube/watch-later/:id` -> `{ "ok": true }`

## Player, Queue & Handoff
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
- `GET /api/player/queue` -> `<QueueState>`
- `POST /api/player/queue` (body `{ "tracks": Vec<Track>, "play_now": Option<bool>, "shuffle": Option<bool>, "repeat": Option<RepeatMode>, "autoplay_radio": Option<bool> }`) -> `<QueueState>`
- `PUT /api/player/queue` (body `{ "from_index": usize, "to_index": usize }`) -> `<QueueState>`
- `DELETE /api/player/queue/:index` -> `<QueueState>`
- `POST /api/handoff` (body `{ "to_axis": AppAxis, "media_id": Option<String>, "position_ms": Option<u64> }`) -> `<PlaybackSnapshot>`

## Streaming Proxy (Range / Caching)
- `GET /api/stream/audio/:id?token=...` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` audio stream (`audio/mp4`, `audio/webm`, etc.). Serves from local LRU cache when hit, or proxies upstream with write-through caching.
- `GET /api/stream/video/:id?token=...` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` video stream (`video/mp4`, `video/webm`).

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
