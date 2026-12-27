# UltraFastYT (`YT & YTM UltraFast` — `rytm` / `ryt`) API Contract

Base URL: `http://127.0.0.1:<port>` (loopback only).
Auth: Every `/api/*` and `/ws` request requires either header `X-Rytm-Token: <session_token>` or query parameter `?token=<session_token>` (browser WebSocket and `<audio>`/`<video>` tags pass `?token=...`). Requests without a valid token (including `GET /api/health`) return `401 Unauthorized`.

The desktop app starts the native GPUI shell by default and calls the Rust backend directly. The optional `--legacy-webview` shell injects `window.__RYTM_BOOTSTRAP__ = { token, port, axis, rustyoutube_compiled, mini }` into its WebView. In browser mode (`--web`), open the loopback URL printed by the app. `ui/js/api.js` reads the session token from the URL or the bootstrap object.

## Authentication
- Required on EVERY `/api/*` route and `/ws`:
  - Header `X-Rytm-Token: <token>` OR query `?token=<token>`
  - Missing/invalid token returns `401 Unauthorized` JSON `{ "error": "unauthorized" }`.
  - `/` and static UI assets (`/styles/*`, `/js/*`, `/assets/*`) are served without token so the initial HTML can bootstrap.
  - Server HTTP tracing scrubs `?token=...` query values so bearer tokens are never emitted in logs.

## WebSocket `/ws?token=<token>`
When a subscriber falls behind, the server sends the current playback snapshot, keeps pending notifications such as Copilot results, and refreshes the sleep timer. It discards obsolete audio meters and video clocks. Clients should ignore older sync epochs and non-increasing sequence numbers for the same media and epoch.

Server pushes JSON-serialized `rytm_core::WsEvent` (`#[serde(tag = "type", content = "payload", rename_all = "snake_case")]`):
- `{ "type": "state", "payload": <PlaybackSnapshot> }`
- `{ "type": "spectrum", "payload": { "bands": [f32; 64], "peak": f32, "position_ms": u64 } }`
- `{ "type": "toast", "payload": { "level": "info|warn|error", "message": "..." } }`
- `{ "type": "handoff", "payload": <HandoffPayload> }`
- `{ "type": "sponsor_skipped", "payload": { "category": "...", "saved_ms": 12000 } }`
- `{ "type": "auth", "payload": <AccountStatus> }`
- `{ "type": "recommendation_changed", "payload": { "track": { "id": String, "title": String, "artist": String }, "hidden": bool } }` is sent after a visibility change is saved.
- `{ "type": "recommendations_invalidated" }` ends a replay after a subscriber falls behind. Refresh the hidden-track list to recover missed changes.
- `{ "type": "waveform_updated", "payload": <WaveformUpdate> }` carries the latest revision, including timing refinements from synced lyrics.
- `{ "type": "loudness", "payload": <LoudnessMeterSnapshot> }`
  - `LoudnessMeterSnapshot`: `{ "momentary_lufs": f32, "short_term_lufs": f32, "true_peak_dbtp": f32, "headroom_db": f32, "track_lkfs": Option<f32> }`
- `{ "type": "signal_path", "payload": <SignalPath> }`
  - `SignalPath`: `{ "overall_tier": String, "source_summary": String, "output_summary": String, "output": Option<OutputFormat>, "stages": Vec<SignalStage> }`
  - `OutputFormat` reports the PCM stream opened by the native player. Its fields are `sample_rate_hz: u32`, `channels: u16` and booleans `bluetooth`, `voice`, `exclusive`, `stereo_preferred`, `bluetooth_headroom`. `voice` denotes a low-rate mono Bluetooth endpoint. The wireless codec and the actual rate over the air are unknown. The optional object is absent when no hardware stream is open.
  - `SignalStage`: `{ "name": String, "detail": String, "quality_tier": "lossless" | "enhanced" | "high" | "source" }`
- `{ "type": "video_sync", "payload": <VideoSyncFrame> }`
  - `VideoSyncFrame`: `{ "media_id": String, "sync_epoch": u64, "seq": u64, "media_pts_ms": u64, "rate": f32, "running": bool }`
- `{ "type": "sleep_timer", "payload": <SleepTimerStatus> }`
- `SleepTimerStatus` has `active: bool`, `mode: String`, `remaining_ms: u64`, `fading: bool`, and optional `minutes: u32`. Countdown modes (`minutes`, `duration`, `countdown`) report the original duration in minutes. `off` and `end_of_track` omit it. Older servers may omit it in all modes.
- `{ "type": "ui_command", "payload": { "request_id": String, "action": Value } }`
  - Dispatched by `POST /api/ui/command`; `RYTM.domBridge.handleRemoteCommand` executes the Browser-Use DOM action on the active renderer and posts the result back to `POST /api/ui/command-result`.
- `{ "type": "ai_step", "payload": Value }`
  - Real-time AI Copilot progress / completion event (`AiStepEvent`: `{ "step": usize, "kind": "tool_start" | "tool_result" | "final" | "oauth_connected", "tool_name": Option<String>, "summary": String, "detail": Option<Value> }`, or mock step `{ "step_id": String, "tool": String, "status": String, "output": String }`). When `kind === "oauth_connected"`, the AI Copilot drawer refreshes `/api/ai/config` and shows `"OAuth connected!"` feedback.

## Official YouTube Music Login & Cloud Library
- `GET /api/auth/status` -> `<AccountStatus>` (`{ signed_in, name, handle, email, avatar_url, is_premium, auth_source }`)
- `POST /api/auth/sign-in` -> `{ "ok": bool, "mode": "webview" | "web_hint", "message": String }` (opens isolated WebView2 login window in desktop mode)
- `POST /api/auth/sign-out` -> `<AccountStatus>` (clears DPAPI session and isolated WebView2 auth profile)
- `GET /api/music/cloud/liked` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/cloud/playlists` -> `{ "playlists": Vec<MusicShelfPlaylist> }`
- `GET /api/music/cloud/history` -> `{ "tracks": Vec<Track> }`

## Health, Settings & Audio Output
- `GET /api/health` -> `{ "ok": true, "version": "0.2.3", "ram_mb": f32, "rustyoutube_compiled": true, "youtube_axis_enabled": true, "axis": "music", "audio_engine": "rust-cpal-symphonia", "can_switch_audio_engine": false }`. The version comes from the running build.
  - Only the legacy WebView shell can change playback engine at runtime. Browser-only and GPUI sessions keep their active engine when saving unrelated preferences.
- `POST /api/system/logs/open` -> `{ "ok": true }`. Shows the folder with the log files (`logs/ultrafastyt.log` and up to four older ones, 2 MB each) in the file manager. Tokens, cookies, and the login and query of web addresses are removed before a line is written.
- `GET /api/settings` -> `<AppConfig>`
- `PUT /api/settings` (body `<AppConfig>`; keys you leave out keep their saved value, also inside a section such as `eq`, `400` for a value of the wrong type) -> `<AppConfig>` (normalizes legacy theme IDs `obsidian-vinyl`/`kyoto-paper`/`oled-pure`/`phosphor-studio` to their canonical IDs while allowing custom strings to round-trip, and applies live `audio_output_device` / `wasapi_exclusive` / `eq` changes)
  - `AppConfig` fields:
    - `locale: String` (default `"auto"`)
    - `theme: String` (default `"studio-noir"`)
- `glass_mode: "off" | "clear" | "dark"` (default `"off"`). The native shell and Web UI share this setting.
    - `youtube_axis_enabled: bool` (default `true`)
    - `audio_engine: String` (default `"native"`)
    - `audio_quality: String` (legacy preference retained for compatibility, default `"high"`)
    - `bluetooth_music_mode: bool` defaults to `true`. For a Bluetooth mono communications output, the shared default route can select a single verified stereo endpoint on the same accessory. An available explicitly selected endpoint takes precedence. With the native true-peak limiter active, Bluetooth music playback reserves 1 dB of additional peak headroom. Pure Direct bypasses it.
    - `stage` stores native stage preferences. `visualizer` is `aurora`, `neon_bar`, `radial`, `prism` or `off`. `lyrics` and `focus_lyrics` are `calm` or `kinetic`. `font_scale` defaults to `1.0` and is clamped to `0.75`–`1.75`.
    - `invidious_url: Option<String>`
    - `yt_dlp_path: Option<String>`
    - `cookies_path: Option<String>`
    - `sponsorblock_music_skip: bool` (default `true`)
    - `sponsorblock_video_categories: Vec<String>`
    - `discord_rpc_enabled: bool` (default `true`)
    - `tray_hibernate_webview: bool` (default `true`)
    - `cache_max_mb: u64` (default `2048`)
    - `eq: EqSettings` (`enabled`, `preset`, `bands_db`, `loudness_norm`, `crossfade_secs`, `bass_boost`, `pure_direct`, `true_peak_limiter`, `auto_headroom`, `crossfeed`)
    - `hide_shorts: bool` (default `true`)
    - `autoplay_radio: bool` (default `true`): whether similar music follows when the queue runs out. `QueueState.autoplay_radio` mirrors it.
    - `album_art_adaptive_tint: bool` (`#[serde(default)]`, default `false`)
    - `audio_output_device: Option<String>` (default `null`). A blank ID or `"default"` (case-insensitive) resolves to `null` and follows system output changes. Other IDs select a specific device.
    - `wasapi_exclusive: bool` (`#[serde(default)]`, default `false`)
    - `video_preferred_quality: String` (`#[serde(default = "default_video_quality")]`, default `"1080p"`)
    - `video_sync_native_audio: bool` (`#[serde(default = "default_true")]`, default `true`)
    - `ui_density: String` (`#[serde(default = "default_ui_density")]`, `"compact" | "standard" | "comfortable"`, default `"standard"`)
    - `custom_theme: CustomThemeConfig` (`#[serde(default)]`)
      - `enabled: bool` (default `false`)
      - `wallpaper_source: Option<String>` (default `null`; `"local"` for a saved upload or an HTTP(S) image URL). The wallpaper upload endpoint refuses direct local file paths.
      - `wallpaper_alpha: f32` (default `0.48`, `0.0..=1.0`)
      - `wallpaper_blur_px: f32` (default `0.0`)
      - `wallpaper_fit: String` (default `"cover"`)
      - `surface_alpha: f32` (default `0.84`)
      - `accent_hex: Option<String>` (default `null`, `#rrggbb`)
      - `accent_secondary_hex: Option<String>` (default `null`, `#rrggbb`)
      - `canvas_hex: Option<String>` (default `null`, `#rrggbb`)
      - `custom_css: Option<String>` (default `null`)
- The 20 canonical theme IDs in `CANONICAL_THEMES` are `studio-noir`, `kyoto-washi`, `oled-ink`, `braun-atelier`, `mcintosh-blue`, `nord-frost`, `tokyo-rain`, `sakura-dusk`, `matcha-zen`, `amber-tape`, `swiss-gallery`, `catppuccin-mocha`, `cyber-neon`, `sunset-lofi`, `emerald-vinyl`, `aurora-glass`, `crimson-studio`, `pastel-cream`, `ocean-abyss`, and `monochrome-zen`.
  - Legacy theme normalization (`normalize_theme_id`): `obsidian-vinyl` -> `studio-noir`, `kyoto-paper` -> `kyoto-washi`, `oled-pure` -> `oled-ink`, `phosphor-studio` -> `amber-tape`; unknown IDs -> `studio-noir`.
- `GET /api/theme/wallpaper` -> raw wallpaper bytes with stored `Content-Type` and `Cache-Control: no-store` (`404 Not Found` if no wallpaper is stored)
- `POST /api/theme/wallpaper` accepts raw uploads up to **15 MiB** (15 × 1024 × 1024 bytes). The router has a 16 MiB request limit.
  - Sending `application/json`, including a local `path`, returns `400 Bad Request`. Read the file on the client and upload its bytes.
  - `image/*` or `application/octet-stream`: stores raw image bytes (empty body or `> 15 MiB` returns `400 Bad Request`)
  - Unsupported `Content-Type` returns `400 Bad Request`
  - Response: `{ "ok": true, "wallpaper_source": String }`
- `DELETE /api/theme/wallpaper` -> clears the stored wallpaper (idempotent) -> `{ "ok": true }`
- `POST /api/axis` (body `{ "axis": "music" | "youtube" }`) -> switches the active axis without modifying playback state -> `<PlaybackSnapshot>` (`422 Unprocessable Entity` on unknown axis)
- `GET /api/audio/devices` -> `{ "active_device": String, "exclusive_active": bool, "devices": Vec<AudioDeviceInfo> }`
  - `AudioDeviceInfo`: `{ "id": String, "name": String, "is_default": bool, "supported_rates": Vec<u32>, "supports_exclusive": bool, "device_kind": String, "interface_kind": String, "mix_rate_hz": u32, "mix_channels": u16 }`. Zero indicates an unknown mix rate or channel count.
- `POST /api/audio/retry` retries a missing native output using the saved device and exclusive preference. It returns the same shape as `GET /api/audio/devices` and leaves playback and preferences unchanged when paused.
- `POST /api/audio/output` (body `{ "device_id": Option<String>, "exclusive": bool }`) -> `{ "active_device": String, "exclusive_active": bool, "devices": Vec<AudioDeviceInfo> }`

## Music Axis
- `GET /api/music/home` -> `<MusicHomeData>`
- `GET /api/music/home/personal` -> `{ "sections": Vec<MusicHomeSection> }`. Shelves made from what was heard on this device, best first; empty before the first counted plays. Ask for it after the feed and show it when it arrives. The answer is kept for the local day.
- `GET /api/music/hidden` returns an array of `{id, title, artist}`, most recently hidden first.
- `PUT /api/music/hidden` accepts `{"track":{"id":"AbCd0123-_Z","title":"Song","artist":"Artist"},"hidden":true}` and returns `{"ok":true}`. Use `hidden:false` with the same ID to restore it. Titles and artists are optional display labels, each limited to 512 characters. The case-sensitive track ID accepts 1–256 ASCII letters, digits, hyphens, underscores, dots or colons. Requests are idempotent. The local library filters Quick Picks, song shelves and individual discovery suggestions on this device. Search, charts, saved tracks, playlists, history, the queue and the YouTube account are unaffected.
- `GET /api/music/charts?country=JP` -> `<MusicChartsData>`
- `GET /api/music/search?q=<query>&filter=<all|songs|videos|playlists|albums|artists>` -> `<MusicSearchResults>`
  - `MusicSearchResults`: `{ "query": String, "tracks": Vec<Track>, "playlists": Vec<MusicShelfPlaylist>, "albums": Vec<AlbumCard>, "artists": Vec<ArtistCard>, "top"?: MusicSearchTop }`
  - `top` is YouTube Music's best match, `{ "kind": "artist" | "album" | "track", ...fields of that card or track }`. Its album or artist is not repeated in `albums` or `artists`. Podcast episodes are not returned.
  - `albums` and `artists` run YouTube Music's filtered search; `songs`, `videos` and `playlists` drop `top`, `albums` and `artists`.
  - `ArtistCard`: `{ "id": String, "name": String, "subtitle"?: String, "thumbnail_url": String }` (`id` is a channel id, `UC...`)
  - `AlbumCard`: `{ "id": String, "title": String, "artist"?: String, "artist_id"?: String, "year"?: String, "release_kind"?: String, "thumbnail_url": String }` (`id` is `MPREb_...`; `year` and `release_kind` are in the request language)
  - `Track.artists` (when the source names them one by one): `[{ "name": String, "id"?: String }]`
- `GET /api/music/artist?id=<UC...>&name=<name>` -> `<ArtistPage>`. `id` wins; a `name` without an id opens only an artist of exactly that name (full-width, case, spacing, punctuation and bracketed parts ignored), else `404`. A channel without music has a name and picture, no `top_tracks` and no `radio_id`.
  - `ArtistPage`: `{ "id": String, "name": String, "thumbnail_url": String, "audience"?: String, "description"?: String, "top_tracks": Vec<Track>, "top_tracks_id"?: String, "shelves": Vec<ArtistShelf>, "radio_id"?: String, "shuffle_id"?: String }`
  - `ArtistShelf`: `{ "title": String, "items": Vec<CatalogCard>, "more"?: { "id": String, "params"?: String } }`; `CatalogCard` is `{ "kind": "album" | "artist" | "playlist" | "track", ... }`
  - `radio_id` (`RDEM...`) plays through `GET /api/music/radio/:id`.
- `GET /api/music/artist/releases?id=<more.id>&params=<more.params>` -> `{ "items": Vec<CatalogCard> }`, the rest of a shelf (percent-encode `params`, which already contains `%3D`).
- `GET /api/music/album/:id` -> `<AlbumPage>` for an `MPREb_...` album or an album playlist id (`OLAK5uy_...`, `VLOLAK5uy_...`). Music-video rows carry the audio recording's id when the album has one. Rows this account cannot play stay with `playable: false`.
  - `AlbumPage`: `{ "id": String, "title": String, "artist": String, "artist_id"?: String, "artists": Vec<ArtistRef>, "year"?: String, "release_kind"?: String, "description"?: String, "thumbnail_url": String, "playlist_id"?: String, "tracks": [{ "number": u32, "playable": bool, "track": Track }] }`
  - `404` for an unknown or removed id, `400` for an id of another kind.
- `GET /api/music/radio/:id` -> `{ "tracks": Vec<Track> }`
- `GET /api/music/playlist/:id` -> `<Playlist>`. All pages of a long playlist. An `MPREb_...` album id returns that album's playable tracks under its title and cover. A page YouTube Music answers with nothing is `404`, never an empty playlist.
- `GET /api/music/palette/:id?url=<encoded_thumb_url>` -> `<AdaptivePalette>`
- `GET /api/music/discover?mode=<unheard_radar|new_artists|taste_bridge>&mood=<mood>&new_artists_only=<bool>&reroll=<u64>` -> `<DiscoveryFeed>` (`{ "mode": String, "mood": Option<String>, "excluded_known_count": usize, "tracks": Vec<DiscoveryTrack>, "mixes": Vec<PopularMix> }`)
  - `DiscoveryTrack`: `{ "track": Track, "reason": String, "is_new_artist": bool, "seed_label": Option<String> }`
  - `PopularMix`: `{ "id": String, "title": String, "subtitle": String, "thumbnail_url": String, "mood": String, "track_count_hint": Option<u32>, "unheard_ratio": Option<f32>, "tracks": Vec<Track> }`
- `GET /api/music/mixes?mood=<mood>&country=<country>` -> `{ "mixes": Vec<PopularMix> }`

## YouTube Cinema Axis (`rustyoutube`)
Return `403 Forbidden` `{ "error": "youtube_axis_disabled" }` if `!youtube_axis_enabled` or compiled without `rustyoutube` feature.
- `GET /api/youtube/home?hide_shorts=<bool>&continuation=<token>` -> `<YouTubeHomeData>` (`{ "sections": [{ "title": String, "items": Vec<VideoItem> }], "continuation"?: String }`; `hide_shorts` defaults to `AppConfig.hide_shorts`, which is `true`; non-empty `continuation` pages the next home items, empty falls back to the initial home feed)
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
- `axis_revision: u64` counts up when the player goes over to music or to video, and when a video starts. Follow `axis` only when this number is higher than the last one you saw: a message that comes late then cannot take the listener back.
- `audio_media_id: Option<String>`
- `output_device: Option<String>`
- `output_revision: u64` changes when the player refreshes the output route or device list. On change, request the device list again if visible.
- `wasapi_exclusive_active: bool`

Endpoints:
- `GET /api/player/state` -> `<PlaybackSnapshot>`
- `POST /api/player/play` (body `{ "track": Option<Track>, "video": Option<VideoItem>, "video_id": Option<String>, "axis": Option<AppAxis>, "position_ms": Option<u64>, "append_queue": Option<bool> }`) -> `<PlaybackSnapshot>`
  - A single track becomes the current one right after the track that was playing. Tracks the listener queued stay next, the radio tail is replaced by one that follows the new pick.
  - While YouTube cannot be reached, the player reports `loading`, keeps the track and its position, and goes on by itself once the connection is back.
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
- `GET /api/player/sleep-timer` returns the current `SleepTimerStatus` described under WebSocket events.
- `POST /api/player/sleep-timer` takes `{ "mode": String, "minutes": Option<u32> }` and returns `SleepTimerStatus`. Countdown modes default to 30 minutes, cap the duration at 480 minutes, and turn the timer off for zero.
- `POST /api/player/play-file` (body `{ "path": String }`) -> `<PlaybackSnapshot>`
  - During browser playback, this explicitly opened local file may be streamed through `GET /api/stream/audio/:id` while it is the current music track in this server session. The server checks the canonical path, supports byte ranges and uses `Cache-Control: no-store`. A stale or unknown `local:` ID returns `404` without a remote lookup. Opening the file in native mode also authorizes a later browser handoff during this session. The server does not serve the file while native playback owns the output.
- `GET /api/player/queue` -> `<QueueState>` (`{ "revision": u64, "items": Vec<Track>, "current_index": Option<usize>, "shuffle": bool, "repeat": RepeatMode, "autoplay_radio": bool, "radio_from": Option<usize> }`)
  - `radio_from` is where the radio tail starts: items from there on were added by the app because the queue was about to run out. It is absent while the listener chose everything. With shuffle on, the radio plays after the listener's tracks, in the order of the list.
  - `autoplay_radio` mirrors the saved preference (`AppConfig.autoplay_radio`, on by default).
  - `RepeatMode`: `"off" | "all" | "one"` (default `"off"`; `"one"` repeats the current track on automatic end-of-track while explicit `POST /api/player/next` still advances past the focused track and wraps at end)
- `POST /api/player/queue` (body `{ "tracks": Vec<Track>, "play_now": Option<bool>, "start_index": Option<usize>, "shuffle": Option<bool>, "repeat": Option<RepeatMode>, "autoplay_radio": Option<bool> }`) -> `<QueueState>`
  - When `play_now` is `true` and `tracks` is non-empty, replaces the entire queue with `tracks` and starts at `start_index`; the tracks before it stay in the queue as already passed. Without `start_index` it starts at the first track, or at a random one with shuffle on. When `play_now` is `false` or omitted, adds `tracks` behind everything the listener chose and in front of the radio.
  - `autoplay_radio` changes the saved preference, like `PUT /api/player/autoplay`. Leave it out when starting music.
- `PUT /api/player/autoplay` (body `{ "on": bool }`) -> `<QueueState>`. Saves whether similar music follows the queue. Switching it off drops the radio tracks still to come.
- `POST /api/player/radio` (body `{ "track": Track }`) -> `<PlaybackSnapshot>`. Replaces the queue with the track, plays it and fills the radio tail from it, also with autoplay off. The tail arrives with a later `state` event.
- `POST /api/player/queue/jump` (body `{ "index": usize, "revision": Option<u64> }`) -> `<PlaybackSnapshot>`
- `PUT /api/player/queue` (body `{ "from_index": usize, "to_index": usize, "revision": Option<u64> }`) -> `<QueueState>`
- `DELETE /api/player/queue` -> clears every queued item and sets `current_index` to `null` (idempotent; preserves `shuffle`, `repeat`, `autoplay_radio`) -> `<QueueState>`
- `DELETE /api/player/queue/:index?revision=N` -> `<QueueState>`
- `POST /api/player/queue/undo` (body `{ "revision": u64 }`) restores the most recent single removal at its original position and shuffle slot. Supply the revision returned by the removal. The player keeps its current playhead. A later queue edit, an earlier undo or a server restart invalidates this operation. Radio tracks the app adds in the meantime do not.
  - Jump, reorder and remove use zero-based indices. Send the revision of the displayed queue to reject stale edits, even for duplicate track IDs. Omitting it preserves the legacy behavior. On `400` with `queue_changed`, fetch the queue again.
- `POST /api/handoff` (body `{ "to_axis": AppAxis, "media_id": Option<String>, "position_ms": Option<u64> }`) -> `<PlaybackSnapshot>` (omitting `position_ms` during a same-ID `Music <-> YouTube` switch preserves the running native audio clock, queue, and A-B loop with zero restart)

## Streaming Proxy (Range / Caching)
- `GET /api/stream/audio/:id?token=...` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` audio stream (`audio/mp4`, `audio/webm`, etc., with `codecs="..."` when available). Serves from local LRU cache when hit (`Cache-Control: private, max-age=3600`), or proxies upstream (`Accept-Encoding: identity`, `Cache-Control: no-store`) with write-through caching and automatic 403/410 stream invalidation + retry.
- `GET /api/stream/video/:id?token=...&itag=<u32>&quality=<string>` -> Supports `Range: bytes=start-end` -> `206 Partial Content` or `200 OK` video stream (`video/mp4`, `video/webm`, with `codecs="..."` when available; returns `501 Not Implemented` `{ "error": "hls_manifest_not_direct" }` if only HLS is available). Accepts optional `?itag=` or `?quality=` (e.g., `1080p`, `1440p`, `2160p`), `Cache-Control: no-store`, and automatic 403/410 stream invalidation + retry.

## Library & External Services
- `GET /api/library/liked` -> `{ "tracks": Vec<Track> }`
- `POST /api/library/liked` (body `{ "track": Track, "liked": Option<bool> }`) -> `{ "liked": bool }`. With `liked` the track ends up liked or not, as asked, whatever another client did meanwhile. Without it the like is switched.
- `GET /api/library/playlists` -> `{ "playlists": Vec<Playlist> }`
- `POST /api/library/playlists` (body `{ "name": String, "description": Option<String>, "tracks": Option<Vec<Track>> }`) -> `<Playlist>`
- `POST /api/library/playlists/:id/tracks` (body `{ "track": Track }`) -> `<Playlist>`
- `DELETE /api/library/playlists/{id}/tracks/{track_id}?place=N&updated_at=...` -> removes one track with `track_id` from playlist `id` and returns updated `<Playlist>` (`404 Not Found` if playlist or track is missing)
  - `place` counts from 0 and tells copies of one song apart. It needs the `updated_at` of the playlist it was read from, percent-encoded. When the playlist has changed since, the answer is `400` with `playlist_changed` and nothing is removed. Without both, the first copy goes.
- `DELETE /api/library/playlists/:id` -> `{ "ok": true }`
- `GET /api/library/playlists/:id/export?format=m3u8|json` -> text/m3u8 or json download
- `GET /api/library/history` -> `{ "tracks": Vec<Track> }`. Songs heard for at least 5 seconds, newest first, each recording at most once per local day.
- `GET /api/library/stats` -> `<ListeningStats>`. Counts plays: 30 seconds heard, or half of a track shorter than a minute. Only time with moving audio is heard time; pauses and seeks add nothing. Uploads of the same recording count together, and a song with guests counts for its lead artist.
- `GET /api/library/cache` -> `<CacheSummary>`
- `DELETE /api/library/cache` -> `<CacheSummary>`
- `GET /api/tracks/:id/waveform` returns a `WaveformUpdate` or `null` with `Cache-Control: no-store`. Version 2 `peaks` represent contrast-scaled energy in each time bin. Aggregate visible intervals by time-weighted RMS. `covered_ms` limits the analyzed region. For jumps, take sections whose `start_ms` is strictly before the known playback duration and the active A–B loop end. Use chorus starts when available, otherwise use drop starts. `peak_drop_ms` and `climax_ms` are optional effect cues.
- `GET /api/lyrics/:id?title=...&artist=...&duration_ms=...` -> `<LyricsBundle>`
- `GET /api/lyrics/:id/offset` returns `{ "offset_ms": i64 }` for the track.
- `PUT /api/lyrics/:id/offset` takes `{ "offset_ms": i64 }` and returns `{ "ok": true }`. Both players adjust timing by 100 ms per click or 500 ms with Shift, within ±30 seconds.
- `GET /api/sponsorblock/:id?axis=music|youtube` -> `{ "segments": Vec<SponsorSegment> }`

### Cloud Playlist Mutations (Official YouTube Music Account)
- `POST /api/library/cloud-playlists`
  - Request body: `{ "title": String, "description"?: String, "privacy"?: "PRIVATE" | "UNLISTED" | "PUBLIC" | "private" | "unlisted" | "public", "video_ids"?: Vec<String> }` (`title.trim()` must be non-empty or returns `400 Bad Request`; `description` defaults to `""`, `privacy` defaults to `"PRIVATE"`, `video_ids` defaults to `[]`).
  - Response: `{ "ok": true, "id": String, "title": String, "description": String, "privacy": String, "video_ids": Vec<String>, "items": [{ "video_id": String, "set_video_id": String }] }`
- `POST /api/library/cloud-playlists/:id/tracks`
  - Request body: `{ "video_ids": Vec<String> }`
  - Response: `{ "ok": true, "playlist_id": String, "added": usize, "total": usize, "items": [{ "video_id": String, "set_video_id": String }] }` (`404 Not Found` if playlist is missing)
- `DELETE /api/library/cloud-playlists/:id/tracks/:video_id?set_video_id=<set_video_id>`
  - Query: optional `set_video_id: String` to disambiguate duplicate tracks on YouTube Music
  - Response: `{ "ok": true }` (`404 Not Found` if playlist or track is missing)

## AI Copilot, Credentials & Browser-Use Bridge
Provider settings (`AiProviderSettings`):
- `provider` (`AiProviderKind`): `"codex_cli" | "openai_oauth" | "openai_api" | "openrouter" | "gemini_api" | "anthropic_api" | "ollama" | "custom_openai_compatible"`
  - For Codex CLI, the configuration accepts `"codex"` as an input alias and returns `"codex_cli"`.
- `model`: `String`
- `base_url`: `Option<String>` (optional override; required for `custom_openai_compatible`, defaults to `http://127.0.0.1:11434/v1` for `ollama`)
- `oauth_client_id`: `Option<String>` (required for `openai_oauth` PKCE)
- `oauth_authorize_url`: `Option<String>`
- `oauth_token_url`: `Option<String>`
- `oauth_scopes`: `Option<String>`
- `max_steps`: `usize` (default `8`, clamped `1..=16`)
- `confirm_destructive`: `bool` (default `true`)

Credentials are encrypted via Windows DPAPI in `ai-secrets.dpapi` (`AI_SECRETS_FILE`); external CLI or browser auth caches are never accessed.

Endpoints:
- `GET /api/ai/config` -> `{ "provider": AiProviderKind, "model": String, "base_url": Option<String>, "oauth_client_id"?: Option<String>, "has_credentials": bool, "oauth_connected": bool, "connected": bool }`
- `PUT /api/ai/config` (body partial or full config JSON: `provider`, `model`, `base_url`, `oauth_client_id`, etc.) -> updated config JSON
- `POST /api/ai/credentials` (body `{ "provider"?: String, "model"?: String, "base_url"?: Option<String>, "api_key"?: String, "oauth_client_id"?: String }`) -> `{ "ok": true, "provider": String, "model": String, "base_url": Option<String>, "has_credentials": bool, "oauth_connected": bool, "connected": bool }`
- `DELETE /api/ai/credentials?provider=<provider>` (optional `?provider=` filter) -> `{ "ok": true, "provider": String, "model": String, "base_url": Option<String>, "has_credentials": bool, "oauth_connected": bool, "connected": bool }`
- `POST /api/ai/oauth/start` (body `{ "provider"?: "openai_oauth" | "openrouter", "model"?: String, "oauth_client_id"?: String }`) -> starts a loopback `127.0.0.1` PKCE S256 OAuth flow -> `{ "ok": bool, "provider": String, "model": String, "auth_url"?: String, "url"?: String, "connected"?: bool, "mode"?: String, "message"?: String }`
- `GET /api/ai/samples?locale=ja` returns the ordered array of `{id, group, title, detail, prompt?}`. Use `ja` or `en`. A nonempty `prompt` goes to `/api/ai/run`. Otherwise pass the ID to `/api/ai/action`. See the [catalog](COPILOT.md).
- `POST /api/ai/action` accepts `{"action":"focus_25","locale":"en","publish":false}` and returns `{action, reply, eq?, proposal?}`. Only the action is required. Unknown fields, unknown IDs and AI-only prompts are rejected. Local actions do not use an AI provider. A user-selected playback action takes effect immediately. EQ and playlist actions create drafts.
- Set `publish` to true to send cards to connected players. An optional `run_id` associates a card with its originating chat. An independent command omits it. For a suggested timer, playback rate or loop, set `suggest_only` and `publish` to true. This emits a `playback_offer` with its own ID and leaves the player untouched. After the user selects Apply, the UI submits that local action directly, using the playback position at that moment.
- `POST /api/ai/eq` accepts only `{"id":"<eq.id>","operation":"preview"}`. The operations are `preview` (20 seconds), `track` (until a track change or stop), `restore`, `save` (all tracks), and `undo` (latest unchanged save). A successful call returns `{id, status}`. A stale card cannot overwrite another audition. The server keeps up to 16 outstanding offers in memory. `eq_balance`, `eq_match_vocal`, `eq_match_sub`, `eq_match_warm`, `eq_match_air`, `eq_match_soft` and `eq_match_personal` require native decoding and at least three seconds of usable audio. `bands_db` is ordered from 32 Hz to 16 kHz. `bass_boost` gives the separate low-shelf boost in dB. Only `eq_match_personal` keeps the saved boost. Other profiles use zero. `dominant_band` is a zero-based index or null.
- When the source changes or playback stops, outstanding EQ offers tied to that source emit `eq_status` with status `expired`. Request the same track-matching action again to measure the current source. Generic presets remain available.
- `GET /api/player/state?view=copilot` returns the audible EQ, `temporary_eq`, playback measurements and at most 12 queue items. Indices remain absolute. `queue.first_visible_index` and `queue.total_items` describe the window. Omit the query for the full player snapshot with saved EQ settings.
- `POST /api/ai/run` accepts `{prompt, run_id?, provider?}` and returns `{reply, steps, tool_calls_executed, provider, model}` on success. Empty prompts and duplicate active IDs are rejected. Built-in prompts in either language use a restricted set of reads and search or draft tools. Edited questions use the regular assistant.
- The `final` step can include `detail.media`, an array of up to six distinct search or chart results. Each entry has `{axis: "music" | "youtube", id, title, byline, duration_ms}`. An unknown duration is zero. Only the returned ID and axis should be used to start playback on a user click. Do not derive playback targets from the reply text. Playlist drafts have their own cards.
- `POST /api/ai/cancel` accepts `{run_id?}` and returns `{ok, cancelled}`. A cancelled run returns `{ok:false, cancelled:true, run_id}`. Cancelling does not roll back completed operations.
- Both clients receive `WsEvent::AiStep` events. Match tool progress by run ID and call ID. Cards have kind `eq_offer`, `playlist_proposal` or `playback_offer`. Display cards without a run ID separately. Apply `eq_status` to the matching card ID. Status values are `preview`, `track`, `restored`, `saved`, `undone` and `expired`. Expiry after a save ends the undo window. A final event includes the reply up to 32 KiB. The run response contains the full reply.
- `POST /api/ai/propose-playlist` creates a draft. `POST /api/ai/approve-playlist` saves the chosen tracks to the requested destination and optionally starts playback.
- A `queue_unique` proposal includes `queue_copy: {track_count, duration_ms}`. These describe the full copy. Duration is null if any track length is unknown. The `tracks` array contains at most 50 preview tracks. Return the original `proposal_id` and preview tracks unchanged with `target: "local"` and `start_playback: false`. The player checks that the ordered unique IDs still match and saves the entire copy. If the contents changed, request a new draft. The original queue and playback position are preserved.
- `POST /api/ai/test` -> runs a non-billing live connection probe for the currently configured AI provider (refreshing expired OAuth tokens when a `refresh_token` is present, and strictly redacting any stored API key or OAuth secret from error messages) -> `{ "ok": bool, "provider": String, "model": String, "latency_ms": u64, "status_code": Option<u16>, "models": Vec<String>, "message": String }`
- `GET /api/ai/ollama/models?base_url=...` (optional `base_url`; enforces strict loopback SSRF guard allowing only `http`/`https` with host `127.0.0.1`, `localhost`, or `[::1]` and returns `400 Bad Request` otherwise) -> probes `{origin}/api/tags` with a 2.5s timeout (`no_proxy`) -> `{ "ok": true, "reachable": bool, "base_url": String, "models": Vec<String>, "message": String }`
- `POST /api/ui/command` (body UI action JSON `{ "type": "snapshot" | "click" | "type" | "select" | "scroll" | "navigate" | "wait", ... }` or `{ "action": { ... } }`; `snapshot` supports `maxElements` in `1..=500`, `click`/`type`/`select` accept `ref` (`data-ai-ref`) or `selector` / `matchText`, `scroll` accepts `deltaY` / `target` / `to`, `navigate` accepts `view` / `axis`, `wait` accepts `ms` in `0..=5000`) -> emits `WsEvent::UiCommand { request_id, action }` -> `{ "ok": bool, "request_id": String, "dispatched"?: bool, "action"?: Value, "result"?: Value, "error"?: Option<String>, "snapshot"?: Value }`
  - `type`, `select`, and `scroll` require a connected Web renderer (`--web` or `--legacy-webview`).
- `POST /api/ui/command-result` (body `{ "request_id": Option<String>, "ok": bool, "result": Option<Value>, "error"?: Option<String>, "snapshot"?: Value }`) -> `{ "ok": true }`

## Model Context Protocol (MCP)
UltraFastYT exposes 21 tools and 4 resources over both stdio (`UltraFastYT.exe mcp [--url <URL>] [--token <TOKEN>]`, newline-delimited JSON-RPC 2.0) and authenticated HTTP. With `mcp --no-ui-tools`, stdio omits `ui_snapshot`, `ui_act` and `ultrafastyt://ui/tree`, leaving 19 tools and 3 resources.
- `POST /mcp` (requires `X-Rytm-Token` or `?token=`, returns `401 Unauthorized` if missing/invalid)
  - Request body: JSON-RPC 2.0 object `{ "jsonrpc": "2.0", "id"?: Value, "method": String, "params"?: Value }`
  - Supported protocol versions: `"2025-03-26"` (default) and `"2024-11-05"` (compat)
  - Supported methods: `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/read`
  - Response: `200 OK` JSON-RPC 2.0 response `{ "jsonrpc": "2.0", "id": Value, "result" | "error": Value }`, or `204 No Content` with empty body for notifications (requests omitting `id`)
- Exposed tools (21): `get_player_state`, `control_playback`, `search_music`, `play_music`, `enqueue_tracks`, `search_youtube`, `play_youtube_video`, `get_charts`, `get_lyrics`, `list_playlists`, `propose_playlist`, `create_playlist`, `add_to_playlist`, `remove_from_playlist`, `delete_playlist`, `set_eq`, `set_theme`, `copilot_action`, `ui_snapshot`, `ui_act`, `run_ai_task`.
- `search_music` replies with `tracks` and `playlists` as above, plus `albums` (`id`, `title`, `artist`, `year`, `release_kind`) and `artists` (`id`, `name`); YouTube Music's best match comes first in its list. `limit` caps every list.
- `copilot_action` accepts one local ID, for example `{"action":"eq_balance"}`. Its reply contains the action, an explanation and optional measurements or a draft count. The player receives the approval card separately. The tool does not accept an offer ID or an approval operation. Timers, loops and playback rates from this tool are suggestions. Ordinary MCP sessions receive the full queue from `get_player_state`. A Copilot session uses the bounded player view.
- Exposed resources (4): `ultrafastyt://state`, `ultrafastyt://queue`, `ultrafastyt://playlists`, `ultrafastyt://ui/tree`.

## Legacy WebView bridge (`--legacy-webview`)

The legacy Web UI posts JSON strings such as `{ "cmd": "minimize" }` through `window.ipc.postMessage`. The `wry` handler supports these commands.
- `minimize`
- `maximize`
- `close` (minimizes to tray if `tray_hibernate_webview` or hides window, unless `{ "force": true }`)
- `drag` (calls `window.drag_window()`)
- `mini_mode` (`{ "enabled": bool }`) -> resizes/positions window to `360x112` always-on-top compact pill, or restores normal size
- `hibernate` -> destroys WebView2 instance while keeping Rust audio/tray/SMTC alive
- `open_login` -> opens the isolated official Google/YouTube Music sign-in WebView2 window
- `switch_account` -> opens the isolated WebView2 window on Google `AccountChooser` to pick/switch accounts
- `fullscreen` (`{ "enabled": Option<bool> }`) -> sets or toggles borderless fullscreen on the main window
- `sign_out` -> clears the DPAPI session and isolated login WebView2 browsing data
