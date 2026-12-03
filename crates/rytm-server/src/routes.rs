//! REST route handlers covering `docs/API_CONTRACT.md` byte-for-byte, plus the static UI
//! asset handlers (`/` and `/styles/*`, `/js/*`, `/assets/*`), which are registered without
//! authentication so the initial HTML can bootstrap.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rytm_core::{AppAxis, AppConfig, PlaybackSnapshot, QueueState, WsEvent};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::{BackendError, EnqueueRequest, ExportFormat, PlayRequest, SignInResponse};
use crate::{proxy, ServerState};

/// Engine label reported by `/api/health`.
pub const AUDIO_ENGINE: &str = "rust-cpal-symphonia";

// ---------------------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------------------

/// All authenticated `/api/*` routes (still generic over state; auth is layered in
/// [`crate::build_router`]).
pub fn api_router() -> Router<Arc<ServerState>> {
    Router::new()
        // Health & settings
        .route("/api/health", get(health))
        .route("/api/settings", get(get_settings).put(put_settings))
        // Official YouTube Music login & cloud library
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/sign-in", post(auth_sign_in))
        .route("/api/auth/sign-out", post(auth_sign_out))
        .route("/api/music/cloud/liked", get(music_cloud_liked))
        .route("/api/music/cloud/playlists", get(music_cloud_playlists))
        .route("/api/music/cloud/history", get(music_cloud_history))
        // Music axis
        .route("/api/music/home", get(music_home))
        .route("/api/music/charts", get(music_charts))
        .route("/api/music/search", get(music_search))
        .route("/api/music/radio/{id}", get(music_radio))
        .route("/api/music/playlist/{id}", get(music_playlist))
        .route("/api/music/palette/{id}", get(music_palette))
        // RustYoutube axis
        .route("/api/youtube/search", get(youtube_search))
        .route("/api/youtube/video/{id}", get(youtube_video))
        .route(
            "/api/youtube/subscriptions",
            get(youtube_subscriptions).post(youtube_subscribe),
        )
        .route("/api/youtube/subscriptions/feed", get(youtube_feed))
        .route(
            "/api/youtube/subscriptions/{channel_id}",
            delete(youtube_unsubscribe),
        )
        .route(
            "/api/youtube/watch-later",
            get(youtube_watch_later).post(youtube_add_watch_later),
        )
        .route(
            "/api/youtube/watch-later/{id}",
            delete(youtube_remove_watch_later),
        )
        // Player, queue & handoff
        .route("/api/player/state", get(player_state))
        .route("/api/player/play", post(player_play))
        .route("/api/player/pause", post(player_pause))
        .route("/api/player/resume", post(player_resume))
        .route("/api/player/next", post(player_next))
        .route("/api/player/prev", post(player_prev))
        .route("/api/player/seek", post(player_seek))
        .route("/api/player/volume", post(player_volume))
        .route("/api/player/eq", post(player_eq))
        .route("/api/player/ab-loop", post(player_ab_loop))
        .route(
            "/api/player/queue",
            get(player_queue).post(player_enqueue).put(player_reorder),
        )
        .route("/api/player/queue/{index}", delete(player_dequeue))
        .route("/api/handoff", post(handoff))
        // Streaming proxy
        .route("/api/stream/audio/{id}", get(proxy::stream_audio))
        .route("/api/stream/video/{id}", get(proxy::stream_video))
        // Library & external services
        .route(
            "/api/library/liked",
            get(library_liked).post(library_toggle_like),
        )
        .route(
            "/api/library/playlists",
            get(library_playlists).post(library_create_playlist),
        )
        .route("/api/library/playlists/{id}/tracks", post(library_add_track))
        .route("/api/library/playlists/{id}", delete(library_delete_playlist))
        .route(
            "/api/library/playlists/{id}/export",
            get(library_export_playlist),
        )
        .route("/api/library/history", get(library_history))
        .route("/api/library/stats", get(library_stats))
        .route(
            "/api/library/cache",
            get(library_cache).delete(library_clear_cache),
        )
        .route("/api/lyrics/{id}", get(lyrics))
        .route("/api/sponsorblock/{id}", get(sponsorblock))
}

// ---------------------------------------------------------------------------------------
// Health & settings
// ---------------------------------------------------------------------------------------

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    ram_mb: f32,
    rustyoutube_compiled: bool,
    youtube_axis_enabled: bool,
    axis: AppAxis,
    audio_engine: String,
}

async fn health(State(state): State<Arc<ServerState>>) -> Result<Json<HealthResponse>, BackendError> {
    let ram_mb = state.backend.ram_mb().await?;
    let rustyoutube_compiled = state.backend.rustyoutube_compiled().await?;
    let config = state.backend.get_config().await?;
    let snapshot = state.backend.snapshot().await?;
    let audio_engine = if snapshot.audio_engine.is_empty() {
        AUDIO_ENGINE.to_string()
    } else {
        snapshot.audio_engine
    };
    Ok(Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        ram_mb,
        rustyoutube_compiled,
        youtube_axis_enabled: config.youtube_axis_enabled,
        axis: snapshot.axis,
        audio_engine,
    }))
}

async fn get_settings(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<AppConfig>, BackendError> {
    Ok(Json(state.backend.get_config().await?))
}

async fn put_settings(
    State(state): State<Arc<ServerState>>,
    Json(config): Json<AppConfig>,
) -> Result<Json<AppConfig>, BackendError> {
    Ok(Json(state.backend.update_config(config).await?))
}

// ---------------------------------------------------------------------------------------
// Official YouTube Music login & cloud library
// ---------------------------------------------------------------------------------------

async fn auth_status(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::AccountStatus>, BackendError> {
    Ok(Json(state.backend.auth_status().await?))
}

async fn auth_sign_in(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<SignInResponse>, BackendError> {
    Ok(Json(state.backend.auth_sign_in().await?))
}

async fn auth_sign_out(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::AccountStatus>, BackendError> {
    Ok(Json(state.backend.auth_sign_out().await?))
}

async fn music_cloud_liked(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.music_cloud_liked().await?;
    Ok(Json(json!({ "tracks": tracks })))
}

async fn music_cloud_playlists(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let playlists = state.backend.music_cloud_playlists().await?;
    Ok(Json(json!({ "playlists": playlists })))
}

async fn music_cloud_history(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.music_cloud_history().await?;
    Ok(Json(json!({ "tracks": tracks })))
}

// ---------------------------------------------------------------------------------------
// Music axis
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ChartsParams {
    country: Option<String>,
}

async fn music_home(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::MusicHomeData>, BackendError> {
    Ok(Json(state.backend.music_home().await?))
}

async fn music_charts(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<ChartsParams>,
) -> Result<Json<rytm_core::MusicChartsData>, BackendError> {
    let country = params.country.unwrap_or_else(|| "US".to_string());
    Ok(Json(state.backend.music_charts(country).await?))
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: Option<String>,
    filter: Option<String>,
}

async fn music_search(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<SearchParams>,
) -> Result<Json<rytm_core::MusicSearchResults>, BackendError> {
    let query = params.q.unwrap_or_default();
    let filter = params.filter.unwrap_or_else(|| "all".to_string());
    Ok(Json(state.backend.music_search(query, filter).await?))
}

async fn music_radio(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.music_radio(id).await?;
    Ok(Json(json!({ "tracks": tracks })))
}

async fn music_playlist(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<rytm_core::Playlist>, BackendError> {
    Ok(Json(state.backend.music_playlist(id).await?))
}

#[derive(Debug, Deserialize)]
struct PaletteParams {
    url: Option<String>,
}

async fn music_palette(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<PaletteParams>,
) -> Result<Json<rytm_core::AdaptivePalette>, BackendError> {
    Ok(Json(
        state
            .backend
            .palette_for_url(id, params.url)
            .await?,
    ))
}

// ---------------------------------------------------------------------------------------
// YouTube axis
// ---------------------------------------------------------------------------------------

async fn require_youtube_axis(state: &ServerState) -> Result<(), BackendError> {
    let compiled = state.backend.rustyoutube_compiled().await?;
    let config = state.backend.get_config().await?;
    if compiled && config.youtube_axis_enabled {
        Ok(())
    } else {
        Err(BackendError::YoutubeDisabled)
    }
}

#[derive(Debug, Deserialize)]
struct YoutubeSearchParams {
    q: Option<String>,
    hide_shorts: Option<bool>,
}

async fn youtube_search(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<YoutubeSearchParams>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let query = params.q.unwrap_or_default();
    let items = state
        .backend
        .youtube_search(query.clone(), params.hide_shorts.unwrap_or(false))
        .await?;
    Ok(Json(json!({ "query": query, "items": items })))
}

async fn youtube_video(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<rytm_core::VideoDetails>, BackendError> {
    require_youtube_axis(&state).await?;
    Ok(Json(state.backend.youtube_video(id).await?))
}

async fn youtube_subscriptions(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let subscriptions = state.backend.youtube_subscriptions().await?;
    Ok(Json(json!({ "subscriptions": subscriptions })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct SubscribeBody {
    channel_id: String,
    name: String,
    avatar_url: Option<String>,
}

async fn youtube_subscribe(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<SubscribeBody>,
) -> Result<Json<rytm_core::ChannelSubscription>, BackendError> {
    require_youtube_axis(&state).await?;
    Ok(Json(
        state
            .backend
            .youtube_subscribe(body.channel_id, body.name, body.avatar_url)
            .await?,
    ))
}

async fn youtube_unsubscribe(
    State(state): State<Arc<ServerState>>,
    Path(channel_id): Path<String>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    state.backend.youtube_unsubscribe(channel_id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn youtube_feed(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let items = state.backend.youtube_feed().await?;
    Ok(Json(json!({ "items": items })))
}

async fn youtube_watch_later(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let items = state.backend.youtube_watch_later().await?;
    Ok(Json(json!({ "items": items })))
}

async fn youtube_add_watch_later(
    State(state): State<Arc<ServerState>>,
    Json(item): Json<rytm_core::VideoItem>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    state.backend.youtube_add_watch_later(item).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn youtube_remove_watch_later(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    state.backend.youtube_remove_watch_later(id).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------------------
// Player, queue & handoff
// ---------------------------------------------------------------------------------------

async fn player_state(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.snapshot().await?))
}

async fn player_play(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<PlayRequest>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.play(request).await?))
}

async fn player_pause(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.pause().await?))
}

async fn player_resume(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.resume().await?))
}

async fn player_next(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.next().await?))
}

async fn player_prev(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.prev().await?))
}

#[derive(Debug, Deserialize)]
struct SeekBody {
    position_ms: u64,
}

async fn player_seek(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<SeekBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.seek(body.position_ms).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct VolumeBody {
    volume: Option<f32>,
    muted: Option<bool>,
    playback_rate: Option<f32>,
}

async fn player_volume(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<VolumeBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(
        state
            .backend
            .set_volume(body.volume, body.muted, body.playback_rate)
            .await?,
    ))
}

async fn player_eq(
    State(state): State<Arc<ServerState>>,
    Json(eq): Json<rytm_core::EqSettings>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.set_eq(eq).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct AbLoopBody {
    a_ms: Option<u64>,
    b_ms: Option<u64>,
    clear: Option<bool>,
}

async fn player_ab_loop(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AbLoopBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(
        state
            .backend
            .set_ab_loop(body.a_ms, body.b_ms, body.clear.unwrap_or(false))
            .await?,
    ))
}

async fn player_queue(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.get_queue().await?))
}

async fn player_enqueue(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<EnqueueRequest>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.enqueue(request).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct ReorderBody {
    from_index: usize,
    to_index: usize,
}

async fn player_reorder(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<ReorderBody>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(
        state
            .backend
            .reorder_queue(body.from_index, body.to_index)
            .await?,
    ))
}

async fn player_dequeue(
    State(state): State<Arc<ServerState>>,
    Path(index): Path<usize>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.remove_queue_item(index).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct HandoffBody {
    to_axis: AppAxis,
    media_id: Option<String>,
    position_ms: Option<u64>,
}

async fn handoff(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<HandoffBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(
        state
            .backend
            .handoff(body.to_axis, body.media_id, body.position_ms)
            .await?,
    ))
}

// ---------------------------------------------------------------------------------------
// Library & external services
// ---------------------------------------------------------------------------------------

async fn library_liked(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.list_liked().await?;
    Ok(Json(json!({ "tracks": tracks })))
}

#[derive(Debug, Deserialize)]
struct LikeBody {
    track: rytm_core::Track,
}

async fn library_toggle_like(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<LikeBody>,
) -> Result<Json<Value>, BackendError> {
    let liked = state.backend.toggle_like(body.track).await?;
    Ok(Json(json!({ "liked": liked })))
}

async fn library_playlists(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let playlists = state.backend.list_playlists().await?;
    Ok(Json(json!({ "playlists": playlists })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct CreatePlaylistBody {
    name: String,
    description: Option<String>,
    tracks: Option<Vec<rytm_core::Track>>,
}

async fn library_create_playlist(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<CreatePlaylistBody>,
) -> Result<Json<rytm_core::Playlist>, BackendError> {
    Ok(Json(
        state
            .backend
            .create_playlist(body.name, body.description, body.tracks.unwrap_or_default())
            .await?,
    ))
}

async fn library_add_track(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<LikeBody>,
) -> Result<Json<rytm_core::Playlist>, BackendError> {
    Ok(Json(state.backend.add_playlist_track(id, body.track).await?))
}

async fn library_delete_playlist(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, BackendError> {
    state.backend.delete_playlist(id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
struct ExportParams {
    format: Option<String>,
}

async fn library_export_playlist(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<ExportParams>,
) -> Result<Response, BackendError> {
    let format = match params.format.as_deref().unwrap_or("m3u8") {
        "json" => ExportFormat::Json,
        "m3u8" | "m3u" => ExportFormat::M3u8,
        other => {
            return Ok((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("unknown export format: {other}") })),
            )
                .into_response());
        }
    };
    let document = state.backend.export_playlist(id.clone(), format).await?;

    let mut response = (StatusCode::OK, Body::from(document)).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.mime_type()),
    );
    let safe_id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let filename = format!(
        "playlist-{}.{}",
        if safe_id.is_empty() { "export" } else { &safe_id },
        format.as_str()
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

async fn library_history(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.history().await?;
    Ok(Json(json!({ "tracks": tracks })))
}

async fn library_stats(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::ListeningStats>, BackendError> {
    Ok(Json(state.backend.stats().await?))
}

async fn library_cache(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::CacheSummary>, BackendError> {
    Ok(Json(state.backend.cache_summary().await?))
}

async fn library_clear_cache(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::CacheSummary>, BackendError> {
    Ok(Json(state.backend.clear_cache().await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct LyricsParams {
    title: Option<String>,
    artist: Option<String>,
    duration_ms: Option<u64>,
}

async fn lyrics(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<LyricsParams>,
) -> Result<Json<rytm_core::LyricsBundle>, BackendError> {
    Ok(Json(
        state
            .backend
            .lyrics(id, params.title, params.artist, params.duration_ms)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct SponsorParams {
    axis: Option<String>,
}

async fn sponsorblock(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<SponsorParams>,
) -> Result<Json<Value>, BackendError> {
    let axis = params.axis.as_deref().and_then(|axis| match axis {
        "music" => Some(AppAxis::Music),
        "youtube" | "you_tube" => Some(AppAxis::YouTube),
        _ => None,
    });
    let segments = state.backend.sponsorblock(id, axis).await?;
    Ok(Json(json!({ "segments": segments })))
}

// ---------------------------------------------------------------------------------------
// Static UI assets (unauthenticated)
// ---------------------------------------------------------------------------------------

/// `GET /` — serves the `index.html` UI shell.
pub async fn index(State(state): State<Arc<ServerState>>) -> Response {
    serve_asset(&state, "index.html")
}

/// `GET /{path}` — serves `js/*`, `styles/*`, `assets/*` and any other static asset.
pub async fn static_asset(State(state): State<Arc<ServerState>>, Path(path): Path<String>) -> Response {
    serve_asset(&state, &path)
}

fn serve_asset(state: &ServerState, path: &str) -> Response {
    match (state.static_assets)(path) {
        Some((bytes, mime)) => {
            let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&mime)
                    .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            );
            response
        }
        None => (StatusCode::NOT_FOUND, "asset not found").into_response(),
    }
}

// ---------------------------------------------------------------------------------------
// Broadcast helper used by integrators (kept here so route semantics live in one place)
// ---------------------------------------------------------------------------------------

/// Push a toast event through the server's WebSocket hub (mirrors `WsEvent::Toast`).
pub fn broadcast_toast(state: &ServerState, level: &str, message: &str) {
    state.ws.send(WsEvent::Toast {
        level: level.to_string(),
        message: message.to_string(),
    });
}
