//! REST route handlers covering `docs/API_CONTRACT.md` byte-for-byte, plus the static UI
//! asset handlers (`/` and `/styles/*`, `/js/*`, `/assets/*`), which are registered without
//! authentication so the initial HTML can bootstrap.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rytm_core::{ApplyHardwareSetupRequest, HardwareDiagnosis};
use rytm_core::copilot::{
    ActionReply, ActionRequest, EqReceipt, EqRequest, LocalizedSample, SAMPLES,
};
use rytm_core::i18n::Locale;
use rytm_core::{
    AppAxis, AppConfig, ApprovePlaylistProposalRequest, PlaybackSnapshot, ProposePlaylistRequest,
    QueueState, TalkTranslateRequest, UpdateStatus,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::backend::{
    AudioOutputState, BackendError, EnqueueRequest, ExportFormat, PlayRequest, SignInResponse,
};
use crate::{ServerState, proxy};

/// Engine label reported by `/api/health`.
pub const AUDIO_ENGINE: &str = "rust-cpal-symphonia";

/// Body-limit layer applied specifically to `/api/theme/wallpaper` (16 MiB), so the
/// 15 MiB wallpaper ceiling clears axum's default 2 MiB request-body limit.
const WALLPAPER_BODY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
/// Largest raw wallpaper upload accepted by `POST /api/theme/wallpaper`.
const MAX_WALLPAPER_UPLOAD_BYTES: usize = 15 * 1024 * 1024;

// ---------------------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------------------

/// All authenticated `/api/*` routes (still generic over state; auth is layered in
/// [`crate::build_router`]).
pub fn api_router() -> Router<Arc<ServerState>> {
    Router::new()
        // Health & settings
        .route("/api/health", get(health))
        .route("/api/update/status", get(update_status))
        .route("/api/update/check", post(update_check))
        .route("/api/update/apply", post(update_apply))
        .route("/api/settings", get(get_settings).put(put_settings))
        // Theme wallpaper & axis switching
        .route(
            "/api/theme/wallpaper",
            get(theme_get_wallpaper)
                .post(theme_post_wallpaper)
                .delete(theme_delete_wallpaper)
                .layer(DefaultBodyLimit::max(WALLPAPER_BODY_LIMIT_BYTES)),
        )
        .route("/api/axis", post(set_axis))
        // Official YouTube Music login & cloud library
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/sign-in", post(auth_sign_in))
        .route("/api/auth/sign-out", post(auth_sign_out))
        .route("/api/music/cloud/liked", get(music_cloud_liked))
        .route("/api/music/cloud/playlists", get(music_cloud_playlists))
        .route("/api/music/cloud/history", get(music_cloud_history))
        // Music axis
        .route("/api/music/home", get(music_home))
        .route("/api/music/home/personal", get(music_home_personal))
        .route(
            "/api/music/hidden",
            get(hidden_recommendations).put(set_recommendation_hidden),
        )
        .route("/api/music/charts", get(music_charts))
        .route("/api/music/search", get(music_search))
        .route("/api/music/radio/{id}", get(music_radio))
        .route("/api/music/playlist/{id}", get(music_playlist))
        .route("/api/music/artist", get(music_artist))
        .route("/api/music/artist/releases", get(music_artist_releases))
        .route("/api/music/album/{id}", get(music_album))
        .route("/api/music/palette/{id}", get(music_palette))
        .route("/api/music/discover", get(music_discover))
        .route("/api/music/mixes", get(music_mixes))
        // Audio devices & output
        .route("/api/audio/devices", get(audio_devices))
        .route("/api/audio/output", post(set_audio_output))
        .route("/api/audio/retry", post(retry_audio_output))
        // RustYoutube axis
        .route("/api/youtube/home", get(youtube_home))
        .route("/api/youtube/search", get(youtube_search))
        .route("/api/youtube/video/{id}", get(youtube_video))
        .route("/api/youtube/streams/{id}", get(youtube_streams))
        .route("/api/youtube/captions/{id}", get(youtube_captions))
        .route(
            "/api/youtube/talk-translate/status",
            get(youtube_talk_translate_status),
        )
        .route(
            "/api/youtube/talk-translate/start",
            post(youtube_talk_translate_start),
        )
        .route(
            "/api/youtube/talk-translate/stop",
            post(youtube_talk_translate_stop),
        )
        .route(
            "/api/youtube/talk-translate/translate",
            post(youtube_talk_translate),
        )
        .route("/api/youtube/comments/{id}", get(youtube_comments))
        .route(
            "/api/youtube/channel/{channel_id}/videos",
            get(youtube_channel_videos),
        )
        .route(
            "/api/youtube/progress",
            get(youtube_list_progress).post(youtube_save_progress),
        )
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
        .route("/api/player/sync-position", post(player_sync_position))
        .route("/api/queue/play-next", post(player_play_next))
        .route("/api/player/volume", post(player_volume))
        .route("/api/player/eq", post(player_eq))
        .route("/api/player/ab-loop", post(player_ab_loop))
        .route("/api/player/prefetch", post(player_prefetch))
        .route("/api/player/video-ended", post(player_video_ended))
        .route("/api/player/autoplay", put(player_autoplay))
        .route("/api/player/radio", post(player_radio))
        .route(
            "/api/player/sleep-timer",
            get(player_sleep_timer).post(player_set_sleep_timer),
        )
        .route("/api/player/play-file", post(player_play_file))
        .route(
            "/api/player/queue",
            get(player_queue)
                .post(player_enqueue)
                .put(player_reorder)
                .delete(player_clear_queue),
        )
        .route("/api/player/queue/jump", post(player_queue_jump))
        .route("/api/player/queue/undo", post(player_undo_removal))
        .route("/api/player/queue/{index}", delete(player_dequeue))
        .route("/api/handoff", post(handoff))
        // Streaming proxy
        .route("/api/stream/audio/{id}", get(proxy::stream_audio))
        .route("/api/stream/video/{id}", get(proxy::stream_video))
        // Library & external services
        .route(
            "/api/library/liked",
            get(library_liked).post(library_like),
        )
        .route(
            "/api/library/playlists",
            get(library_playlists).post(library_create_playlist),
        )
        .route(
            "/api/library/playlists/{id}/tracks",
            post(library_add_track),
        )
        .route(
            "/api/library/playlists/{id}/tracks/{track_id}",
            delete(library_remove_track),
        )
        .route(
            "/api/library/playlists/{id}",
            delete(library_delete_playlist),
        )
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
        .route(
            "/api/lyrics/{id}/instrumental",
            axum::routing::put(set_lyrics_instrumental),
        )
        .route("/api/tracks/{id}/chord-chart", get(get_track_chord_chart))
        .route("/api/system/logs/open", post(open_log_folder))
        .route("/api/system/hardware", get(hardware_diagnosis))
        .route("/api/system/hardware/apply", post(apply_hardware_setup))
        .route("/api/sheetsage/status", get(sheetsage_status))
        .route("/api/sheetsage/start", post(sheetsage_start))
        .route("/api/sheetsage/stop", post(sheetsage_stop))
        .route(
            "/api/lyrics/{id}/offset",
            get(lyrics_offset).put(set_lyrics_offset),
        )
        .route("/api/tracks/{id}/waveform", get(get_track_waveform))
        .route("/api/sponsorblock/{id}", get(sponsorblock))
        // Cloud playlists
        .route(
            "/api/library/cloud-playlists",
            get(music_cloud_playlists).post(library_create_cloud_playlist),
        )
        .route(
            "/api/library/cloud-playlists/{id}/tracks",
            post(library_add_cloud_playlist_tracks),
        )
        .route(
            "/api/library/cloud-playlists/{id}/tracks/{video_id}",
            delete(library_remove_cloud_playlist_track),
        )
        // AI assistant & credentials
        .route("/api/ai/config", get(ai_get_config).put(ai_update_config))
        .route(
            "/api/ai/credentials",
            post(ai_save_credentials).delete(ai_clear_credentials),
        )
        .route("/api/ai/oauth/start", post(ai_start_oauth))
        .route("/api/ai/run", post(ai_run))
        .route("/api/ai/samples", get(ai_samples))
        .route("/api/ai/action", post(ai_action))
        .route("/api/ai/eq", post(ai_eq))
        .route("/api/ai/cancel", post(ai_cancel))
        .route("/api/ai/test", post(ai_test_connection))
        .route("/api/ai/ollama/models", get(ai_list_ollama_models))
        .route("/api/ai/propose-playlist", post(ai_propose_playlist))
        .route("/api/ai/approve-playlist", post(ai_approve_playlist))
        // UI command bridge & MCP
        .route("/api/ui/command", post(ui_execute_command))
        .route("/api/ui/command-result", post(ui_submit_command_result))
        .route("/mcp", post(mcp_handle_rpc))
}

// ---------------------------------------------------------------------------------------
// Health & settings
// ---------------------------------------------------------------------------------------

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
struct HealthResponse {
    ok: bool,
    version: String,
    ram_mb: f32,
    rustyoutube_compiled: bool,
    youtube_axis_enabled: bool,
    axis: AppAxis,
    audio_engine: String,
    can_switch_audio_engine: bool,
}

async fn health(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<HealthResponse>, BackendError> {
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
        version: state.backend.app_version(),
        ram_mb,
        rustyoutube_compiled,
        youtube_axis_enabled: config.youtube_axis_enabled,
        axis: snapshot.axis,
        audio_engine,
        can_switch_audio_engine: state.backend.can_switch_audio_engine(),
    }))
}

#[derive(Default, Deserialize)]
struct UpdateCheckRequest {
    include_prereleases: Option<bool>,
}

#[derive(Default, Deserialize)]
struct UpdateApplyRequest {
    version: Option<String>,
    include_prereleases: Option<bool>,
}

async fn update_status(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<UpdateStatus>, BackendError> {
    Ok(Json(state.backend.update_status().await?))
}

async fn update_check(
    State(state): State<Arc<ServerState>>,
    body: Option<Json<UpdateCheckRequest>>,
) -> Result<Json<UpdateStatus>, BackendError> {
    let Json(request) = body.unwrap_or_default();
    Ok(Json(
        state
            .backend
            .update_check(request.include_prereleases)
            .await?,
    ))
}

async fn update_apply(
    State(state): State<Arc<ServerState>>,
    body: Option<Json<UpdateApplyRequest>>,
) -> Result<Json<UpdateStatus>, BackendError> {
    let Json(request) = body.unwrap_or_default();
    Ok(Json(
        state
            .backend
            .update_apply(request.version, request.include_prereleases)
            .await?,
    ))
}

async fn get_settings(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<AppConfig>, BackendError> {
    Ok(Json(state.backend.get_config().await?))
}

/// Lays `changes` over `saved`, section by section.
fn merge_settings(saved: &mut Value, changes: Value) {
    match (saved, changes) {
        (Value::Object(saved), Value::Object(changes)) => {
            for (key, change) in changes {
                merge_settings(saved.entry(key).or_insert(Value::Null), change);
            }
        }
        (saved, change) => *saved = change,
    }
}

/// A key the client leaves out keeps its saved value, also inside a section.
async fn put_settings(
    State(state): State<Arc<ServerState>>,
    Json(changes): Json<serde_json::Map<String, Value>>,
) -> Result<Json<AppConfig>, BackendError> {
    let invalid = |error| BackendError::bad_request(format!("invalid settings: {error}"));
    let saved = state.backend.get_config().await?;
    let mut merged = serde_json::to_value(saved).map_err(invalid)?;
    merge_settings(&mut merged, Value::Object(changes));
    let config = serde_json::from_value(merged).map_err(invalid)?;
    Ok(Json(state.backend.update_config(config).await?))
}

// ---------------------------------------------------------------------------------------
// Theme wallpaper & axis switching
// ---------------------------------------------------------------------------------------

/// `GET /api/theme/wallpaper` — the stored wallpaper bytes with their `Content-Type`
/// and `Cache-Control: no-store`.
async fn theme_get_wallpaper(
    State(state): State<Arc<ServerState>>,
) -> Result<Response, BackendError> {
    let (bytes, content_type) = state.backend.load_wallpaper().await?;
    let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Store an image upload of up to 15 MiB as the wallpaper.
async fn theme_post_wallpaper(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, BackendError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    let source = if content_type == "application/json" {
        return Err(BackendError::bad_request(
            "local path wallpaper import is disabled; upload raw image bytes",
        ));
    } else if content_type.starts_with("image/") || content_type == "application/octet-stream" {
        if body.is_empty() {
            return Err(BackendError::bad_request("empty wallpaper body"));
        }
        if body.len() > MAX_WALLPAPER_UPLOAD_BYTES {
            return Err(BackendError::bad_request(format!(
                "wallpaper too large: {} bytes (max {MAX_WALLPAPER_UPLOAD_BYTES})",
                body.len()
            )));
        }
        state
            .backend
            .save_wallpaper_bytes(body.to_vec(), content_type)
            .await?
    } else {
        return Err(BackendError::bad_request(format!(
            "unsupported wallpaper content-type: {content_type}"
        )));
    };
    Ok(Json(json!({ "ok": true, "wallpaper_source": source })))
}

/// `DELETE /api/theme/wallpaper` — clears the stored wallpaper (idempotent).
async fn theme_delete_wallpaper(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    state.backend.delete_wallpaper().await?;
    Ok(Json(json!({ "ok": true })))
}

/// Body of `POST /api/axis`.
#[derive(Debug, Deserialize)]
struct AxisBody {
    axis: AppAxis,
}

/// `POST /api/axis` — switch the active axis and return the updated snapshot.
async fn set_axis(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AxisBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.switch_axis(body.axis).await?))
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
    genre: Option<String>,
    genre_params: Option<String>,
}

async fn music_home(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::MusicHomeData>, BackendError> {
    Ok(Json(state.backend.music_home().await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecommendationVisibility {
    track: rytm_core::HiddenRecommendation,
    hidden: bool,
}

async fn music_home_personal(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    let sections = state.backend.music_home_personal().await?;
    Ok(Json(json!({ "sections": sections })))
}

async fn hidden_recommendations(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Vec<rytm_core::HiddenRecommendation>>, BackendError> {
    Ok(Json(state.backend.hidden_recommendations().await?))
}

async fn set_recommendation_hidden(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<RecommendationVisibility>,
) -> Result<Json<Value>, BackendError> {
    state
        .backend
        .set_recommendation_hidden(body.track, body.hidden)
        .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

async fn music_charts(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<ChartsParams>,
) -> Result<Json<rytm_core::MusicChartsData>, BackendError> {
    let country = params.country.unwrap_or_else(|| "US".to_string());
    if let Some(genre) = params
        .genre
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(Json(
            state
                .backend
                .music_genre_charts(country, genre.to_string(), params.genre_params)
                .await?,
        ));
    }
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
struct ArtistParams {
    id: Option<String>,
    name: Option<String>,
}

async fn music_artist(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<ArtistParams>,
) -> Result<Json<rytm_core::ArtistPage>, BackendError> {
    Ok(Json(
        state.backend.music_artist(params.id, params.name).await?,
    ))
}

async fn music_artist_releases(
    State(state): State<Arc<ServerState>>,
    Query(more): Query<rytm_core::CatalogMore>,
) -> Result<Json<Value>, BackendError> {
    let items = state.backend.music_artist_releases(more).await?;
    Ok(Json(json!({ "items": items })))
}

async fn music_album(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<rytm_core::AlbumPage>, BackendError> {
    Ok(Json(state.backend.music_album(id).await?))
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
    Ok(Json(state.backend.palette_for_url(id, params.url).await?))
}

#[derive(Debug, Deserialize)]
struct DiscoverParams {
    mode: Option<String>,
    mood: Option<String>,
    new_artists_only: Option<bool>,
    reroll: Option<u64>,
}

async fn music_discover(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<DiscoverParams>,
) -> Result<Json<rytm_core::DiscoveryFeed>, BackendError> {
    let mode = params
        .mode
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "radar".to_string());
    let mood = params.mood.filter(|s| !s.trim().is_empty());
    let new_artists_only = params.new_artists_only.unwrap_or(false);
    let reroll = params.reroll.unwrap_or(0);
    Ok(Json(
        state
            .backend
            .music_discover(mode, mood, new_artists_only, reroll)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct MixesParams {
    mood: Option<String>,
    country: Option<String>,
}

async fn music_mixes(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<MixesParams>,
) -> Result<Json<Value>, BackendError> {
    let mood = params.mood.filter(|s| !s.trim().is_empty());
    let country = params
        .country
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "US".to_string());
    let mixes = state.backend.music_mixes(mood, country).await?;
    Ok(Json(json!({ "mixes": mixes })))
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
struct YoutubeHomeParams {
    hide_shorts: Option<bool>,
    continuation: Option<String>,
}

async fn youtube_home(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<YoutubeHomeParams>,
) -> Result<Json<rytm_core::YouTubeHomeData>, BackendError> {
    require_youtube_axis(&state).await?;
    let hide_shorts = match params.hide_shorts {
        Some(value) => value,
        None => state.backend.get_config().await?.hide_shorts,
    };
    let mut home = match params
        .continuation
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        // A non-empty `continuation` token pages the next home items.
        Some(token) => {
            state
                .backend
                .youtube_home_continuation(token.to_string(), hide_shorts)
                .await?
        }
        None => state.backend.youtube_home(hide_shorts).await?,
    };
    if hide_shorts {
        for section in &mut home.sections {
            let items = std::mem::take(&mut section.items);
            section.items = rytm_core::filter_shorts(items, true);
        }
        home.sections.retain(|section| !section.items.is_empty());
    }
    Ok(Json(home))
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
    let hide_shorts = match params.hide_shorts {
        Some(value) => value,
        None => state.backend.get_config().await?.hide_shorts,
    };
    let items = rytm_core::filter_shorts(
        state
            .backend
            .youtube_search(query.clone(), hide_shorts)
            .await?,
        hide_shorts,
    );
    Ok(Json(json!({ "query": query, "items": items })))
}

async fn youtube_video(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<rytm_core::VideoDetails>, BackendError> {
    require_youtube_axis(&state).await?;
    let cfg = state.backend.get_config().await?;
    let mut details = state.backend.youtube_video(id).await?;
    details.related = rytm_core::filter_shorts(details.related, cfg.hide_shorts);
    Ok(Json(details))
}

async fn youtube_streams(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<rytm_core::VideoStreamCatalog>, BackendError> {
    require_youtube_axis(&state).await?;
    Ok(Json(state.backend.youtube_streams(id).await?))
}

#[derive(Debug, Deserialize)]
struct CaptionsParams {
    lang: Option<String>,
}

async fn youtube_captions(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<CaptionsParams>,
) -> Result<Response, BackendError> {
    require_youtube_axis(&state).await?;
    let vtt = state.backend.youtube_captions(id, params.lang).await?;
    let mut response = (StatusCode::OK, Body::from(vtt)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/vtt; charset=utf-8"),
    );
    Ok(response)
}

async fn youtube_talk_translate_status(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let status = state.backend.youtube_talk_translate_status().await?;
    Ok(Json(
        serde_json::to_value(status).map_err(|e| BackendError::internal(e.to_string()))?,
    ))
}

async fn youtube_talk_translate_start(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let status = state.backend.youtube_talk_translate_start().await?;
    Ok(Json(
        serde_json::to_value(status).map_err(|e| BackendError::internal(e.to_string()))?,
    ))
}

async fn youtube_talk_translate_stop(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let status = state.backend.youtube_talk_translate_stop().await?;
    Ok(Json(
        serde_json::to_value(status).map_err(|e| BackendError::internal(e.to_string()))?,
    ))
}

async fn youtube_talk_translate(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<TalkTranslateRequest>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    if req.text.trim().is_empty() {
        return Err(BackendError::bad_request("text must not be empty"));
    }
    let res = state.backend.youtube_talk_translate(req).await?;
    Ok(Json(
        serde_json::to_value(res).map_err(|e| BackendError::internal(e.to_string()))?,
    ))
}

#[derive(Debug, Deserialize)]
struct CommentsParams {
    limit: Option<usize>,
}

async fn youtube_comments(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<CommentsParams>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    let comments = state.backend.youtube_comments(id, limit).await?;
    Ok(Json(json!({ "comments": comments })))
}

#[derive(Debug, Deserialize)]
struct ChannelVideosParams {
    hide_shorts: Option<bool>,
}

async fn youtube_channel_videos(
    State(state): State<Arc<ServerState>>,
    Path(channel_id): Path<String>,
    Query(params): Query<ChannelVideosParams>,
) -> Result<Json<rytm_core::ChannelVideosPage>, BackendError> {
    require_youtube_axis(&state).await?;
    let hide_shorts = match params.hide_shorts {
        Some(value) => value,
        None => state.backend.get_config().await?.hide_shorts,
    };
    let mut page = state
        .backend
        .youtube_channel_videos(channel_id, hide_shorts)
        .await?;
    page.items = rytm_core::filter_shorts(page.items, hide_shorts);
    Ok(Json(page))
}

async fn youtube_list_progress(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let items = state.backend.youtube_list_progress().await?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct SaveProgressBody {
    video_id: String,
    position_ms: u64,
    duration_ms: u64,
}

async fn youtube_save_progress(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<SaveProgressBody>,
) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let item = state
        .backend
        .youtube_save_progress(body.video_id, body.position_ms, body.duration_ms)
        .await?;
    Ok(Json(json!({ "ok": true, "item": item })))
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

async fn youtube_feed(State(state): State<Arc<ServerState>>) -> Result<Json<Value>, BackendError> {
    require_youtube_axis(&state).await?;
    let cfg = state.backend.get_config().await?;
    let items = rytm_core::filter_shorts(state.backend.youtube_feed().await?, cfg.hide_shorts);
    Ok(Json(json!({ "items": items })))
}

// ---------------------------------------------------------------------------------------
// Audio devices & output
// ---------------------------------------------------------------------------------------

async fn audio_devices(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<AudioOutputState>, BackendError> {
    Ok(Json(state.backend.audio_devices().await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct AudioOutputBody {
    device_id: Option<String>,
    #[serde(default)]
    exclusive: bool,
}

async fn retry_audio_output(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<AudioOutputState>, BackendError> {
    Ok(Json(state.backend.retry_audio_output().await?))
}

async fn set_audio_output(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AudioOutputBody>,
) -> Result<Json<AudioOutputState>, BackendError> {
    Ok(Json(
        state
            .backend
            .set_audio_output(body.device_id, body.exclusive)
            .await?,
    ))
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

#[derive(Deserialize)]
struct PlayerStateParams {
    view: Option<String>,
}

async fn player_state(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<PlayerStateParams>,
) -> Result<Response, BackendError> {
    if params.view.as_deref() == Some("copilot") {
        return Ok(Json(state.backend.copilot_snapshot().await?).into_response());
    }
    Ok(Json(state.backend.snapshot().await?).into_response())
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct PrefetchBody {
    id: String,
    #[serde(default)]
    is_video: bool,
}

async fn player_prefetch(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PrefetchBody>,
) -> Result<Json<Value>, BackendError> {
    state
        .backend
        .prefetch_media(body.id.clone(), body.is_video)
        .await?;
    // `prime_video_prefix` (Hikari-5) is live on `ServerState`: fire-and-forget the
    // video primer so the next stream request for this id starts from RAM. Failures
    // are silently swallowed by the primer itself.
    if body.is_video {
        let primer_state = state.clone();
        let primer_id = body.id.clone();
        tokio::spawn(async move {
            primer_state
                .prime_video_prefix(&primer_id, None, None)
                .await;
        });
    }
    Ok(Json(json!({
        "ok": true,
        "id": body.id,
        "is_video": body.is_video,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct VideoEndedBody {
    media_id: String,
    #[serde(default)]
    sync_epoch: u64,
}

async fn player_video_ended(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<VideoEndedBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(
        state
            .backend
            .video_ended(body.media_id, body.sync_epoch)
            .await?,
    ))
}

async fn player_sleep_timer(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::SleepTimerStatus>, BackendError> {
    Ok(Json(state.backend.sleep_timer_status().await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct SleepTimerBody {
    mode: String,
    minutes: Option<u32>,
}

async fn player_set_sleep_timer(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<SleepTimerBody>,
) -> Result<Json<rytm_core::SleepTimerStatus>, BackendError> {
    Ok(Json(
        state
            .backend
            .set_sleep_timer(body.mode, body.minutes)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct PlayFileBody {
    path: String,
}

async fn player_play_file(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PlayFileBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.play_local_file(body.path).await?))
}

async fn player_sync_position(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<crate::SyncPositionRequest>,
) -> Result<Json<Value>, BackendError> {
    state.backend.sync_position(request).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
struct PlayNextBody {
    track: rytm_core::Track,
}

async fn player_play_next(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PlayNextBody>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.play_next(body.track).await?))
}

async fn player_radio(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<PlayNextBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    Ok(Json(state.backend.start_radio(body.track).await?))
}

#[derive(Debug, Deserialize)]
struct AutoplayBody {
    on: bool,
}

async fn player_autoplay(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AutoplayBody>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.set_autoplay(body.on).await?))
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
    revision: Option<u64>,
}

async fn player_reorder(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<ReorderBody>,
) -> Result<Json<QueueState>, BackendError> {
    let queue = match body.revision {
        Some(_) => {
            state
                .backend
                .reorder_queue_at(body.from_index, body.to_index, body.revision)
                .await?
        }
        None => {
            state
                .backend
                .reorder_queue(body.from_index, body.to_index)
                .await?
        }
    };
    Ok(Json(queue))
}

#[derive(Deserialize)]
struct RemoveQuery {
    revision: Option<u64>,
}

async fn player_dequeue(
    State(state): State<Arc<ServerState>>,
    Path(index): Path<usize>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<QueueState>, BackendError> {
    let queue = match params.revision {
        Some(revision) => {
            state
                .backend
                .remove_queue_item_at(index, Some(revision))
                .await?
        }
        None => state.backend.remove_queue_item(index).await?,
    };
    Ok(Json(queue))
}

#[derive(Deserialize)]
struct UndoRemoval {
    revision: u64,
}

async fn player_undo_removal(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<UndoRemoval>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.undo_queue_removal(body.revision).await?))
}

#[derive(Debug, Deserialize)]
struct QueueJumpBody {
    index: usize,
    revision: Option<u64>,
}

async fn player_queue_jump(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<QueueJumpBody>,
) -> Result<Json<PlaybackSnapshot>, BackendError> {
    let snapshot = match body.revision {
        Some(_) => {
            state
                .backend
                .play_queue_index_at(body.index, body.revision)
                .await?
        }
        None => state.backend.play_queue_index(body.index).await?,
    };
    Ok(Json(snapshot))
}

/// `DELETE /api/player/queue` — clears every queued item and `current_index`.
async fn player_clear_queue(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<QueueState>, BackendError> {
    Ok(Json(state.backend.clear_queue().await?))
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

async fn library_liked(State(state): State<Arc<ServerState>>) -> Result<Json<Value>, BackendError> {
    let tracks = state.backend.list_liked().await?;
    Ok(Json(json!({ "tracks": tracks })))
}

#[derive(Debug, Deserialize)]
struct LikeBody {
    track: rytm_core::Track,
    /// What the client wants. Without it, the like switches to what it is not now.
    liked: Option<bool>,
}

async fn library_like(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<LikeBody>,
) -> Result<Json<Value>, BackendError> {
    let liked = match body.liked {
        Some(liked) => {
            state.backend.set_liked(body.track, liked).await?;
            liked
        }
        None => state.backend.toggle_like(body.track).await?,
    };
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

#[derive(Debug, Deserialize)]
struct AddTrackBody {
    track: rytm_core::Track,
}

async fn library_add_track(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<AddTrackBody>,
) -> Result<Json<rytm_core::Playlist>, BackendError> {
    Ok(Json(
        state.backend.add_playlist_track(id, body.track).await?,
    ))
}

#[derive(Debug, Deserialize)]
struct RemoveTrackParams {
    place: Option<usize>,
    updated_at: Option<String>,
}

/// `DELETE /api/library/playlists/:id/tracks/:track_id?place=..&updated_at=..` — removes one
/// track and returns the updated playlist.
async fn library_remove_track(
    State(state): State<Arc<ServerState>>,
    Path((id, track_id)): Path<(String, String)>,
    Query(params): Query<RemoveTrackParams>,
) -> Result<Json<rytm_core::Playlist>, BackendError> {
    let place = match (params.place, params.updated_at) {
        (Some(index), Some(updated_at)) => Some(rytm_core::PlaylistPlace { index, updated_at }),
        (None, None) => None,
        _ => {
            return Err(BackendError::bad_request(
                "place and updated_at belong together",
            ));
        }
    };
    let removed = state.backend.remove_playlist_track(id, track_id, place);
    Ok(Json(removed.await?))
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
        if safe_id.is_empty() {
            "export"
        } else {
            &safe_id
        },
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
    refresh: Option<bool>,
    title: Option<String>,
    artist: Option<String>,
    duration_ms: Option<u64>,
}

async fn lyrics(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<LyricsParams>,
) -> Result<Json<rytm_core::LyricsBundle>, BackendError> {
    let backend = &state.backend;
    let bundle = if params.refresh.unwrap_or_default() {
        backend
            .refresh_lyrics(id, params.title, params.artist, params.duration_ms)
            .await?
    } else {
        backend
            .lyrics(id, params.title, params.artist, params.duration_ms)
            .await?
    };
    Ok(Json(bundle))
}

#[derive(Deserialize)]
struct InstrumentalBody {
    instrumental: bool,
}

async fn set_lyrics_instrumental(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<InstrumentalBody>,
) -> Result<Json<rytm_core::LyricsBundle>, BackendError> {
    Ok(Json(
        state
            .backend
            .set_lyrics_instrumental(id, body.instrumental)
            .await?,
    ))
}

#[derive(Deserialize)]
struct ChordChartParams {
    transcribe: Option<bool>,
}

async fn get_track_chord_chart(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(params): Query<ChordChartParams>,
) -> Result<Response, BackendError> {
    if !rytm_core::is_valid_waveform_track_id(&id) {
        return Err(BackendError::bad_request("invalid track id"));
    }
    let chart = state
        .backend
        .track_chord_chart(id, params.transcribe.unwrap_or_default())
        .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(chart)).into_response())
}

async fn open_log_folder(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    state.backend.open_log_folder().await?;
    Ok(Json(json!({ "ok": true })))
}

async fn hardware_diagnosis(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<HardwareDiagnosis>, BackendError> {
    Ok(Json(state.backend.hardware_diagnosis().await?))
}

async fn apply_hardware_setup(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ApplyHardwareSetupRequest>,
) -> Result<Json<AppConfig>, BackendError> {
    Ok(Json(state.backend.apply_hardware_setup(req).await?))
}

async fn sheetsage_status(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::SheetSageStatus>, BackendError> {
    Ok(Json(state.backend.sheetsage_status().await?))
}

async fn sheetsage_start(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::SheetSageStatus>, BackendError> {
    Ok(Json(state.backend.sheetsage_start().await?))
}

async fn sheetsage_stop(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<rytm_core::SheetSageStatus>, BackendError> {
    Ok(Json(state.backend.sheetsage_stop().await?))
}

async fn lyrics_offset(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, BackendError> {
    let offset_ms = state.backend.get_lyrics_offset(id).await?;
    Ok(Json(json!({ "offset_ms": offset_ms })))
}

#[derive(Debug, Deserialize)]
struct LyricsOffsetBody {
    offset_ms: i64,
}

async fn set_lyrics_offset(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<LyricsOffsetBody>,
) -> Result<Json<Value>, BackendError> {
    state.backend.set_lyrics_offset(id, body.offset_ms).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_track_waveform(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Response, BackendError> {
    if !rytm_core::is_valid_waveform_track_id(&id) {
        return Err(BackendError::bad_request("invalid track id"));
    }
    let mut update = state.backend.track_waveform(id).await?;
    if let Some(ref mut payload) = update {
        payload.sanitize_for_wire();
    }
    let mut response = (StatusCode::OK, Json(update)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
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
// Cloud playlists
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct CreateCloudPlaylistBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    privacy: Option<String>,
    #[serde(default)]
    video_ids: Option<Vec<String>>,
}

async fn library_create_cloud_playlist(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<CreateCloudPlaylistBody>,
) -> Result<Json<Value>, BackendError> {
    let title = body.title.trim().to_string();
    if title.is_empty() {
        return Err(BackendError::bad_request("title must not be empty"));
    }
    let description = body.description.unwrap_or_default();
    let privacy = body
        .privacy
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "PRIVATE".to_string());
    let video_ids = body.video_ids.unwrap_or_default();
    Ok(Json(
        state
            .backend
            .create_cloud_playlist(title, description, privacy, video_ids)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct AddCloudPlaylistTracksBody {
    video_ids: Vec<String>,
}

async fn library_add_cloud_playlist_tracks(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(body): Json<AddCloudPlaylistTracksBody>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(
        state
            .backend
            .add_cloud_playlist_tracks(id, body.video_ids)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct RemoveCloudTrackParams {
    set_video_id: Option<String>,
}

async fn library_remove_cloud_playlist_track(
    State(state): State<Arc<ServerState>>,
    Path((id, video_id)): Path<(String, String)>,
    Query(params): Query<RemoveCloudTrackParams>,
) -> Result<Json<Value>, BackendError> {
    let set_video_id = params.set_video_id.filter(|s| !s.trim().is_empty());
    state
        .backend
        .remove_cloud_playlist_track(id, video_id, set_video_id)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------------------
// AI assistant & credentials
// ---------------------------------------------------------------------------------------

async fn ai_get_config(State(state): State<Arc<ServerState>>) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ai_get_config().await?))
}

async fn ai_update_config(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ai_update_config(body).await?))
}

async fn ai_save_credentials(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ai_save_credentials(body).await?))
}

#[derive(Debug, Deserialize)]
struct AiCredentialsParams {
    provider: Option<String>,
}

async fn ai_clear_credentials(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<AiCredentialsParams>,
) -> Result<Json<Value>, BackendError> {
    let provider = params.provider.filter(|p| !p.trim().is_empty());
    Ok(Json(state.backend.ai_clear_credentials(provider).await?))
}

async fn ai_start_oauth(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ai_start_oauth(body).await?))
}

#[derive(Debug, Deserialize)]
struct AiRunBody {
    prompt: String,
    run_id: Option<String>,
    provider: Option<String>,
}

#[derive(Deserialize)]
struct SampleParams {
    locale: Option<String>,
}

async fn ai_samples(
    State(state): State<Arc<ServerState>>,
    Query(params): Query<SampleParams>,
) -> Result<Json<Vec<LocalizedSample>>, BackendError> {
    let locale = match params.locale.as_deref().and_then(Locale::from_code) {
        Some(locale) => locale,
        None => Locale::resolve(&state.backend.get_config().await?.locale),
    };
    Ok(Json(SAMPLES.iter().map(|s| s.localized(locale)).collect()))
}

async fn ai_action(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<ActionRequest>,
) -> Result<Json<ActionReply>, BackendError> {
    Ok(Json(state.backend.ai_action(request).await?))
}

async fn ai_eq(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<EqRequest>,
) -> Result<Json<EqReceipt>, BackendError> {
    Ok(Json(state.backend.ai_eq(request).await?))
}

async fn ai_run(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AiRunBody>,
) -> Result<Json<Value>, BackendError> {
    if body.prompt.trim().is_empty() {
        return Err(BackendError::bad_request("prompt must not be empty"));
    }
    Ok(Json(
        state
            .backend
            .ai_run(body.prompt, body.run_id, body.provider)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct AiCancelBody {
    run_id: Option<String>,
}

async fn ai_cancel(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<AiCancelBody>,
) -> Result<Json<Value>, BackendError> {
    let cancelled = state.backend.ai_cancel(body.run_id).await?;
    Ok(Json(json!({ "ok": true, "cancelled": cancelled })))
}

async fn ai_test_connection(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ai_test_connection().await?))
}

#[derive(Debug, Deserialize)]
struct OllamaModelsQuery {
    base_url: Option<String>,
}

async fn ai_list_ollama_models(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<OllamaModelsQuery>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(
        state.backend.ai_list_ollama_models(query.base_url).await?,
    ))
}

async fn ai_propose_playlist(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ProposePlaylistRequest>,
) -> Result<Json<Value>, BackendError> {
    if req.name.trim().is_empty() {
        return Err(BackendError::bad_request("name must not be empty"));
    }
    let proposal = state.backend.ai_propose_playlist(req).await?;
    Ok(Json(serde_json::to_value(proposal).map_err(|e| {
        BackendError::internal(e.to_string())
    })?))
}

async fn ai_approve_playlist(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ApprovePlaylistProposalRequest>,
) -> Result<Json<Value>, BackendError> {
    if req.name.trim().is_empty() {
        return Err(BackendError::bad_request("name must not be empty"));
    }
    if req.tracks.is_empty() {
        return Err(BackendError::bad_request("tracks must not be empty"));
    }
    let res = state.backend.ai_approve_playlist(req).await?;
    Ok(Json(
        serde_json::to_value(res).map_err(|e| BackendError::internal(e.to_string()))?,
    ))
}

// ---------------------------------------------------------------------------------------
// UI command bridge & MCP
// ---------------------------------------------------------------------------------------

async fn ui_execute_command(
    State(state): State<Arc<ServerState>>,
    Json(action): Json<Value>,
) -> Result<Json<Value>, BackendError> {
    Ok(Json(state.backend.ui_execute_command(action).await?))
}

async fn ui_submit_command_result(
    State(state): State<Arc<ServerState>>,
    Json(result): Json<Value>,
) -> Result<Json<Value>, BackendError> {
    state.backend.ui_submit_command_result(result).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn mcp_handle_rpc(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<Value>,
) -> Result<Response, BackendError> {
    match state.backend.mcp_handle_rpc(req).await? {
        Some(val) => Ok((StatusCode::OK, Json(val)).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

// ---------------------------------------------------------------------------------------
// Static UI assets (unauthenticated)
// ---------------------------------------------------------------------------------------

/// `GET /` — serves the `index.html` UI shell.
pub async fn index(State(state): State<Arc<ServerState>>) -> Response {
    serve_asset(&state, "index.html")
}

/// `GET /{path}` — serves `js/*`, `styles/*`, `assets/*` and any other static asset.
pub async fn static_asset(
    State(state): State<Arc<ServerState>>,
    Path(path): Path<String>,
) -> Response {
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
// Route tests (wallpaper / axis / queue clear / playlist track removal / home paging)
// ---------------------------------------------------------------------------------------

#[cfg(test)]
mod route_tests {
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{MockBackend, ServerState, build_router};

    const TOKEN: &str = "routes-test-token";

    fn app() -> axum::Router {
        build_router(Arc::new(ServerState::new(
            Arc::new(MockBackend::new(
                std::env::temp_dir().join("rytm-routes-tests"),
            )),
            TOKEN,
        )))
    }

    fn req(method: &str, uri: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-rytm-token", TOKEN)
            .body(Body::empty())
            .unwrap()
    }

    fn raw_req(method: &str, uri: &str, content_type: &str, payload: Vec<u8>) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-rytm-token", TOKEN)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(payload))
            .unwrap()
    }

    fn json_req(method: &str, uri: &str, value: &Value) -> Request<Body> {
        raw_req(
            method,
            uri,
            "application/json",
            value.to_string().into_bytes(),
        )
    }

    async fn call(
        app: &axum::Router,
        request: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, axum::body::Bytes) {
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("service responds");
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 64 * 1024 * 1024).await.expect("body reads");
        (parts.status, parts.headers, bytes)
    }

    fn json_of(bytes: &axum::body::Bytes) -> Value {
        serde_json::from_slice(bytes).expect("json body")
    }

    fn track_json(id: &str) -> Value {
        json!({
            "id": id,
            "title": format!("Track {id}"),
            "artist": "Route Tester",
            "artist_id": null,
            "album": null,
            "album_id": null,
            "duration_ms": 120_000u64,
            "thumbnail_url": "",
            "is_explicit": false,
            "is_liked": false,
            "is_cached": false,
            "source": "youtube_music",
        })
    }

    #[tokio::test]
    async fn wallpaper_post_get_delete_roundtrip() {
        let app = app();

        // Raw image/* upload stores the bytes and reports the source.
        let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];
        let (status, _, bytes) = call(
            &app,
            raw_req(
                "POST",
                "/api/theme/wallpaper",
                "image/png",
                png_bytes.clone(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["ok"], true);
        assert_eq!(body["wallpaper_source"], "memory");

        // GET returns the exact bytes with the stored MIME and no-store.
        let (status, headers, bytes) = call(&app, req("GET", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, png_bytes);
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");

        let path =
            std::env::temp_dir().join(format!("rytm-wallpaper-{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"jpeg-bytes").expect("temp wallpaper file writes");
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/theme/wallpaper",
                &json!({ "path": path.to_string_lossy() }),
            ),
        )
        .await;
        let _ = std::fs::remove_file(&path);
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            json_of(&bytes)["error"],
            "bad request: local path wallpaper import is disabled; upload raw image bytes"
        );

        let (status, headers, bytes) = call(&app, req("GET", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, png_bytes);
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");

        let (status, _, _) = call(
            &app,
            raw_req(
                "POST",
                "/api/theme/wallpaper",
                "application/octet-stream",
                b"image bytes".to_vec(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, bytes) = call(&app, req("GET", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(&bytes[..], b"image bytes");

        // Unsupported content types are rejected.
        let (status, _, bytes) = call(
            &app,
            raw_req(
                "POST",
                "/api/theme/wallpaper",
                "text/plain",
                b"nope".to_vec(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            json_of(&bytes)["error"]
                .as_str()
                .unwrap()
                .contains("unsupported wallpaper content-type")
        );

        // Empty raw uploads are rejected.
        let (status, _, _) = call(
            &app,
            raw_req("POST", "/api/theme/wallpaper", "image/png", Vec::new()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // DELETE clears the wallpaper; GET then 404s; DELETE stays idempotent.
        let (status, _, bytes) = call(&app, req("DELETE", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);
        let (status, _, _) = call(&app, req("GET", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = call(&app, req("DELETE", "/api/theme/wallpaper")).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn wallpaper_15mib_uploads_pass_but_larger_rejected() {
        let app = app();

        // Exactly 15 MiB is accepted (the task's hard requirement).
        let max_bytes: Vec<u8> = vec![0u8; 15 * 1024 * 1024];
        let (status, _, bytes) = call(
            &app,
            raw_req("POST", "/api/theme/wallpaper", "image/webp", max_bytes),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);

        // One byte over the ceiling is rejected with a clear error.
        let oversized: Vec<u8> = vec![0u8; 15 * 1024 * 1024 + 1];
        let (status, _, bytes) = call(
            &app,
            raw_req("POST", "/api/theme/wallpaper", "image/webp", oversized),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            json_of(&bytes)["error"]
                .as_str()
                .unwrap()
                .contains("wallpaper too large")
        );
    }

    #[tokio::test]
    async fn axis_route_switches_snapshot_axis() {
        let app = app();

        let (status, _, bytes) = call(
            &app,
            json_req("POST", "/api/axis", &json!({ "axis": "youtube" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["axis"], "youtube");

        // The switch is reflected in the live player state.
        let (status, _, bytes) = call(&app, req("GET", "/api/player/state")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["axis"], "youtube");

        let (status, _, bytes) = call(
            &app,
            json_req("POST", "/api/axis", &json!({ "axis": "music" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["axis"], "music");

        // Unknown axis values are rejected by the JSON extractor (422).
        let (status, _, _) = call(
            &app,
            json_req("POST", "/api/axis", &json!({ "axis": "bogus" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn player_routes_accept_play_next_and_sync_position() {
        let app = app();
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/queue/play-next",
                &json!({ "track": track_json("t1") }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["items"][0]["id"], "t1");
        assert!(json_of(&bytes)["current_index"].is_null());

        let (status, _, _) = call(
            &app,
            json_req(
                "POST",
                "/api/player/play",
                &json!({ "track": track_json("t1") }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for id in ["t2", "t3"] {
            let (status, _, bytes) = call(
                &app,
                json_req(
                    "POST",
                    "/api/queue/play-next",
                    &json!({ "track": track_json(id) }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(json_of(&bytes)["current_index"], 0);
            assert_eq!(json_of(&bytes)["items"][1]["id"], id);
        }

        let (status, _, _) = call(
            &app,
            json_req(
                "POST",
                "/api/player/sync-position",
                &json!({ "is_playing": false }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _, bytes) = call(
            &app, json_req("POST", "/api/player/sync-position", &json!({
                "position_ms": 8_000, "duration_ms": 10_000, "buffered_ms": 11_000, "is_playing": false,
            })),
        ).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes), json!({ "ok": true }));
        let (_, _, bytes) = call(&app, req("GET", "/api/player/state")).await;
        let snap = json_of(&bytes);
        assert_eq!(snap["current_track"]["id"], "t1");
        assert_eq!(snap["position_ms"], 8_000);
        assert_eq!(snap["buffered_ms"], 10_000);
        assert_eq!(snap["status"]["state"], "paused");

        let (status, _, _) = call(&app, req("DELETE", "/api/player/queue")).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, _) = call(
            &app,
            json_req(
                "POST",
                "/api/player/sync-position",
                &json!({ "position_ms": 9_000 }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, _, bytes) = call(&app, req("GET", "/api/player/state")).await;
        let snap = json_of(&bytes);
        assert!(snap["current_track"].is_null());
        assert_eq!(snap["position_ms"], 0);
        assert_eq!(snap["duration_ms"], 0);
        assert_eq!(snap["buffered_ms"], 0);
    }

    #[tokio::test]
    async fn copilot_samples_are_localized_and_action_bodies_are_strict() {
        let app = app();
        for (locale, expected) in [("ja", "この曲"), ("en", "track")] {
            let (status, _, bytes) = call(
                &app,
                req("GET", &format!("/api/ai/samples?locale={locale}")),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let list = json_of(&bytes);
            let entries = list.as_array().unwrap();
            assert_eq!(entries.len(), rytm_core::copilot::SAMPLES.len());
            let eq = entries
                .iter()
                .find(|row| row["id"] == "eq_balance")
                .unwrap();
            assert!(eq["title"].as_str().unwrap().contains(expected));
            assert!(eq.get("prompt").is_none());
            assert!(
                entries
                    .iter()
                    .any(|row| row["id"] == "official_mv" && row["prompt"].is_string())
            );
        }
        for (path, body) in [
            ("/api/ai/action", json!({"prompt":"sleep_25"})),
            (
                "/api/ai/action",
                json!({"action":"eq_vocal","bands_db":[9]}),
            ),
            ("/api/ai/eq", json!({"operation":"save"})),
            ("/api/ai/eq", json!({"id":"x","operation":"force"})),
        ] {
            let (status, _, _) = call(&app, json_req("POST", path, &body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
    }

    #[tokio::test]
    async fn ai_run_and_cancel_routes_forward_the_request_options() {
        let app = app();
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/run",
                &json!({
                    "prompt": "What is playing?", "run_id": "ui-request-1", "provider": "ollama",
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result = json_of(&bytes);
        assert_eq!(result["provider"], "ollama");
        let steps = result["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 2);
        assert!(steps.iter().all(|step| step["run_id"] == "ui-request-1"));
        assert_eq!(steps.last().unwrap()["kind"], "final");

        for body in [json!({ "run_id": "missing" }), json!({})] {
            let (status, _, bytes) = call(&app, json_req("POST", "/api/ai/cancel", &body)).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(json_of(&bytes), json!({ "ok": true, "cancelled": false }));
        }
    }

    #[tokio::test]
    async fn settings_left_out_of_an_update_keep_their_saved_value() {
        let app = app();
        let update = |changes: Value| json_req("PUT", "/api/settings", &changes);
        // Also inside a section: one switch of the equalizer leaves its bands alone.
        let bands = [4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -2.0];
        let mine = json!({ "eq": { "preset": "Mine", "bands_db": bands } });
        assert_eq!(call(&app, update(mine)).await.0, StatusCode::OK);
        let off = json!({ "eq": { "enabled": false } });
        let (_, _, bytes) = call(&app, update(off)).await;
        let eq = &json_of(&bytes)["eq"];
        assert_eq!(eq["enabled"], false);
        assert_eq!(eq["preset"], "Mine");
        assert_eq!(eq["bands_db"], json!(bands));

        let changes = json!({ "locale": "ja", "cache_max_mb": 512 });
        let (status, _, _) = call(&app, update(changes)).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, bytes) = call(&app, update(json!({ "theme": "oled-ink" }))).await;
        assert_eq!(status, StatusCode::OK);
        let saved = json_of(&bytes);
        assert_eq!(saved["locale"], "ja");
        assert_eq!(saved["cache_max_mb"], 512);
        assert_eq!(saved["theme"], "oled-ink");

        let (status, _, _) = call(&app, update(json!({ "cache_max_mb": "lots" }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn radio_and_autoplay_routes_keep_the_two_parts_of_the_queue_apart() {
        let app = app();
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/player/queue",
                &json!({
                    "tracks": [track_json("a"), track_json("b"), track_json("c")],
                    "play_now": true,
                    "start_index": 1,
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["current_index"], 1);

        let radio = json_req(
            "POST",
            "/api/player/radio",
            &json!({ "track": track_json("x") }),
        );
        let (status, _, bytes) = call(&app, radio).await;
        assert_eq!(status, StatusCode::OK);
        let snapshot = json_of(&bytes);
        assert_eq!(snapshot["current_track"]["id"], "x");
        assert_eq!(snapshot["queue"]["radio_from"], 1);
        assert!(snapshot["queue"]["items"].as_array().unwrap().len() > 1);

        let off = json_req("PUT", "/api/player/autoplay", &json!({ "on": false }));
        let (status, _, bytes) = call(&app, off).await;
        assert_eq!(status, StatusCode::OK);
        let queue = json_of(&bytes);
        assert_eq!(queue["autoplay_radio"], false);
        assert_eq!(queue["items"].as_array().unwrap().len(), 1);
        assert_eq!(queue["radio_from"], Value::Null);
        let (_, _, bytes) = call(&app, req("GET", "/api/settings")).await;
        assert_eq!(json_of(&bytes)["autoplay_radio"], false);

        let (status, _, bytes) = call(&app, req("GET", "/api/music/home/personal")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["sections"][0]["items"][0]["id"], "b");
    }

    #[tokio::test]
    async fn clear_queue_route_empties_items_and_current_index() {
        let app = app();

        // Play a track (queue = [t1], current_index = Some(0)) and append another.
        let (status, _, _) = call(
            &app,
            json_req(
                "POST",
                "/api/player/play",
                &json!({ "track": track_json("t1") }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/player/queue",
                &json!({ "tracks": [track_json("t2")] }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["items"].as_array().unwrap().len(), 2);

        // DELETE /api/player/queue clears everything.
        let (status, _, bytes) = call(&app, req("DELETE", "/api/player/queue")).await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
        assert!(body["current_index"].is_null());

        // Clearing is idempotent.
        let (status, _, bytes) = call(&app, req("DELETE", "/api/player/queue")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(json_of(&bytes)["current_index"].is_null());
    }

    #[tokio::test]
    async fn a_like_can_be_asked_for_by_name() {
        let app = app();
        let like = |liked: Value| {
            let mut body = json!({ "track": track_json("t9") });
            if !liked.is_null() {
                body["liked"] = liked;
            }
            json_req("POST", "/api/library/liked", &body)
        };
        for (asked, now) in [
            (json!(true), true),
            (json!(true), true),
            (Value::Null, false),
            (json!(false), false),
        ] {
            let (status, _, bytes) = call(&app, like(asked.clone())).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(json_of(&bytes)["liked"], now, "asked for {asked}");
        }
    }

    #[tokio::test]
    async fn remove_playlist_track_route_removes_the_copy_at_its_place() {
        let app = app();
        let tracks = ["a", "b", "a"].map(track_json);
        let new = json!({ "name": "Copies", "tracks": tracks });
        let (_, _, bytes) = call(&app, json_req("POST", "/api/library/playlists", &new)).await;
        let shown = json_of(&bytes);
        let id = shown["id"].as_str().unwrap();
        let version = shown["updated_at"].as_str().unwrap().replace('+', "%2B");
        let remove = |query: String| {
            let path = format!("/api/library/playlists/{id}/tracks/a?{query}");
            call(&app, req("DELETE", &path))
        };
        for half in ["place=2".to_owned(), format!("updated_at={version}")] {
            let (status, _, _) = remove(half.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{half}");
        }
        let third = format!("place=2&updated_at={version}");
        let (status, _, bytes) = remove(third).await;
        assert_eq!(status, StatusCode::OK);
        let left = json_of(&bytes)["tracks"].as_array().unwrap().clone();
        assert_eq!(left.iter().map(|t| &t["id"]).collect::<Vec<_>>(), ["a", "b"]);
        // The first song is still where it was, but the list on screen is an older one.
        let first = format!("place=0&updated_at={version}");
        let (status, _, bytes) = remove(first).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let error = json_of(&bytes)["error"].to_string();
        assert!(error.contains("playlist_changed"), "{error}");
    }

    #[tokio::test]
    async fn remove_playlist_track_route_updates_playlist() {
        let app = app();

        // Create a playlist with two tracks.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/library/playlists",
                &json!({
                    "name": "Route Mix",
                    "tracks": [track_json("t1"), track_json("t2")],
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let playlist_id = json_of(&bytes)["id"].as_str().unwrap().to_string();

        // DELETE /api/library/playlists/{id}/tracks/t1 returns the updated playlist.
        let (status, _, bytes) = call(
            &app,
            req(
                "DELETE",
                &format!("/api/library/playlists/{playlist_id}/tracks/t1"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["id"], playlist_id);
        let tracks = body["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["id"], "t2");

        // Unknown track id -> 404. Unknown playlist -> 404.
        let (status, _, _) = call(
            &app,
            req(
                "DELETE",
                &format!("/api/library/playlists/{playlist_id}/tracks/t1"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = call(
            &app,
            req("DELETE", "/api/library/playlists/missing/tracks/t2"),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn youtube_home_continuation_param_pages_items() {
        let app = app();

        // A non-empty continuation token pages the next items.
        let (status, _, bytes) = call(
            &app,
            req("GET", "/api/youtube/home?continuation=tok-page-2"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        let sections = body["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0]["title"], "Continued for you");
        // hide_shorts defaults to true, so the continuation short is filtered out.
        let items = sections[0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert!(items[0]["id"].as_str().unwrap().contains("tok-page-2"));

        // An empty continuation token falls back to the regular home payload.
        let (status, _, bytes) = call(&app, req("GET", "/api/youtube/home?continuation=")).await;
        assert_eq!(status, StatusCode::OK);
        let sections = json_of(&bytes)["sections"].as_array().unwrap().to_vec();
        assert!(
            sections
                .iter()
                .any(|section| section["title"] == "Studio Sessions & 4K Live")
        );
    }

    #[tokio::test]
    async fn cloud_playlist_routes_create_add_remove() {
        let app = app();

        for path in ["/api/library/cloud-playlists", "/api/music/cloud/playlists"] {
            let (status, _, body) = call(&app, req("GET", path)).await;
            assert_eq!(status, StatusCode::OK);
            assert!(json_of(&body)["playlists"].is_array());
        }

        // Empty title is rejected with 400.
        let (status, _, _) = call(
            &app,
            json_req(
                "POST",
                "/api/library/cloud-playlists",
                &json!({ "title": "   " }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Minimal body uses sane defaults for description, privacy, and video_ids.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/library/cloud-playlists",
                &json!({ "title": "Night Cloud" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        let playlist_id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["title"], "Night Cloud");
        assert_eq!(body["privacy"], "PRIVATE");

        // Add tracks to the cloud playlist.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                &format!("/api/library/cloud-playlists/{playlist_id}/tracks"),
                &json!({ "video_ids": ["v1", "v2"] }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["ok"], true);
        assert_eq!(body["added"], 2);
        let set_video_id = body["items"][0]["set_video_id"]
            .as_str()
            .unwrap()
            .to_string();

        // Remove track with explicit ?set_video_id=...
        let (status, _, bytes) = call(
            &app,
            req(
                "DELETE",
                &format!(
                    "/api/library/cloud-playlists/{playlist_id}/tracks/v1?set_video_id={set_video_id}"
                ),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);

        // Remove remaining track without ?set_video_id.
        let (status, _, bytes) = call(
            &app,
            req(
                "DELETE",
                &format!("/api/library/cloud-playlists/{playlist_id}/tracks/v2"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);

        // Removing again returns 404.
        let (status, _, _) = call(
            &app,
            req(
                "DELETE",
                &format!("/api/library/cloud-playlists/{playlist_id}/tracks/v2"),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn ai_config_credentials_oauth_and_run_routes() {
        let app = app();

        let (status, _, bytes) = call(&app, req("GET", "/api/ai/config")).await;
        assert_eq!(status, StatusCode::OK);
        let cfg = json_of(&bytes);
        assert_eq!(cfg["has_credentials"], false);

        let (status, _, bytes) = call(
            &app,
            json_req(
                "PUT",
                "/api/ai/config",
                &json!({ "provider": "openrouter", "model": "anthropic/claude-sonnet-4" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let cfg = json_of(&bytes);
        assert_eq!(cfg["provider"], "openrouter");
        assert_eq!(cfg["model"], "anthropic/claude-sonnet-4");

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/credentials",
                &json!({ "provider": "openrouter", "api_key": "sk-test-123" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["has_credentials"], true);

        let (status, _, bytes) = call(
            &app,
            req("DELETE", "/api/ai/credentials?provider=openrouter"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["has_credentials"], false);

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/oauth/start",
                &json!({ "provider": "openai_oauth" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/run",
                &json!({ "prompt": "Play Neon Rainfall" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let run_res = json_of(&bytes);
        assert_eq!(run_res["ok"], true);
        assert!(run_res["reply"].as_str().unwrap().contains("Neon Rainfall"));

        // Unauthenticated requests to /api/ai/test and /api/ai/ollama/models are rejected.
        let unauth_test = Request::builder()
            .method("POST")
            .uri("/api/ai/test")
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = call(&app, unauth_test).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let unauth_ollama = Request::builder()
            .method("GET")
            .uri("/api/ai/ollama/models?base_url=http://127.0.0.1:11434/v1")
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = call(&app, unauth_ollama).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _, bytes) = call(&app, req("POST", "/api/ai/test")).await;
        assert_eq!(status, StatusCode::OK);
        let test_res = json_of(&bytes);
        assert_eq!(test_res["ok"], true);
        assert_eq!(test_res["provider"], "openai_oauth");

        let (status, _, bytes) = call(
            &app,
            req(
                "GET",
                "/api/ai/ollama/models?base_url=http%3A%2F%2F127.0.0.1%3A11434%2Fv1",
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let ollama_res = json_of(&bytes);
        assert_eq!(ollama_res["ok"], true);
        assert_eq!(ollama_res["reachable"], true);
        assert_eq!(ollama_res["base_url"], "http://127.0.0.1:11434/v1");
        assert!(
            ollama_res["models"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/propose-playlist",
                &json!({
                    "name": "Night Synth",
                    "target": "local",
                    "queries": ["Neon Rainfall", "missing"],
                    "rationale": "Late-night drive"
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let proposal = json_of(&bytes);
        assert_eq!(proposal["name"], "Night Synth");
        assert!(
            proposal["tracks"]
                .as_array()
                .is_some_and(|tracks| !tracks.is_empty())
        );
        assert_eq!(proposal["unresolved_queries"], json!(["missing"]));

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ai/approve-playlist",
                &json!({
                    "proposal_id": proposal["proposal_id"],
                    "name": proposal["name"],
                    "target": "local",
                    "tracks": proposal["tracks"],
                    "start_playback": true
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let approved = json_of(&bytes);
        assert_eq!(approved["ok"], true);
        assert_eq!(approved["playlist_name"], "Night Synth");
        assert_eq!(approved["started_playback"], true);
        assert!(approved["snapshot"]["queue"]["items"].as_array().is_some_and(|q| !q.is_empty()));
    }

    #[tokio::test]
    async fn ui_command_and_result_routes() {
        let app = app();

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ui/command",
                &json!({ "type": "navigate", "view": "home" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["ok"], true);
        let request_id = body["request_id"].as_str().unwrap().to_string();

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/ui/command-result",
                &json!({ "request_id": request_id, "ok": true, "result": {} }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["ok"], true);
    }

    #[tokio::test]
    async fn mcp_rpc_and_notification_routes() {
        let app = app();

        // Missing token is rejected even on /mcp.
        let unauth = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })
                    .to_string()
                    .into_bytes(),
            ))
            .unwrap();
        let (status, _, _) = call(&app, unauth).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // initialize returns JSON-RPC result.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/mcp",
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = json_of(&bytes);
        assert_eq!(body["jsonrpc"], "2.0");
        assert_eq!(body["id"], 1);
        assert!(body["result"]["protocolVersion"].is_string());

        // ping returns empty result object.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/mcp",
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["result"], json!({}));

        // tools/list returns non-empty tool list.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/mcp",
                &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !json_of(&bytes)["result"]["tools"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        // Notification (no id) returns 204 No Content with empty body.
        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/mcp",
                &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(bytes.is_empty());
    }

    #[tokio::test]
    async fn youtube_talk_translate_routes_work_and_require_auth() {
        let app = app();
        let unauth = Request::builder()
            .method("GET")
            .uri("/api/youtube/talk-translate/status")
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = call(&app, unauth).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _, bytes) = call(&app, req("GET", "/api/youtube/talk-translate/status")).await;
        assert_eq!(status, StatusCode::OK);
        let st = json_of(&bytes);
        assert_eq!(st["installed"], true);
        assert_eq!(st["credit"], "translated by PLaMo");

        let (status, _, bytes) = call(&app, req("POST", "/api/youtube/talk-translate/start")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["running"], true);

        let (status, _, bytes) = call(
            &app,
            json_req(
                "POST",
                "/api/youtube/talk-translate/translate",
                &json!({ "text": "Hello world!", "easy_japanese": true }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let tr = json_of(&bytes);
        assert_eq!(tr["ok"], true);
        assert_eq!(tr["credit"], "translated by PLaMo");
        assert!(tr["bubbles"].as_array().is_some_and(|b| !b.is_empty()));

        let (status, _, bytes) = call(&app, req("POST", "/api/youtube/talk-translate/stop")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_of(&bytes)["running"], false);
    }
}
