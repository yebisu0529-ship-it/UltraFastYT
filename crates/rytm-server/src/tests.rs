//! Integration tests for the whole HTTP surface, driven through `tower::ServiceExt::oneshot`
//! against the router built from a rich [`MockBackend`], plus two full-stack tests with a real
//! listener (`start_server`) and a stub upstream media server for the streaming proxy.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use rytm_core::{MediaSource, Track, WsEvent};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::backend::RytmBackend;
use crate::proxy::{parse_range, RangeParse};
use crate::{build_router, start_server, MockBackend, ServerState};

const TOKEN: &str = "test-token";

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

fn test_cache_dir(label: &str) -> PathBuf {
    std::env::temp_dir()
        .join("rytm-server-tests")
        .join(format!("{label}-{}", uuid::Uuid::new_v4()))
}

fn cleanup_dir(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

fn app_with(mock: Arc<MockBackend>) -> axum::Router {
    build_router(Arc::new(
        ServerState::new(mock, TOKEN).with_allow_loopback_upstream_for_tests(true),
    ))
}

fn app() -> axum::Router {
    app_with(Arc::new(MockBackend::new(test_cache_dir("default"))))
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().method("GET").uri(uri).body(Body::empty()).unwrap()
}

fn get_auth(uri: &str) -> Request<Body> {
    get_auth_range(uri, None)
}

fn get_auth_range(uri: &str, range: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("GET")
        .uri(uri)
        .header("x-rytm-token", TOKEN);
    if let Some(range) = range {
        builder = builder.header("range", range);
    }
    builder.body(Body::empty()).unwrap()
}

fn method_json(method: &str, uri: &str, value: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-rytm-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(value.to_string()))
        .unwrap()
}

fn post_json(uri: &str, value: &Value) -> Request<Body> {
    method_json("POST", uri, value)
}

fn put_json(uri: &str, value: &Value) -> Request<Body> {
    method_json("PUT", uri, value)
}

fn delete_auth(uri: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(uri)
        .header("x-rytm-token", TOKEN)
        .body(Body::empty())
        .unwrap()
}

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, axum::body::Bytes) {
    let response = app.clone().oneshot(req).await.expect("service responds");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body reads");
    (status, bytes)
}

async fn call_full(app: &axum::Router, req: Request<Body>) -> Response {
    app.clone().oneshot(req).await.expect("service responds")
}

fn json_body(bytes: &axum::body::Bytes) -> Value {
    serde_json::from_slice(bytes).expect("json body")
}

fn mk_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "Test Artist".to_string(),
        artist_id: None,
        artists: Vec::new(),
        album: None,
        album_id: None,
        duration_ms,
        thumbnail_url: String::new(),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTubeMusic,
        local_path: None,
    }
}

// ---------------------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn unauthorized_without_token_returns_exact_body() {
    let app = app();

    let (status, bytes) = call(&app, get("/api/health")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(&bytes[..], br#"{"error":"unauthorized"}"#);

    let (status, _) = call(&app, get("/ws")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, bytes) = call(&app, get("/api/youtube/search?q=x")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(&bytes[..], br#"{"error":"unauthorized"}"#);
}

#[tokio::test]
async fn health_200_with_header_token() {
    let app = app();
    let (status, bytes) = call(&app, get_auth("/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["ok"], true);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["ram_mb"].as_f64().unwrap() > 0.0);
    assert_eq!(body["rustyoutube_compiled"], true);
    assert_eq!(body["youtube_axis_enabled"], true);
    assert_eq!(body["axis"], "music");
    assert_eq!(body["audio_engine"], "rust-cpal-symphonia");
    assert_eq!(body["can_switch_audio_engine"], false);
}

#[tokio::test]
async fn update_routes_authenticate_and_handle_optional_json() {
    let app = app();
    let (status, _) = call(&app, get("/api/update/status")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, bytes) = call(&app, get_auth("/api/update/status")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_body(&bytes)["error"], "not found: not implemented");

    for (path, body) in [
        ("/api/update/check", json!({"include_prereleases": false})),
        (
            "/api/update/apply",
            json!({"version": "v0.1.1", "include_prereleases": true}),
        ),
    ] {
        let (status, bytes) = call(&app, post_json(path, &body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(json_body(&bytes)["error"], "not found: not implemented");

        let no_body = Request::builder()
            .method("POST")
            .uri(path)
            .header("x-rytm-token", TOKEN)
            .body(Body::empty())
            .unwrap();
        let (status, _) = call(&app, no_body).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = call(
            &app,
            post_json(path, &json!({"include_prereleases": "false"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn health_200_with_query_token() {
    let app = app();
    let (status, bytes) = call(&app, get("/api/health?token=test-token")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["ok"], true);
}

// ---------------------------------------------------------------------------------------
// Official YouTube Music login & cloud library
// ---------------------------------------------------------------------------------------

fn post_json_without_token(uri: &str, value: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(value.to_string()))
        .unwrap()
}

#[tokio::test]
async fn auth_and_cloud_routes_require_token() {
    let app = app();

    for uri in [
        "/api/auth/status",
        "/api/music/cloud/liked",
        "/api/music/cloud/playlists",
        "/api/music/cloud/history",
    ] {
        let (status, bytes) = call(&app, get(uri)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "GET {uri} without token");
        assert_eq!(&bytes[..], br#"{"error":"unauthorized"}"#);
    }

    for uri in ["/api/auth/sign-in", "/api/auth/sign-out"] {
        let (status, bytes) = call(&app, post_json_without_token(uri, &json!({}))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "POST {uri} without token");
        assert_eq!(&bytes[..], br#"{"error":"unauthorized"}"#);
    }
}

#[tokio::test]
async fn auth_flow_and_cloud_library_contract() {
    let app = app();

    // Signed out by default: exact AccountStatus contract.
    let (status, bytes) = call(&app, get_auth("/api/auth/status")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["signed_in"], false);
    assert_eq!(body["is_premium"], false);
    assert_eq!(body["auth_source"], "none");
    assert!(body["name"].is_null());

    // POST /api/auth/sign-in -> SignInResponse contract.
    let (status, bytes) = call(&app, post_json("/api/auth/sign-in", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["ok"], true);
    assert!(["webview", "web_hint"].contains(&body["mode"].as_str().unwrap()));
    assert!(!body["message"].as_str().unwrap().is_empty());

    // Status now reports a signed-in account.
    let (status, bytes) = call(&app, get_auth("/api/auth/status")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["signed_in"], true);
    assert_eq!(body["auth_source"], "mock");
    assert!(body["name"].is_string());

    // Cloud library endpoints answer the contract envelopes.
    let (status, bytes) = call(&app, get_auth("/api/music/cloud/liked")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!json_body(&bytes)["tracks"].as_array().unwrap().is_empty());

    let (status, bytes) = call(&app, get_auth("/api/music/cloud/playlists")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    let playlists = body["playlists"].as_array().unwrap();
    assert!(!playlists.is_empty());
    assert!(playlists[0]["id"].is_string());
    assert!(playlists[0]["title"].is_string());

    let (status, bytes) = call(&app, get_auth("/api/music/cloud/history")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!json_body(&bytes)["tracks"].as_array().unwrap().is_empty());

    // POST /api/auth/sign-out -> back to the signed-out AccountStatus.
    let (status, bytes) = call(&app, post_json("/api/auth/sign-out", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["signed_in"], false);
    assert_eq!(body["auth_source"], "none");

    let (status, bytes) = call(&app, get_auth("/api/auth/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["signed_in"], false);
}

#[tokio::test]
async fn mock_backend_emits_auth_events() {
    let (tx, mut rx) = tokio::sync::broadcast::channel(16);
    let mut mock = MockBackend::new(test_cache_dir("auth-events"));
    mock.events = Some(tx);
    let mock = Arc::new(mock);

    let response = mock.auth_sign_in().await.expect("mock sign-in works");
    assert!(response.ok);
    match rx.try_recv().expect("sign-in broadcasts") {
        WsEvent::Auth(status) => {
            assert!(status.signed_in);
            assert_eq!(status.auth_source, "mock");
        }
        other => panic!("expected WsEvent::Auth after sign-in, got {other:?}"),
    }

    let signed_out = mock.auth_sign_out().await.expect("mock sign-out works");
    assert!(!signed_out.signed_in);
    match rx.try_recv().expect("sign-out broadcasts") {
        WsEvent::Auth(status) => assert!(!status.signed_in),
        other => panic!("expected WsEvent::Auth after sign-out, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_upgrades_with_token_only() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let cache_dir = test_cache_dir("ws-upgrade");
    let mock = Arc::new(MockBackend::new(&cache_dir));
    let state = Arc::new(ServerState::new(mock, TOKEN));
    let app = build_router(state.clone());

    let (status, _) = call(&app, get("/ws")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (port, handle) = start_server(state, 0).await.expect("server starts");
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("tcp connects");
    let req = format!(
        "GET /ws?token={TOKEN} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Connection: Upgrade\r\n\
         Upgrade: websocket\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write upgrade");
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).await.expect("read upgrade response");
    let head = String::from_utf8_lossy(&buf[..n]);
    assert!(head.starts_with("HTTP/1.1 101"), "unexpected ws response: {head}");

    drop(stream);
    handle.abort();
    cleanup_dir(&cache_dir);
}

// ---------------------------------------------------------------------------------------
// Settings & YouTube axis gate
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn settings_roundtrip_and_youtube_axis_gate() {
    let app = app();

    // Defaults visible through GET.
    let (status, bytes) = call(&app, get_auth("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    let defaults = json_body(&bytes);
    assert_eq!(defaults["theme"], "studio-noir");
    assert_eq!(defaults["hide_shorts"], true);

    // Disable the YouTube axis through PUT.
    let mut config = rytm_core::AppConfig::default();
    config.youtube_axis_enabled = false;
    config.theme = "aurora-shard".to_string();
    let (status, bytes) = call(&app, put_json("/api/settings", &serde_json::to_value(config).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["youtube_axis_enabled"], false);
    assert_eq!(body["theme"], "aurora-shard");

    // YouTube routes now refuse with the exact contract error.
    let (status, bytes) = call(&app, get_auth("/api/youtube/search?q=lofi")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(&bytes[..], br#"{"error":"youtube_axis_disabled"}"#);

    // Re-enable through PUT -> routes work again.
    let config = rytm_core::AppConfig::default();
    let (status, _) = call(&app, put_json("/api/settings", &serde_json::to_value(config).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let (status, bytes) = call(&app, get_auth("/api/youtube/search?q=lofi&hide_shorts=true")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["items"].as_array().unwrap().len() > 0);

    // Legacy theme IDs normalize cleanly on PUT.
    let mut legacy = rytm_core::AppConfig::default();
    legacy.theme = "obsidian-vinyl".to_string();
    let (status, bytes) = call(&app, put_json("/api/settings", &serde_json::to_value(legacy).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["theme"], "studio-noir");
}

#[tokio::test]
async fn youtube_compiled_out_returns_403() {
    let mut mock = MockBackend::new(test_cache_dir("no-rustyoutube"));
    mock.rustyoutube_compiled = false;
    let app = app_with(Arc::new(mock));

    let (status, bytes) = call(&app, get_auth("/api/youtube/video/abc")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(&bytes[..], br#"{"error":"youtube_axis_disabled"}"#);
}

#[tokio::test]
async fn youtube_search_hides_shorts() {
    let app = app();

    // Default config has hide_shorts = true, so Shorts are hidden by default.
    let (status, bytes) = call(&app, get_auth("/api/youtube/search?q=ambient")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["query"], "ambient");
    let default_items = body["items"].as_array().unwrap();
    assert!(!default_items.is_empty());
    assert!(default_items.iter().all(|item| item["is_short"] == false));

    // Explicit ?hide_shorts=false shows all items including Shorts.
    let (status, bytes) = call(&app, get_auth("/api/youtube/search?q=ambient&hide_shorts=false")).await;
    assert_eq!(status, StatusCode::OK);
    let all_body = json_body(&bytes);
    let all_items = all_body["items"].as_array().unwrap();
    assert!(all_items.len() > default_items.len());
    assert!(all_items.iter().any(|item| item["is_short"] == true));
}

// ---------------------------------------------------------------------------------------
// Music axis
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn music_endpoints_match_contract() {
    let app = app();

    let (status, bytes) = call(&app, get_auth("/api/music/home")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["quick_picks"].as_array().unwrap().len() > 0);

    let (status, bytes) = call(&app, get_auth("/api/music/charts?country=JP")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["country"], "JP");

    let (status, bytes) = call(&app, get_auth("/api/music/search?q=velvet&filter=all")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["query"], "velvet");
    assert_eq!(body["tracks"].as_array().unwrap()[0]["title"], "Velvet Machine");

    let (_, bytes) = call(&app, get_auth("/api/music/search?q=&filter=videos")).await;
    let body = json_body(&bytes);
    assert_eq!(body["tracks"].as_array().unwrap().len(), 1); // only the YouTube-sourced seed

    let (status, bytes) = call(&app, get_auth("/api/music/radio/t1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["tracks"].as_array().unwrap().len(), 5);

    let (status, bytes) = call(&app, get_auth("/api/music/playlist/xyz")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["name"], "Playlist xyz");

    let (status, bytes) = call(&app, get_auth("/api/music/search?q=ivory&filter=all")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["top"]["kind"], "artist");
    assert_eq!(body["top"]["name"], "Ivory Static");

    let (status, bytes) = call(&app, get_auth("/api/music/artist?name=nova%20club")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["id"], "ar-nova");
    let (status, _) = call(&app, get_auth("/api/music/artist?id=ar-nobody")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let releases = "/api/music/artist/releases?id=ar-luna&params=ggMIegYIAhoCAQI%253D";
    let (status, bytes) = call(&app, get_auth(releases)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["items"][0]["kind"], "album");

    let (status, bytes) = call(&app, get_auth("/api/music/album/al-midnight")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["title"], "Midnight Drive");
    assert_eq!(body["tracks"][0]["number"], 1);
    assert_eq!(body["tracks"][1]["playable"], false);
    let (status, _) = call(&app, get_auth("/api/music/album/al-none")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, bytes) = call(&app, get_auth("/api/music/palette/t1?url=https%3A%2F%2Fimg")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["ambient_primary"].as_str().unwrap().starts_with("oklch("));
}

// ---------------------------------------------------------------------------------------
// Player, queue & handoff
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn player_and_queue_flow() {
    let app = app();

    // Play a track.
    let (status, bytes) = call(
        &app,
        post_json("/api/player/play", &json!({ "track": mk_track("t1", 180_000) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["status"]["state"], "playing");
    assert_eq!(body["current_track"]["id"], "t1");
    assert_eq!(body["duration_ms"], 180_000);
    assert_eq!(body["queue"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["queue"]["current_index"], 0);

    // Seek.
    let (_, bytes) = call(&app, post_json("/api/player/seek", &json!({ "position_ms": 5_000 }))).await;
    assert_eq!(json_body(&bytes)["position_ms"], 5_000);

    // Volume + rate.
    let (_, bytes) = call(
        &app,
        post_json(
            "/api/player/volume",
            &json!({ "volume": 0.4, "muted": false, "playback_rate": 1.5 }),
        ),
    )
    .await;
    let body = json_body(&bytes);
    assert_eq!(body["volume"], 0.4);
    assert_eq!(body["playback_rate"], 1.5);

    // EQ.
    let mut eq = rytm_core::EqSettings::default();
    eq.preset = "Warm Vinyl".to_string();
    eq.bass_boost = 3.5;
    let (_, bytes) = call(&app, post_json("/api/player/eq", &serde_json::to_value(eq).unwrap())).await;
    assert_eq!(json_body(&bytes)["eq"]["preset"], "Warm Vinyl");

    // A-B loop set then cleared.
    let (_, bytes) = call(
        &app,
        post_json("/api/player/ab-loop", &json!({ "a_ms": 1_000, "b_ms": 20_000, "clear": false })),
    )
    .await;
    let body = json_body(&bytes);
    assert_eq!(body["ab_loop"][0], 1_000);
    assert_eq!(body["ab_loop"][1], 20_000);
    let (_, bytes) = call(&app, post_json("/api/player/ab-loop", &json!({ "clear": true }))).await;
    assert!(json_body(&bytes)["ab_loop"].is_null());

    // Queue CRUD.
    let (_, bytes) = call(
        &app,
        post_json("/api/player/queue", &json!({ "tracks": [mk_track("t2", 200_000), mk_track("t3", 150_000)] })),
    )
    .await;
    let body = json_body(&bytes);
    assert_eq!(body["items"].as_array().unwrap().len(), 3);

    let (_, bytes) = call(&app, put_json("/api/player/queue", &json!({ "from_index": 2, "to_index": 0 }))).await;
    let body = json_body(&bytes);
    assert_eq!(body["items"][0]["id"], "t3");

    let (status, _bytes) = call(&app, put_json("/api/player/queue", &json!({ "from_index": 99, "to_index": 0 }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (_, bytes) = call(&app, delete_auth("/api/player/queue/0")).await;
    assert_eq!(json_body(&bytes)["items"].as_array().unwrap().len(), 2);

    // Transport.
    let (_, bytes) = call(&app, post_json("/api/player/next", &json!({}))).await;
    let body = json_body(&bytes);
    assert_eq!(body["queue"]["current_index"], 1);
    assert_eq!(body["status"]["state"], "playing");

    let (_, bytes) = call(&app, post_json("/api/player/prev", &json!({}))).await;
    assert_eq!(json_body(&bytes)["queue"]["current_index"], 0);

    let (_, bytes) = call(&app, post_json("/api/player/pause", &json!({}))).await;
    assert_eq!(json_body(&bytes)["status"]["state"], "paused");

    let (_, bytes) = call(&app, post_json("/api/player/resume", &json!({}))).await;
    assert_eq!(json_body(&bytes)["status"]["state"], "playing");

    let (status, bytes) = call(&app, get_auth("/api/player/queue")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["repeat"], "off");

    let (status, bytes) = call(&app, get_auth("/api/player/state")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["current_track"]["id"], "t1");
}

#[tokio::test]
async fn handoff_switches_axis() {
    let app = app();

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/handoff",
            &json!({ "to_axis": "youtube", "media_id": "v-99", "position_ms": 1_234 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["axis"], "youtube");
    assert_eq!(body["current_video"]["id"], "v-99");
    assert_eq!(body["position_ms"], 1_234);
    assert_eq!(body["status"]["state"], "paused"); // nothing was playing

    let (_, bytes) = call(&app, get_auth("/api/health")).await;
    assert_eq!(json_body(&bytes)["axis"], "youtube");
}

// ---------------------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn playlist_crud_and_export() {
    let app = app();

    // Create.
    let (status, bytes) = call(
        &app,
        post_json(
            "/api/library/playlists",
            &json!({ "name": "Mix Tape", "description": "demo", "tracks": [mk_track("t1", 180_000)] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let playlist_id = json_body(&bytes)["id"].as_str().unwrap().to_string();

    let (_, bytes) = call(&app, get_auth("/api/library/playlists")).await;
    assert_eq!(json_body(&bytes)["playlists"].as_array().unwrap().len(), 1);

    // Add a track.
    let (_, bytes) = call(
        &app,
        post_json(
            &format!("/api/library/playlists/{playlist_id}/tracks"),
            &json!({ "track": mk_track("t2", 200_000) }),
        ),
    )
    .await;
    assert_eq!(json_body(&bytes)["tracks"].as_array().unwrap().len(), 2);

    // Export as m3u8.
    let response = call_full(
        &app,
        get_auth(&format!("/api/library/playlists/{playlist_id}/export?format=m3u8")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "audio/x-mpegurl"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.starts_with("#EXTM3U"));
    assert!(text.contains("watch?v=t1"));
    assert!(text.contains("watch?v=t2"));

    // Export as JSON.
    let (status, bytes) = call(
        &app,
        get_auth(&format!("/api/library/playlists/{playlist_id}/export?format=json")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["name"], "Mix Tape");

    // Unknown format -> 400.
    let (status, _) = call(
        &app,
        get_auth(&format!("/api/library/playlists/{playlist_id}/export?format=bogus")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Delete then 404 on further access.
    let (status, bytes) = call(&app, delete_auth(&format!("/api/library/playlists/{playlist_id}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["ok"], true);

    let (status, _) = call(
        &app,
        get_auth(&format!("/api/library/playlists/{playlist_id}/export?format=json")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(&app, delete_auth("/api/library/playlists/missing")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn liked_history_and_stats() {
    let app = app();

    let (_, bytes) = call(&app, post_json("/api/library/liked", &json!({ "track": mk_track("t1", 180_000) }))).await;
    assert_eq!(json_body(&bytes)["liked"], true);

    let (_, bytes) = call(&app, get_auth("/api/library/liked")).await;
    assert_eq!(json_body(&bytes)["tracks"].as_array().unwrap().len(), 1);

    // Toggle off.
    let (_, bytes) = call(&app, post_json("/api/library/liked", &json!({ "track": mk_track("t1", 180_000) }))).await;
    assert_eq!(json_body(&bytes)["liked"], false);
    let (_, bytes) = call(&app, get_auth("/api/library/liked")).await;
    assert_eq!(json_body(&bytes)["tracks"].as_array().unwrap().len(), 0);

    // History + stats from two plays.
    call(&app, post_json("/api/player/play", &json!({ "track": mk_track("t1", 180_000) }))).await;
    call(&app, post_json("/api/player/play", &json!({ "track": mk_track("t2", 200_000) }))).await;

    let (_, bytes) = call(&app, get_auth("/api/library/history")).await;
    assert_eq!(json_body(&bytes)["tracks"].as_array().unwrap().len(), 2);

    let (status, bytes) = call(&app, get_auth("/api/library/stats")).await;
    assert_eq!(status, StatusCode::OK);
    let stats = json_body(&bytes);
    assert_eq!(stats["total_plays"], 2);
    assert_eq!(stats["daily_counts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cache_summary_and_clear() {
    let cache_dir = test_cache_dir("cache-api");
    let mock = Arc::new(MockBackend::new(&cache_dir));
    let app = app_with(mock.clone());

    mock.store_cached_audio("c1".to_string(), "audio/mp4".to_string(), vec![7; 10])
        .await
        .expect("store works");

    let (status, bytes) = call(&app, get_auth("/api/library/cache")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["entry_count"], 1);
    assert_eq!(json_body(&bytes)["total_bytes"], 10);

    let (status, bytes) = call(&app, delete_auth("/api/library/cache")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["entry_count"], 0);

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn lyrics_and_sponsorblock() {
    let app = app();

    let (status, bytes) = call(
        &app,
        get_auth("/api/lyrics/t1?title=Neon%20Rainfall&artist=Luna%20Waves&duration_ms=30000"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["synced"], true);
    assert_eq!(body["lines"].as_array().unwrap().len(), 4);

    let (status, bytes) = call(&app, get_auth("/api/sponsorblock/v1?axis=youtube")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["segments"].as_array().unwrap().len(), 0);
}

// ---------------------------------------------------------------------------------------
// WebSocket hub
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn broadcaster_and_mock_events() {
    let ws = crate::WsBroadcaster::new();
    let mut rx = ws.subscribe();
    ws.send(WsEvent::Toast {
        level: "info".to_string(),
        message: "hello".to_string(),
    });
    assert!(matches!(rx.try_recv().unwrap(), WsEvent::Toast { .. }));

    // MockBackend broadcasts state changes when wired to a sender.
    let (tx, mut rx) = tokio::sync::broadcast::channel(16);
    let mut mock = MockBackend::new(test_cache_dir("events"));
    mock.events = Some(tx);
    let app = app_with(Arc::new(mock));

    call(
        &app,
        post_json("/api/player/play", &json!({ "track": mk_track("t1", 180_000) })),
    )
    .await;
    assert!(matches!(rx.try_recv().unwrap(), WsEvent::State(_)));

    call(&app, post_json("/api/handoff", &json!({ "to_axis": "youtube", "media_id": "v1" }))).await;
    let mut saw_handoff = false;
    while let Ok(event) = rx.try_recv() {
        if matches!(event, WsEvent::Handoff(_)) {
            saw_handoff = true;
            break;
        }
    }
    assert!(saw_handoff, "handoff event must be broadcast");
}

// ---------------------------------------------------------------------------------------
// Static assets
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn static_assets_served_without_token() {
    let mock = Arc::new(MockBackend::new(test_cache_dir("assets")));
    let state = ServerState::new(mock, TOKEN).with_static_assets(Arc::new(|path: &str| match path {
        "index.html" => Some((b"<html>rytm</html>".to_vec(), "text/html".to_string())),
        "js/api.js" => Some((b"export const boot = true;".to_vec(), "text/javascript".to_string())),
        _ => None,
    }));
    let app = build_router(Arc::new(state));

    let (status, bytes) = call(&app, get("/")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&bytes[..], b"<html>rytm</html>");

    let response = call_full(&app, get("/js/api.js")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/javascript"
    );

    let (status, _) = call(&app, get("/missing.js")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------------------
// Range parser
// ---------------------------------------------------------------------------------------

#[test]
fn parse_range_covers_all_forms() {
    assert_eq!(parse_range(None, 32), RangeParse::Full);
    assert_eq!(parse_range(Some("bytes=0-9"), 32), RangeParse::Partial(0, 9));
    assert_eq!(parse_range(Some("bytes=5-"), 32), RangeParse::Partial(5, 31));
    assert_eq!(parse_range(Some("bytes=-4"), 32), RangeParse::Partial(28, 31));
    assert_eq!(parse_range(Some("bytes=10-999"), 32), RangeParse::Partial(10, 31));
    assert_eq!(parse_range(Some("bytes=0-1,5-6"), 32), RangeParse::Partial(0, 1));
    assert_eq!(parse_range(Some("bytes=100-"), 32), RangeParse::Unsatisfiable);
    assert_eq!(parse_range(Some("bytes=-0"), 32), RangeParse::Unsatisfiable);
    assert_eq!(parse_range(Some("bytes=abc"), 32), RangeParse::Full);
    assert_eq!(parse_range(Some("chunks=0-9"), 32), RangeParse::Full);
    assert_eq!(parse_range(Some("bytes=0-9"), 0), RangeParse::Unsatisfiable);
}

// ---------------------------------------------------------------------------------------
// Streaming proxy (full stack with a stub upstream)
// ---------------------------------------------------------------------------------------

fn payload() -> Vec<u8> {
    (0..32u8).collect()
}

async fn spawn_upstream() -> u16 {
    async fn serve_media(
        axum::extract::State(len): axum::extract::State<u64>,
        Path((kind, _id)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        let mime = if kind == "video" { "video/mp4" } else { "audio/mp4" };
        let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
        let data = payload();

        match crate::proxy::parse_range(range, len) {
            RangeParse::Partial(start, end) => {
                let take = (end - start + 1) as usize;
                let slice = data[start as usize..start as usize + take].to_vec();
                let mut response = (StatusCode::PARTIAL_CONTENT, Body::from(slice)).into_response();
                let headers = response.headers_mut();
                headers.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
                headers.insert(
                    header::CONTENT_RANGE,
                    header::HeaderValue::from_str(&format!("bytes {start}-{end}/{len}")).unwrap(),
                );
                headers.insert(
                    header::CONTENT_LENGTH,
                    header::HeaderValue::from(take as u64),
                );
                headers.insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static(mime),
                );
                response
            }
            RangeParse::Full => {
                let mut response = (StatusCode::OK, Body::from(data)).into_response();
                let headers = response.headers_mut();
                headers.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
                headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from(len));
                headers.insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static(mime),
                );
                response
            }
            RangeParse::Unsatisfiable => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        }
    }

    let app = axum::Router::new()
        .route("/stream/{kind}/{id}", axum::routing::get(serve_media))
        .with_state(32u64);
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("upstream binds");
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("upstream serves");
    });
    port
}

#[tokio::test]
async fn browser_audio_local_ids_never_leave_the_player_and_are_not_cached_by_the_browser() {
    let dir = test_cache_dir("local-browser");
    let mock = Arc::new(MockBackend::new(&dir));
    let app = app_with(mock.clone());
    let url = "/api/stream/audio/local%3Aabc";
    let missing = call_full(&app, get_auth(url)).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    mock.store_cached_audio("local:abc".into(), "audio/mp4".into(), b"abcdef".to_vec())
        .await
        .unwrap();
    let partial = call_full(&app, get_auth_range(url, Some("bytes=2-4"))).await;
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 2-4/6");
    assert_eq!(
        axum::body::to_bytes(partial.into_body(), 3).await.unwrap(),
        &b"cde"[..]
    );
    cleanup_dir(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_audio_caches_then_serves_local_ranges() {
    let port = spawn_upstream().await;
    let cache_dir = test_cache_dir("stream-audio");
    let mut mock = MockBackend::new(&cache_dir);
    mock.upstream_base = format!("http://127.0.0.1:{port}");
    let mock = Arc::new(mock);
    let app = app_with(mock.clone());

    // First fetch: full upstream download -> 200 with contract headers.
    let response = call_full(&app, get_auth("/api/stream/audio/up")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "audio/mp4; codecs=\"aac\""
    );
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        response.headers().get(header::ACCEPT_RANGES).unwrap(),
        "bytes"
    );
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some("32")
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(bytes.as_ref(), payload().as_slice());

    // Write-through cache landed after the stream completed.
    assert!(mock.get_cached_audio_path("up".to_string()).await.is_some());

    // Second fetch is a local cache hit: byte range 0-9 served as 206 from disk.
    let response = call_full(
        &app,
        get_auth_range("/api/stream/audio/up", Some("bytes=0-9")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "private, max-age=3600"
    );
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 0-9/32"
    );
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some("10")
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(bytes.as_ref(), &payload()[..10]);

    // Suffix range from cache.
    let response = call_full(
        &app,
        get_auth_range("/api/stream/audio/up", Some("bytes=-4")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(bytes.as_ref(), &payload()[28..]);

    // Unsatisfiable range on the cached file -> 416 with bytes */len.
    let response = call_full(
        &app,
        get_auth_range("/api/stream/audio/up", Some("bytes=100-")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes */32"
    );

    cleanup_dir(&cache_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_video_passthrough_never_caches() {
    let port = spawn_upstream().await;
    let cache_dir = test_cache_dir("stream-video");
    let mut mock = MockBackend::new(&cache_dir);
    mock.upstream_base = format!("http://127.0.0.1:{port}");
    let mock = Arc::new(mock);
    let app = app_with(mock.clone());

    // Ranged video request passes through the upstream 206 untouched.
    let response = call_full(
        &app,
        get_auth_range("/api/stream/video/vid", Some("bytes=0-9")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "video/mp4; codecs=\"h264\""
    );
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 0-9/32"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(bytes.as_ref(), &payload()[..10]);
    assert!(mock.get_cached_audio_path("vid".to_string()).await.is_none());

    // Full video request also streams through (200) and stays uncached.
    let response = call_full(&app, get_auth("/api/stream/video/vid")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(bytes.as_ref(), payload().as_slice());
    assert!(mock.get_cached_audio_path("vid".to_string()).await.is_none());

    cleanup_dir(&cache_dir);
}

// ---------------------------------------------------------------------------------------
// start_server
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_server_binds_and_serves() {
    let cache_dir = test_cache_dir("start-server");
    let mock = Arc::new(MockBackend::new(&cache_dir));
    let state = Arc::new(ServerState::new(mock, TOKEN));

    let (port, handle) = start_server(state, 0).await.expect("server starts");
    assert!(port > 0);

    let url = format!("http://127.0.0.1:{port}/api/health?token={TOKEN}");
    let response = reqwest::get(&url).await.expect("reqwest reaches server");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("health json");
    assert_eq!(body["ok"], true);

    // Without the token the live server also rejects.
    let response = reqwest::get(format!("http://127.0.0.1:{port}/api/health"))
        .await
        .expect("reqwest reaches server");
    assert_eq!(response.status(), 401);

    handle.abort();
    cleanup_dir(&cache_dir);
}

// ---------------------------------------------------------------------------------------
// Trace token scrubbing, new endpoints, Shorts default-off & proxy healing
// ---------------------------------------------------------------------------------------

#[test]
fn scrub_token_from_uri_redacts_bearer_token() {
    let uri: axum::http::Uri = "/api/health?token=super-secret-123&foo=bar".parse().unwrap();
    assert_eq!(
        crate::scrub_token_from_uri(&uri),
        "/api/health?token=[redacted]&foo=bar"
    );

    let ws_uri: axum::http::Uri = "/ws?token=tok".parse().unwrap();
    assert_eq!(crate::scrub_token_from_uri(&ws_uri), "/ws?token=[redacted]");

    let plain: axum::http::Uri = "/api/music/home".parse().unwrap();
    assert_eq!(crate::scrub_token_from_uri(&plain), "/api/music/home");
}

#[tokio::test]
async fn youtube_home_streams_captions_and_shorts_filtering() {
    let cache_dir = test_cache_dir("yt-new-endpoints");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    // Home hides Shorts by default; ?hide_shorts=false includes them.
    let (status, bytes) = call(&app, get_auth("/api/youtube/home")).await;
    assert_eq!(status, StatusCode::OK);
    let home = json_body(&bytes);
    let sections = home["sections"].as_array().unwrap();
    assert!(!sections.is_empty());
    assert!(sections.iter().all(|s| {
        s["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["is_short"] == false)
    }));

    let (status, bytes) = call(&app, get_auth("/api/youtube/home?hide_shorts=false")).await;
    assert_eq!(status, StatusCode::OK);
    let home_all = json_body(&bytes);
    let has_short = home_all["sections"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| {
            s["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["is_short"] == true)
        });
    assert!(has_short);

    // Video details filters Shorts out of `related` when config.hide_shorts == true.
    let (status, bytes) = call(&app, get_auth("/api/youtube/video/demo1")).await;
    assert_eq!(status, StatusCode::OK);
    let details = json_body(&bytes);
    assert!(details["related"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["is_short"] == false));

    // Subscription feed filters Shorts out when config.hide_shorts == true.
    let short_item = json!({
        "id": "short-wl-1",
        "title": "Short in Watch Later",
        "channel": "Chan",
        "channel_id": null,
        "channel_avatar": null,
        "duration_ms": 15000,
        "view_count_text": null,
        "published_text": null,
        "thumbnail_url": "",
        "description": null,
        "is_short": true,
        "chapters": []
    });
    let (status, _) = call(&app, post_json("/api/youtube/watch-later", &short_item)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, bytes) = call(&app, get_auth("/api/youtube/subscriptions/feed")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["is_short"] == false));

    // Streams catalog.
    let (status, bytes) = call(&app, get_auth("/api/youtube/streams/demo1")).await;
    assert_eq!(status, StatusCode::OK);
    let streams = json_body(&bytes);
    assert_eq!(streams["video_id"], "demo1");
    assert!(streams["formats"].as_array().unwrap().len() >= 3);
    assert_eq!(streams["best_audio_itag"], 251);

    // Captions WebVTT.
    let resp = call_full(&app, get_auth("/api/youtube/captions/demo1?lang=ja")).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/vtt; charset=utf-8"
    );
    let vtt_bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let vtt = String::from_utf8(vtt_bytes.to_vec()).unwrap();
    assert!(vtt.starts_with("WEBVTT"));
    assert!(vtt.contains("キャプション"));

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn audio_devices_and_output_switching() {
    let cache_dir = test_cache_dir("audio-devices");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    let (status, bytes) = call(&app, get_auth("/api/audio/devices")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["active_device"], "default");
    assert_eq!(body["exclusive_active"], false);
    assert!(body["devices"].as_array().unwrap().len() >= 2);

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/audio/output",
            &json!({ "device_id": "wasapi-dac", "exclusive": true }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated = json_body(&bytes);
    assert_eq!(updated["active_device"], "wasapi-dac");
    assert_eq!(updated["exclusive_active"], true);

    let (status, bytes) = call(&app, post_json("/api/audio/retry", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json_body(&bytes),
        updated,
        "retry must not unpin the current DAC"
    );

    let (status, _) = call(
        &app,
        post_json(
            "/api/audio/output",
            &json!({ "device_id": "nonexistent-device", "exclusive": false }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn player_prefetch_and_video_ended() {
    let cache_dir = test_cache_dir("prefetch-ended");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/prefetch",
            &json!({ "id": "vid-1", "is_video": true }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pf = json_body(&bytes);
    assert_eq!(pf["ok"], true);
    assert_eq!(pf["id"], "vid-1");
    assert_eq!(pf["is_video"], true);

    // Start video playback on YouTube axis -> sync_epoch becomes 1.
    let (status, bytes) = call(
        &app,
        post_json("/api/player/play", &json!({ "video_id": "vid-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap = json_body(&bytes);
    assert_eq!(snap["axis"], "youtube");
    assert_eq!(snap["status"]["state"], "playing");
    let epoch = snap["sync_epoch"].as_u64().unwrap();
    assert!(epoch >= 1);

    // Stale sync_epoch is ignored.
    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/video-ended",
            &json!({ "media_id": "vid-1", "sync_epoch": epoch + 99 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["status"]["state"], "playing");

    // Matching sync_epoch transitions video playback to paused.
    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/video-ended",
            &json!({ "media_id": "vid-1", "sync_epoch": epoch }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["status"]["state"], "paused");

    cleanup_dir(&cache_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_itag_quality_206_content_length_hls_and_403_healing() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct HealingBackend {
        inner: MockBackend,
        base_url: String,
        fail_first_403: AtomicBool,
        reject_pinned_itag: AtomicBool,
        omit_upstream_206_cl: AtomicBool,
        is_hls: AtomicBool,
        resolved_calls: parking_lot::Mutex<Vec<(Option<u32>, Option<u32>)>>,
        invalidations: AtomicUsize,
    }

    impl RytmBackend for HealingBackend {
        fn ram_mb(&self) -> crate::BoxedFut<'_, crate::BackendResult<f32>> {
            self.inner.ram_mb()
        }
        fn rustyoutube_compiled(&self) -> crate::BoxedFut<'_, crate::BackendResult<bool>> {
            self.inner.rustyoutube_compiled()
        }
        fn hardware_diagnosis(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::HardwareDiagnosis>> {
            self.inner.hardware_diagnosis()
        }
        fn apply_hardware_setup(&self, req: rytm_core::ApplyHardwareSetupRequest) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AppConfig>> {
            self.inner.apply_hardware_setup(req)
        }
        fn get_config(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AppConfig>> {
            self.inner.get_config()
        }
        fn update_config(&self, c: rytm_core::AppConfig) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AppConfig>> {
            self.inner.update_config(c)
        }
        fn auth_status(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AccountStatus>> {
            self.inner.auth_status()
        }
        fn auth_sign_in(&self) -> crate::BoxedFut<'_, crate::BackendResult<crate::SignInResponse>> {
            self.inner.auth_sign_in()
        }
        fn auth_sign_out(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AccountStatus>> {
            self.inner.auth_sign_out()
        }
        fn music_cloud_liked(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<Track>>> {
            self.inner.music_cloud_liked()
        }
        fn music_cloud_playlists(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::MusicShelfPlaylist>>> {
            self.inner.music_cloud_playlists()
        }
        fn music_cloud_history(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<Track>>> {
            self.inner.music_cloud_history()
        }
        fn music_home(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::MusicHomeData>> {
            self.inner.music_home()
        }
        fn music_charts(&self, c: String) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::MusicChartsData>> {
            self.inner.music_charts(c)
        }
        fn music_search(&self, q: String, f: String) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::MusicSearchResults>> {
            self.inner.music_search(q, f)
        }
        fn music_radio(&self, id: String) -> crate::BoxedFut<'_, crate::BackendResult<Vec<Track>>> {
            self.inner.music_radio(id)
        }
        fn music_playlist(&self, id: String) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::Playlist>> {
            self.inner.music_playlist(id)
        }
        fn palette_for_url(&self, id: String, u: Option<String>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::AdaptivePalette>> {
            self.inner.palette_for_url(id, u)
        }
        fn youtube_search(&self, q: String, hs: bool) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::VideoItem>>> {
            self.inner.youtube_search(q, hs)
        }
        fn youtube_video(&self, id: String) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::VideoDetails>> {
            self.inner.youtube_video(id)
        }
        fn youtube_subscriptions(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::ChannelSubscription>>> {
            self.inner.youtube_subscriptions()
        }
        fn youtube_subscribe(&self, c: String, n: String, a: Option<String>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::ChannelSubscription>> {
            self.inner.youtube_subscribe(c, n, a)
        }
        fn youtube_unsubscribe(&self, c: String) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.inner.youtube_unsubscribe(c)
        }
        fn youtube_feed(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::VideoItem>>> {
            self.inner.youtube_feed()
        }
        fn youtube_watch_later(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::VideoItem>>> {
            self.inner.youtube_watch_later()
        }
        fn youtube_add_watch_later(&self, i: rytm_core::VideoItem) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.inner.youtube_add_watch_later(i)
        }
        fn youtube_remove_watch_later(&self, id: String) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.inner.youtube_remove_watch_later(id)
        }
        fn snapshot(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.snapshot()
        }
        fn play(&self, r: crate::PlayRequest) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.play(r)
        }
        fn pause(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.pause()
        }
        fn pause_video(&self, id: String) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.pause_video(id)
        }
        fn resume(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.resume()
        }
        fn next(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.next()
        }
        fn prev(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.prev()
        }
        fn seek(&self, p: u64) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.seek(p)
        }
        fn set_volume(&self, v: Option<f32>, m: Option<bool>, r: Option<f32>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.set_volume(v, m, r)
        }
        fn set_eq(&self, eq: rytm_core::EqSettings) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.set_eq(eq)
        }
        fn set_ab_loop(&self, a: Option<u64>, b: Option<u64>, c: bool) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.set_ab_loop(a, b, c)
        }
        fn get_queue(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::QueueState>> {
            self.inner.get_queue()
        }
        fn enqueue(&self, r: crate::EnqueueRequest) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::QueueState>> {
            self.inner.enqueue(r)
        }
        fn reorder_queue(&self, f: usize, t: usize) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::QueueState>> {
            self.inner.reorder_queue(f, t)
        }
        fn remove_queue_item(&self, i: usize) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::QueueState>> {
            self.inner.remove_queue_item(i)
        }
        fn handoff(&self, a: rytm_core::AppAxis, m: Option<String>, p: Option<u64>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::PlaybackSnapshot>> {
            self.inner.handoff(a, m, p)
        }
        fn spectrum(&self) -> crate::BoxedFut<'_, crate::BackendResult<crate::SpectrumFrame>> {
            self.inner.spectrum()
        }
        fn list_liked(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<Track>>> {
            self.inner.list_liked()
        }
        fn toggle_like(&self, t: Track) -> crate::BoxedFut<'_, crate::BackendResult<bool>> {
            self.inner.toggle_like(t)
        }
        fn set_liked(&self, t: Track, liked: bool) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.inner.set_liked(t, liked)
        }
        fn list_playlists(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::Playlist>>> {
            self.inner.list_playlists()
        }
        fn create_playlist(&self, n: String, d: Option<String>, t: Vec<Track>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::Playlist>> {
            self.inner.create_playlist(n, d, t)
        }
        fn add_playlist_track(&self, p: String, t: Track) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::Playlist>> {
            self.inner.add_playlist_track(p, t)
        }
        fn delete_playlist(&self, p: String) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.inner.delete_playlist(p)
        }
        fn export_playlist(&self, p: String, f: crate::ExportFormat) -> crate::BoxedFut<'_, crate::BackendResult<String>> {
            self.inner.export_playlist(p, f)
        }
        fn history(&self) -> crate::BoxedFut<'_, crate::BackendResult<Vec<Track>>> {
            self.inner.history()
        }
        fn stats(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::ListeningStats>> {
            self.inner.stats()
        }
        fn cache_summary(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::CacheSummary>> {
            self.inner.cache_summary()
        }
        fn clear_cache(&self) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::CacheSummary>> {
            self.inner.clear_cache()
        }
        fn lyrics(&self, id: String, t: Option<String>, a: Option<String>, d: Option<u64>) -> crate::BoxedFut<'_, crate::BackendResult<rytm_core::LyricsBundle>> {
            self.inner.lyrics(id, t, a, d)
        }
        fn sponsorblock(&self, id: String, a: Option<rytm_core::AppAxis>) -> crate::BoxedFut<'_, crate::BackendResult<Vec<rytm_core::SponsorSegment>>> {
            self.inner.sponsorblock(id, a)
        }
        fn resolve_stream(&self, id: String, is_video: bool) -> crate::BoxedFut<'_, crate::BackendResult<crate::StreamResolution>> {
            self.resolve_stream_ex(id, is_video, None, None)
        }
        fn resolve_stream_ex(
            &self,
            id: String,
            is_video: bool,
            itag: Option<u32>,
            max_height: Option<u32>,
        ) -> crate::BoxedFut<'_, crate::BackendResult<crate::StreamResolution>> {
            self.resolved_calls.lock().push((itag, max_height));
            let reject_pinned = self.reject_pinned_itag.load(Ordering::SeqCst) && itag.is_some();
            let stale = reject_pinned || self.fail_first_403.swap(false, Ordering::SeqCst);
            let omit_cl = self.omit_upstream_206_cl.load(Ordering::SeqCst);
            let is_hls = self.is_hls.load(Ordering::SeqCst);
            let url = format!("{}/media/{id}?stale={}&omit_cl={}", self.base_url, stale as u8, omit_cl as u8);
            Box::pin(async move {
                Ok(crate::StreamResolution {
                    url,
                    mime_type: "video/mp4".to_string(),
                    content_length: Some(32),
                    bitrate: 3_400_000,
                    codec: "avc1.640028".to_string(),
                    is_video,
                    itag,
                    is_hls,
                    user_agent: Some("ProxyHealingTestUA/2.0".to_string()),
                })
            })
        }
        fn invalidate_stream(&self, _id: String, _is_video: bool) -> crate::BoxedFut<'_, crate::BackendResult<()>> {
            self.invalidations.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn get_cached_audio_path(&self, id: String) -> crate::BoxedFut<'_, Option<std::path::PathBuf>> {
            self.inner.get_cached_audio_path(id)
        }
        fn store_cached_audio(&self, id: String, m: String, b: Vec<u8>) -> crate::BoxedFut<'_, crate::BackendResult<std::path::PathBuf>> {
            self.inner.store_cached_audio(id, m, b)
        }
    }

    #[derive(serde::Deserialize)]
    struct UpstreamQuery {
        stale: u8,
        omit_cl: u8,
    }

    async fn stub_upstream(
        axum::extract::Query(q): axum::extract::Query<UpstreamQuery>,
        headers: HeaderMap,
    ) -> Response {
        // Proxy must always forward Accept-Encoding: identity and resolved User-Agent.
        assert_eq!(
            headers
                .get(header::ACCEPT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("identity")
        );
        assert_eq!(
            headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok()),
            Some("ProxyHealingTestUA/2.0")
        );
        if q.stale == 1 {
            return StatusCode::FORBIDDEN.into_response();
        }
        let data = payload();
        let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
        match parse_range(range, data.len() as u64) {
            RangeParse::Partial(start, end) => {
                let take = (end - start + 1) as usize;
                let slice = data[start as usize..start as usize + take].to_vec();
                let mut resp = if q.omit_cl == 1 {
                    let stream = futures_util::stream::once(async move {
                        Ok::<_, std::io::Error>(bytes::Bytes::from(slice))
                    });
                    (StatusCode::PARTIAL_CONTENT, Body::from_stream(stream)).into_response()
                } else {
                    let mut resp = (StatusCode::PARTIAL_CONTENT, Body::from(slice)).into_response();
                    resp.headers_mut()
                        .insert(header::CONTENT_LENGTH, header::HeaderValue::from(take as u64));
                    resp
                };
                resp.headers_mut().insert(
                    header::CONTENT_RANGE,
                    header::HeaderValue::from_str(&format!("bytes {start}-{end}/{}", data.len())).unwrap(),
                );
                resp
            }
            RangeParse::Full => (StatusCode::OK, Body::from(data)).into_response(),
            RangeParse::Unsatisfiable => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let upstream_app = axum::Router::new().route("/media/{id}", axum::routing::get(stub_upstream));
    tokio::spawn(async move {
        axum::serve(listener, upstream_app).await.unwrap();
    });

    let cache_dir = test_cache_dir("proxy-healing");
    let backend = Arc::new(HealingBackend {
        inner: MockBackend::new(&cache_dir),
        base_url: format!("http://127.0.0.1:{port}"),
        fail_first_403: AtomicBool::new(true),
        reject_pinned_itag: AtomicBool::new(false),
        omit_upstream_206_cl: AtomicBool::new(false),
        is_hls: AtomicBool::new(false),
        resolved_calls: parking_lot::Mutex::new(Vec::new()),
        invalidations: AtomicUsize::new(0),
    });
    let app = build_router(Arc::new(
        ServerState::new(backend.clone(), TOKEN).with_allow_loopback_upstream_for_tests(true),
    ));

    // 1. ?itag=137&quality=1080p + 403 self-healing preserving Range header.
    let resp = call_full(
        &app,
        get_auth_range("/api/stream/video/v1?itag=137&quality=1080p", Some("bytes=2-11")),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "video/mp4; codecs=\"avc1.640028\""
    );
    assert_eq!(resp.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(resp.headers().get(header::CONTENT_RANGE).unwrap(), "bytes 2-11/32");
    assert_eq!(backend.invalidations.load(Ordering::SeqCst), 1);
    assert_eq!(
        *backend.resolved_calls.lock(),
        vec![(Some(137), Some(1080)), (Some(137), Some(1080))]
    );
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    assert_eq!(body.as_ref(), &payload()[2..12]);

    // 2. 206 Partial Content without upstream Content-Length must NOT fall back to resolution.content_length (32).
    backend.omit_upstream_206_cl.store(true, Ordering::SeqCst);
    let resp = call_full(
        &app,
        get_auth_range("/api/stream/video/v1?itag=137", Some("bytes=0-4")),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert!(resp.headers().get(header::CONTENT_LENGTH).is_none());

    // 3. Persistent 403 on pinned itag falls back to unpinned default (itag=None).
    backend.resolved_calls.lock().clear();
    backend.invalidations.store(0, Ordering::SeqCst);
    backend.omit_upstream_206_cl.store(false, Ordering::SeqCst);
    backend.reject_pinned_itag.store(true, Ordering::SeqCst);
    let resp = call_full(
        &app,
        get_auth_range("/api/stream/video/v1?itag=137&quality=1080p", Some("bytes=0-3")),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(backend.invalidations.load(Ordering::SeqCst), 1);
    assert_eq!(
        *backend.resolved_calls.lock(),
        vec![(Some(137), Some(1080)), (Some(137), Some(1080)), (None, Some(1080))]
    );
    backend.reject_pinned_itag.store(false, Ordering::SeqCst);

    // 4. HLS manifest returns 501 JSON {"error": "hls_manifest_not_direct"}.
    backend.is_hls.store(true, Ordering::SeqCst);
    let resp = call_full(&app, get_auth("/api/stream/video/v1")).await;
    assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED);
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    assert_eq!(json_body(&bytes), json!({ "error": "hls_manifest_not_direct" }));

    cleanup_dir(&cache_dir);
}

// ---------------------------------------------------------------------------------------
// Wave B contracts: discovery, mixes, comments, channel videos, progress, sleep timer, local file
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn music_discover_and_mixes_contract() {
    let cache_dir = test_cache_dir("discover-mixes");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    // Play a track so excluded_known_count > 0.
    let (status, _) = call(
        &app,
        post_json("/api/player/play", &json!({ "track": mk_track("t1", 180_000) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, bytes) = call(
        &app,
        get_auth("/api/music/discover?mode=radar&new_artists_only=true&reroll=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let feed = json_body(&bytes);
    assert_eq!(feed["mode"], "radar");
    assert_eq!(feed["excluded_known_count"], 1);
    let tracks = feed["tracks"].as_array().unwrap();
    assert!(!tracks.is_empty());
    assert!(tracks.iter().all(|entry| entry["is_new_artist"] == true));
    assert!(!feed["mixes"].as_array().unwrap().is_empty());

    let (status, bytes) = call(&app, get_auth("/api/music/mixes?mood=city-pop&country=JP")).await;
    assert_eq!(status, StatusCode::OK);
    let mixes_body = json_body(&bytes);
    let mixes = mixes_body["mixes"].as_array().unwrap();
    assert_eq!(mixes.len(), 1);
    assert_eq!(mixes[0]["mood"], "city-pop");
    assert!(mixes[0]["subtitle"].as_str().unwrap().contains("JP"));

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn youtube_comments_channel_and_progress_contract() {
    let cache_dir = test_cache_dir("yt-wave-b");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    // Comments endpoint respects ?limit=.
    let (status, bytes) = call(&app, get_auth("/api/youtube/comments/demo1?limit=1")).await;
    assert_eq!(status, StatusCode::OK);
    let comments_body = json_body(&bytes);
    let comments = comments_body["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["is_creator"], true);
    assert_eq!(comments[0]["is_verified"], true);

    // Channel videos honor config.hide_shorts by default and allow ?hide_shorts=false.
    let (status, bytes) = call(&app, get_auth("/api/youtube/channel/ch-vaundy/videos")).await;
    assert_eq!(status, StatusCode::OK);
    let page = json_body(&bytes);
    assert_eq!(page["channel_id"], "ch-vaundy");
    let default_items = page["items"].as_array().unwrap();
    assert_eq!(default_items.len(), 2);
    assert!(default_items.iter().all(|v| v["is_short"] == false));

    let (status, bytes) = call(
        &app,
        get_auth("/api/youtube/channel/ch-vaundy/videos?hide_shorts=false"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let all_items = json_body(&bytes)["items"].as_array().unwrap().clone();
    assert_eq!(all_items.len(), 3);
    assert!(all_items.iter().any(|v| v["is_short"] == true));

    // Progress save -> list -> clear.
    let (status, bytes) = call(
        &app,
        post_json(
            "/api/youtube/progress",
            &json!({ "video_id": "v-prog-1", "position_ms": 45_000, "duration_ms": 300_000 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let saved = json_body(&bytes);
    assert_eq!(saved["ok"], true);
    assert_eq!(saved["item"]["video_id"], "v-prog-1");
    assert_eq!(saved["item"]["position_ms"], 45_000);

    let (status, bytes) = call(&app, get_auth("/api/youtube/progress")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["items"].as_array().unwrap().len(), 1);

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/youtube/progress",
            &json!({ "video_id": "v-prog-1", "position_ms": 0, "duration_ms": 300_000 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["item"].is_null());

    let (status, bytes) = call(&app, get_auth("/api/youtube/progress")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(json_body(&bytes)["items"].as_array().unwrap().is_empty());

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn sleep_timer_and_play_local_file_contract() {
    let cache_dir = test_cache_dir("sleep-local");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    let (status, bytes) = call(&app, get_auth("/api/player/sleep-timer")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["active"], false);
    assert_eq!(json_body(&bytes)["mode"], "off");

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/sleep-timer",
            &json!({ "mode": "minutes", "minutes": 15 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let st = json_body(&bytes);
    assert_eq!(st["active"], true);
    assert_eq!(st["mode"], "minutes");
    assert_eq!(st["remaining_ms"], 900_000);

    let (status, bytes) = call(
        &app,
        post_json("/api/player/sleep-timer", &json!({ "mode": "off" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["active"], false);

    let (status, _) = call(
        &app,
        post_json("/api/player/sleep-timer", &json!({ "mode": "bogus" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Local file play.
    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/play-file",
            &json!({ "path": "C:/Music/test_song.flac" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap = json_body(&bytes);
    assert_eq!(snap["status"]["state"], "playing");
    assert_eq!(snap["current_track"]["title"], "test_song");
    assert_eq!(snap["current_track"]["source"], "local");

    let (status, _) = call(
        &app,
        post_json("/api/player/play-file", &json!({ "path": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn music_charts_accepts_genre_query_params() {
    let cache_dir = test_cache_dir("charts-genre");
    let app = app_with(Arc::new(MockBackend::new(&cache_dir)));

    let (status, bytes) = call(&app, get_auth("/api/music/charts?country=JP")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["country"], "JP");
    assert!(body["genre"].is_null());
    assert!(!body["genre_items"].as_array().unwrap().is_empty());

    let (status, bytes) = call(
        &app,
        get_auth("/api/music/charts?country=JP&genre=rock&genre_params=mock_rock"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["country"], "JP");
    assert_eq!(body["genre"], "rock");
    assert!(!body["top_tracks"].as_array().unwrap().is_empty());

    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn allowed_upstream_origin_rejects_other_ports_and_cross_origin_loopback_redirects() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    let cache_dir = test_cache_dir("origin-redirect-guard");
    let primary = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_origin = format!("http://{}", primary.local_addr().unwrap());
    let other_url = format!("http://{}/secret", other.local_addr().unwrap());
    let primary_ok_url = format!("{primary_origin}/ok");
    let primary_redir_url = format!("{primary_origin}/redir");
    let wrong_scheme_url = format!("https://{}/ok", primary.local_addr().unwrap());

    let redirect_target = other_url.clone();
    let server = tokio::spawn(async move {
        let (mut s1, _) = primary.accept().await.unwrap();
        let mut buf = [0u8; 512];
        assert_ne!(s1.read(&mut buf).await.unwrap(), 0);
        s1.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();

        let (mut s2, _) = primary.accept().await.unwrap();
        let mut buf2 = [0u8; 512];
        assert_ne!(s2.read(&mut buf2).await.unwrap(), 0);
        let redir = format!(
            "HTTP/1.1 302 Found\r\nLocation: {redirect_target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        s2.write_all(redir.as_bytes()).await.unwrap();
    });

    let state = ServerState::new(Arc::new(MockBackend::new(&cache_dir)), TOKEN)
        .with_allowed_upstream_url(Some(&primary_origin));

    let ok_resp = crate::proxy::send_upstream_request(&state, &primary_ok_url, "v1", None, None)
        .await
        .expect("exact allowed origin should succeed");
    assert_eq!(ok_resp.status(), StatusCode::OK);

    assert!(
        crate::proxy::send_upstream_request(&state, &other_url, "v1", None, None)
            .await
            .is_err(),
        "different port on same host must be rejected"
    );
    assert!(
        crate::proxy::send_upstream_request(&state, &wrong_scheme_url, "v1", None, None)
            .await
            .is_err(),
        "scheme mismatch on same host/port must be rejected"
    );
    assert!(
        crate::proxy::send_upstream_request(&state, &primary_redir_url, "v1", None, None)
            .await
            .is_err(),
        "redirect from allowed origin to other loopback port must be rejected"
    );

    server.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(80), other.accept())
            .await
            .is_err(),
        "rejected redirect target must never be dialed"
    );
    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn video_primer_streams_and_compacts_at_max_entry_bytes() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    // 1. Direct cache insertion compacts oversized backing storage instead of slice-retaining it.
    let mut cache = crate::VideoPrimerCache::new();
    let oversized = bytes::Bytes::from(vec![0x5Au8; crate::VIDEO_PRIMER_MAX_ENTRY_BYTES + 256 * 1024]);
    let oversized_ptr = oversized.as_ptr();
    cache.insert(crate::VideoPrimerEntry {
        video_id: "vid1".into(),
        itag: Some(137),
        max_height: None,
        bytes: oversized,
        mime_type: "video/mp4".into(),
        total_length: None,
        created_at: std::time::Instant::now(),
    });
    let entry = cache.get("vid1", Some(137), None).unwrap();
    assert_eq!(entry.bytes.len(), crate::VIDEO_PRIMER_MAX_ENTRY_BYTES);
    assert_ne!(entry.bytes.as_ptr(), oversized_ptr);

    // 2. HTTP priming stops reading an oversized 200 OK stream at VIDEO_PRIMER_MAX_ENTRY_BYTES.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cache_dir = test_cache_dir("primer-cap");
    let mut mock = MockBackend::new(&cache_dir);
    mock.upstream_base = format!("http://127.0.0.1:{port}");
    let backend = Arc::new(mock);

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 512];
        let _ = socket.read(&mut req).await;
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            2 * 1024 * 1024
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        let chunk = vec![0x33u8; 64 * 1024];
        for _ in 0..32 {
            if socket.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });

    let state = ServerState::new(backend, TOKEN).with_allow_loopback_upstream_for_tests(true);
    state.prime_video_prefix("vcap", Some(137), None).await;
    server.await.unwrap();

    let primed = state
        .video_primer
        .lock()
        .get("vcap", Some(137), None)
        .expect("primed entry stored");
    assert_eq!(primed.bytes.len(), crate::VIDEO_PRIMER_MAX_ENTRY_BYTES);
    cleanup_dir(&cache_dir);
}

#[tokio::test]
async fn a_duplicate_queue_row_is_played_by_position_and_stale_moves_are_rejected() {
    let app = app();
    let path = "/api/player/queue";
    let jump = "/api/player/queue/jump";
    let tracks = json!([
        mk_track("one", 1500),
        mk_track("one", 2500),
        mk_track("two", 3500)
    ]);
    let (status, body) = call(
        &app,
        post_json(path, &json!({"tracks":tracks, "play_now":true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let before = json_body(&body);
    let revision = before["revision"].as_u64().unwrap();
    let play_second = json!({"index":1, "revision":revision});
    let (status, body) = call(&app, post_json(jump, &play_second)).await;
    assert_eq!(status, StatusCode::OK);
    let started = json_body(&body);
    assert_eq!(started["queue"]["current_index"], 1);
    assert_eq!(started["current_track"]["duration_ms"], 2500);
    let shift = json!({"from_index":1, "to_index":2, "revision":revision});
    let (status, body) = call(&app, put_json(path, &shift)).await;
    assert_eq!(status, StatusCode::OK);
    let moved = json_body(&body);
    assert_eq!(moved["current_index"], 2);
    for req in [post_json(jump, &play_second), put_json(path, &shift)] {
        let (status, body) = call(&app, req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json_body(&body)["error"], "bad request: queue_changed");
    }
    let (_, body) = call(&app, get_auth(path)).await;
    assert_eq!(json_body(&body), moved);
    let (status, body) = call(&app, post_json(jump, &json!({"index":0}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&body)["queue"]["current_index"], 0);
}

#[tokio::test]
async fn queue_removal_undo_is_one_shot_and_rejects_stale_indices() {
    let app = app();
    let path = "/api/player/queue";
    let undo = "/api/player/queue/undo";
    let tracks = json!([
        mk_track("one", 1500),
        mk_track("one", 2500),
        mk_track("two", 3500)
    ]);
    let (status, body) = call(
        &app,
        post_json(
            path,
            &json!({
                "tracks": tracks,
                "play_now": true
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let before = json_body(&body);
    let revision = before["revision"].as_u64().unwrap();
    let remove = format!("{path}/1?revision={revision}");
    let (status, body) = call(&app, delete_auth(&remove)).await;
    assert_eq!(status, StatusCode::OK);
    let after = json_body(&body);
    assert_eq!(after["items"][1]["id"], "two");
    assert_eq!(after["revision"], revision + 1);
    assert_eq!(
        call(&app, delete_auth(&remove)).await.0,
        StatusCode::BAD_REQUEST
    );
    let request = json!({"revision": after["revision"]});
    let (status, body) = call(&app, post_json(undo, &request)).await;
    assert_eq!(status, StatusCode::OK);
    let restored = json_body(&body);
    assert_eq!(restored["items"], before["items"]);
    assert_eq!(restored["current_index"], 0);
    assert_eq!(
        call(&app, post_json(undo, &request)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, bytes) = call(&app, delete_auth("/api/player/queue/1")).await;
    let stale = json!({"revision": json_body(&bytes)["revision"]});
    call(&app, delete_auth(path)).await;
    assert_eq!(
        call(&app, post_json(undo, &stale)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, bytes) = call(&app, get_auth(path)).await;
    assert_eq!(json_body(&bytes)["items"], json!([]));
}

#[tokio::test]
async fn queue_contract_nonempty_play_now_duplicates_and_clear() {
    let app = app();

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/queue",
            &json!({
                "tracks": [mk_track("seed-1", 100_000), mk_track("seed-2", 120_000)],
                "play_now": true
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    assert_eq!(body["current_index"], 0);

    let (status, bytes) = call(
        &app,
        post_json(
            "/api/player/queue",
            &json!({
                "tracks": [
                    mk_track("dup-a", 110_000),
                    mk_track("dup-b", 130_000),
                    mk_track("dup-a", 110_000)
                ],
                "play_now": true
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["items"].as_array().unwrap().len(), 3);
    assert_eq!(body["items"][0]["id"], "dup-a");
    assert_eq!(body["items"][1]["id"], "dup-b");
    assert_eq!(body["items"][2]["id"], "dup-a");
    assert_eq!(body["current_index"], 0);

    let (status, bytes) = call(&app, get_auth("/api/player/state")).await;
    assert_eq!(status, StatusCode::OK);
    let snap = json_body(&bytes);
    assert_eq!(snap["current_track"]["id"], "dup-a");
    assert_eq!(snap["next_track_id"], "dup-b");
    assert_eq!(snap["next_queue_index"], 1);
    assert!(snap.get("prev_track_id").is_none());
    assert!(snap.get("prev_queue_index").is_none());

    let (status, bytes) = call(
        &app,
        post_json("/api/player/volume", &json!({ "playback_rate": 3.5 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["playback_rate"], 3.5);

    let (status, bytes) = call(
        &app,
        post_json("/api/player/volume", &json!({ "playback_rate": 10.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["playback_rate"], 4.0);

    let (status, bytes) = call(&app, delete_auth("/api/player/queue")).await;
    assert_eq!(status, StatusCode::OK);
    let cleared = json_body(&bytes);
    assert_eq!(cleared["items"].as_array().unwrap().len(), 0);
    assert!(cleared["current_index"].is_null());

    let (status, bytes) = call(&app, get_auth("/api/player/state")).await;
    assert_eq!(status, StatusCode::OK);
    let snap = json_body(&bytes);
    assert!(snap.get("next_track_id").is_none());
    assert!(snap.get("prev_track_id").is_none());
    assert!(snap.get("next_queue_index").is_none());
    assert!(snap.get("prev_queue_index").is_none());
}

#[tokio::test]
async fn shuffle_next_prev_matches_snapshot_neighbors_in_mock_backend() {
    let app = app();

    let (status, _) = call(
        &app,
        post_json(
            "/api/player/queue",
            &json!({
                "tracks": [
                    mk_track("shuf-0", 100_000),
                    mk_track("shuf-1", 110_000),
                    mk_track("shuf-2", 120_000),
                    mk_track("shuf-3", 130_000),
                    mk_track("shuf-4", 140_000)
                ],
                "play_now": true,
                "shuffle": true,
                "repeat": "off"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, bytes) = call(&app, get_auth("/api/player/state")).await;
    assert_eq!(status, StatusCode::OK);
    let mut snap = json_body(&bytes);
    assert_eq!(snap["queue"]["shuffle"], true);

    let mut visited_indices = vec![snap["queue"]["current_index"].as_u64().unwrap()];
    for _ in 0..4 {
        let expected_next_id = snap["next_track_id"]
            .as_str()
            .expect("next_track_id should be present")
            .to_string();
        let expected_next_idx = snap["next_queue_index"]
            .as_u64()
            .expect("next_queue_index should be present");

        let (status, bytes) = call(&app, post_json("/api/player/next", &json!({}))).await;
        assert_eq!(status, StatusCode::OK);
        snap = json_body(&bytes);

        assert_eq!(
            snap["current_track"]["id"].as_str(),
            Some(expected_next_id.as_str())
        );
        assert_eq!(snap["queue"]["current_index"].as_u64(), Some(expected_next_idx));
        visited_indices.push(expected_next_idx);
    }

    let mut sorted = visited_indices.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec![0, 1, 2, 3, 4]);

    for step in (0..4).rev() {
        let expected_prev_id = snap["prev_track_id"]
            .as_str()
            .expect("prev_track_id should be present")
            .to_string();
        let expected_prev_idx = snap["prev_queue_index"]
            .as_u64()
            .expect("prev_queue_index should be present");
        assert_eq!(expected_prev_idx, visited_indices[step]);

        let (status, bytes) = call(&app, post_json("/api/player/prev", &json!({}))).await;
        assert_eq!(status, StatusCode::OK);
        snap = json_body(&bytes);

        assert_eq!(
            snap["current_track"]["id"].as_str(),
            Some(expected_prev_id.as_str())
        );
        assert_eq!(snap["queue"]["current_index"].as_u64(), Some(expected_prev_idx));
    }
}

#[tokio::test]
async fn player_next_under_repeat_one_advances_multi_track_and_restarts_single_track() {
    let app = app();

    // Multi-track queue with repeat: "one" -> POST /api/player/next advances to track 2.
    let (status, _) = call(
        &app,
        post_json(
            "/api/player/queue",
            &json!({
                "tracks": [mk_track("t1", 100_000), mk_track("t2", 120_000)],
                "play_now": true,
                "repeat": "one"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, bytes) = call(&app, post_json("/api/player/next", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["current_track"]["id"], "t2");
    assert_eq!(body["queue"]["current_index"], 1);
    assert_eq!(body["status"]["state"], "playing");

    // Single-track queue with repeat: "one" -> POST /api/player/next restarts track 1.
    let (status, _) = call(
        &app,
        post_json(
            "/api/player/queue",
            &json!({
                "tracks": [mk_track("solo", 90_000)],
                "play_now": true,
                "repeat": "one"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, bytes) = call(
        &app,
        post_json("/api/player/seek", &json!({ "position_ms": 45_000 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["position_ms"], 45_000);

    let (status, bytes) = call(&app, post_json("/api/player/next", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["current_track"]["id"], "solo");
    assert_eq!(body["position_ms"], 0);
    assert_eq!(body["queue"]["current_index"], 0);
    assert_eq!(body["status"]["state"], "playing");
}

// ---------------------------------------------------------------------------------------
// Track waveform endpoint & waveform_fx_mode settings
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn track_waveform_requires_auth() {
    let app = app();

    let (status, bytes) = call(&app, get("/api/tracks/demo/waveform")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(&bytes[..], br#"{"error":"unauthorized"}"#);
}

#[tokio::test]
async fn track_waveform_known_local_and_missing_contract() {
    let app = app();

    let response = call_full(&app, get_auth("/api/tracks/t1/waveform")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body reads");
    let update: rytm_core::WaveformUpdate =
        serde_json::from_slice(&bytes).expect("valid WaveformUpdate json");
    assert_eq!(update.track_id, "t1");
    assert_eq!(update.map.version, rytm_core::WAVEFORM_VERSION);
    assert_eq!(update.map.duration_ms, 184_000);
    assert_eq!(update.map.covered_ms, 184_000);
    assert!(update.map.is_complete);
    assert_eq!(update.map.peaks.len(), 120);
    assert_eq!(update.map.low.len(), 120);
    assert_eq!(update.map.mid.len(), 120);
    assert_eq!(update.map.high.len(), 120);
    assert_eq!(update.map.vocal.len(), 120);
    assert_eq!(update.map.bpm, Some(128.0));
    assert!(!update.map.beat_times_ms.is_empty());
    assert!(
        update
            .map
            .beat_times_ms
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
    let kinds: Vec<rytm_core::WaveformSectionKind> =
        update.map.sections.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            rytm_core::WaveformSectionKind::Intro,
            rytm_core::WaveformSectionKind::Verse,
            rytm_core::WaveformSectionKind::Chorus,
            rytm_core::WaveformSectionKind::Drop,
            rytm_core::WaveformSectionKind::Outro,
        ]
    );
    assert!(update.map.peak_drop_ms.is_some_and(|ms| ms <= update.map.duration_ms));
    assert!(update.map.climax_ms.is_some_and(|ms| ms <= update.map.duration_ms));
    assert!(
        update
            .map
            .dynamic_range_db
            .is_some_and(|db| db.is_finite() && (0.0..=60.0).contains(&db))
    );

    let (_, repeat_bytes) = call(&app, get_auth("/api/tracks/t1/waveform")).await;
    let repeat_update: rytm_core::WaveformUpdate =
        serde_json::from_slice(&repeat_bytes).expect("deterministic repeat json");
    assert_eq!(repeat_update, update);

    let local_res = call_full(&app, get_auth("/api/tracks/local:sample_1.wav/waveform")).await;
    assert_eq!(local_res.status(), StatusCode::OK);
    assert_eq!(
        local_res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let local_bytes = axum::body::to_bytes(local_res.into_body(), 1 << 20)
        .await
        .expect("local body reads");
    let local_update: rytm_core::WaveformUpdate =
        serde_json::from_slice(&local_bytes).expect("valid local WaveformUpdate");
    assert_eq!(local_update.track_id, "local:sample_1.wav");
    assert_eq!(local_update.map.peaks.len(), 120);
    assert_eq!(local_update.map.bpm, Some(128.0));

    let missing_res = call_full(&app, get_auth("/api/tracks/missing-track/waveform")).await;
    assert_eq!(missing_res.status(), StatusCode::OK);
    assert_eq!(
        missing_res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let missing_bytes = axum::body::to_bytes(missing_res.into_body(), 1 << 20)
        .await
        .expect("missing body reads");
    assert_eq!(json_body(&missing_bytes), Value::Null);
}

#[tokio::test]
async fn track_waveform_rejects_malformed_ids() {
    let app = app();
    let oversized = format!("/api/tracks/{}/waveform", "a".repeat(129));

    for uri in [
        "/api/tracks/../waveform",
        "/api/tracks/a..b/waveform",
        "/api/tracks/bad%0Aid/waveform",
        "/api/tracks/bad%20id/waveform",
        "/api/tracks/bad%2Fid/waveform",
        "/api/tracks/bad%5Cid/waveform",
        oversized.as_str(),
    ] {
        let (status, bytes) = call(&app, get_auth(uri)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "expected 400 for {uri}");
        assert!(
            json_body(&bytes)["error"]
                .as_str()
                .unwrap_or_default()
                .contains("invalid track id"),
            "unexpected error body for {uri}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[tokio::test]
async fn settings_roundtrip_waveform_fx_mode() {
    let app = app();

    let (status, bytes) = call(&app, get_auth("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["waveform_fx_mode"], "dynamic");

    for (mode, expected) in [
        (rytm_core::WaveformFxMode::Subtle, "subtle"),
        (rytm_core::WaveformFxMode::Off, "off"),
        (rytm_core::WaveformFxMode::Dynamic, "dynamic"),
    ] {
        let cfg = rytm_core::AppConfig {
            waveform_fx_mode: mode,
            ..Default::default()
        };
        let (status, bytes) = call(
            &app,
            put_json("/api/settings", &serde_json::to_value(&cfg).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_body(&bytes)["waveform_fx_mode"], expected);

        let (status, bytes) = call(&app, get_auth("/api/settings")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_body(&bytes)["waveform_fx_mode"], expected);
    }
}

#[tokio::test]
async fn hidden_recommendations_filter_only_home_and_discovery_and_notify_once_per_change() {
    let (tx, mut rx) = tokio::sync::broadcast::channel(8);
    let mut mock = MockBackend::new(test_cache_dir("recommendations"));
    mock.events = Some(tx);
    let app = app_with(Arc::new(mock));
    let path = "/api/music/hidden";
    let (_, before) = call(&app, get_auth("/api/music/home")).await;
    let before = json_body(&before);
    let item = &before["quick_picks"][1];
    let track = json!({"id": item["id"], "title": item["title"], "artist": item["artist"]});
    let hide = json!({"track":track,"hidden":true});
    for _ in 0..2 {
        let (status, body) = call(&app, put_json(path, &hide)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json_body(&body), json!({"ok":true}));
    }
    let event = serde_json::to_value(rx.try_recv().unwrap()).unwrap();
    assert_eq!(
        event,
        json!({"type":"recommendation_changed","payload":hide})
    );
    assert!(rx.try_recv().is_err());
    let (_, list) = call(&app, get_auth(path)).await;
    assert_eq!(json_body(&list), json!([track]));
    let (_, home) = call(&app, get_auth("/api/music/home")).await;
    let home = json_body(&home);
    assert_eq!(home["quick_picks"].as_array().unwrap().len(), 2);
    assert!(
        home["sections"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"] != item["id"])
    );
    assert_eq!(home["featured_playlists"], before["featured_playlists"]);
    let (_, discover) = call(&app, get_auth("/api/music/discover?mode=radar")).await;
    assert!(
        json_body(&discover)["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["track"]["id"] != item["id"])
    );
    let (_, search) = call(&app, get_auth("/api/music/search?q=glass&filter=all")).await;
    assert_eq!(json_body(&search)["tracks"][0]["id"], item["id"]);
    let show = json!({"track":{"id":item["id"]},"hidden":false});
    let (status, _) = call(&app, put_json(path, &show)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(matches!(
        rx.try_recv(),
        Ok(WsEvent::RecommendationChanged { hidden: false, .. })
    ));
    let (_, home) = call(&app, get_auth("/api/music/home")).await;
    assert_eq!(json_body(&home), before);
    let (_, discover) = call(&app, get_auth("/api/music/discover?mode=radar")).await;
    assert!(
        json_body(&discover)["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["track"]["id"] == item["id"])
    );
}

#[tokio::test]
async fn hidden_recommendations_reject_unauthenticated_requests_and_bad_ids() {
    let app = app();
    let path = "/api/music/hidden";
    let body = json!({"track":{"id":"t1"},"hidden":true});
    let mut req = put_json(path, &body);
    req.headers_mut().remove("x-rytm-token");
    for req in [get(path), req] {
        let (status, _) = call(&app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    for id in [
        "",
        " ",
        "a/b",
        "C:\\track",
        "a\nb",
        "https://invalid.test/",
        &"x".repeat(257),
    ] {
        let req = json!({"track":{"id":id},"hidden":true});
        let (status, _) = call(&app, put_json(path, &req)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let extra = json!({"track":{"id":"abc","local_path":"private"},"hidden":true});
    let (status, _) = call(&app, put_json(path, &extra)).await;
    assert!(status.is_client_error());
    let (_, list) = call(&app, get_auth(path)).await;
    assert_eq!(json_body(&list), json!([]));
}

#[tokio::test]
async fn lyrics_instrumental_override_and_refresh_round_trip() {
    let app = app();
    let (status, bytes) = call(
        &app,
        put_json(
            "/api/lyrics/t1/instrumental",
            &json!({"instrumental": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["source"], "user:instrumental");
    let (_, bytes) = call(&app, get_auth("/api/lyrics/t1")).await;
    assert_eq!(json_body(&bytes)["instrumental"], true);
    let (status, bytes) = call(
        &app,
        get_auth("/api/lyrics/t1?refresh=true&title=Refreshed"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["instrumental"], false);
    assert!(
        json_body(&bytes)["plain"]
            .as_str()
            .unwrap()
            .contains("Refreshed")
    );
    let (status, bytes) = call(
        &app,
        put_json(
            "/api/lyrics/t1/instrumental",
            &json!({"instrumental": false}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["instrumental"], false);
}

#[tokio::test]
async fn chord_chart_route_returns_chart_and_disables_http_caching() {
    let app = app();
    let response = call_full(&app, get_auth("/api/tracks/t1/chord-chart?transcribe=true")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let chart = json_body(&bytes);
    assert_eq!(chart["track_id"], "t1");
    assert_eq!(chart["stage"], "ready");
    assert_eq!(chart["chart"]["chords"][0]["label"], "Am7");
    let (status, _) = call(&app, get_auth("/api/tracks/a..b/chord-chart")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sheetsage_routes_start_and_stop_with_youtube_disabled() {
    let app = app();
    let (_, bytes) = call(&app, get_auth("/api/settings")).await;
    let mut config = json_body(&bytes);
    config["youtube_axis_enabled"] = json!(false);
    assert_eq!(
        call(&app, put_json("/api/settings", &config)).await.0,
        StatusCode::OK
    );
    let (status, bytes) = call(&app, get_auth("/api/sheetsage/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["installed"], true);
    assert_eq!(json_body(&bytes)["running"], false);
    let (status, bytes) = call(&app, post_json("/api/sheetsage/start", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["running"], true);
    let (status, bytes) = call(&app, post_json("/api/sheetsage/stop", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["running"], false);
}

#[tokio::test]
async fn hardware_diagnosis_route_returns_devices_and_recommendations() {
    let app = app();
    let (status, bytes) = call(&app, get_auth("/api/system/hardware")).await;
    assert_eq!(status, StatusCode::OK);
    let report = json_body(&bytes);
    assert_eq!(report["active_audio_device"]["id"], "wasapi-dac");
    assert_eq!(report["recommended_audio_profile"], "bit_perfect");
    assert_eq!(report["recommended_sheetsage_tier"], "cpu");
    assert_eq!(report["recommended_sheetsage_threads"], 4);
    assert_eq!(report["sheetsage_status"]["install_hint"], report["sheetsage_install_commands"]["cpu"]);
    let request = Request::builder().uri("/api/system/hardware").body(Body::empty()).unwrap();
    assert_eq!(call(&app, request).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn hardware_setup_route_dismisses_and_applies_profiles_and_sheetsage_options() {
    let app = app();
    let (_, bytes) = call(&app, get_auth("/api/settings")).await;
    let mut original = json_body(&bytes);
    assert_eq!(original["hardware_setup_completed"], true);
    original["hardware_setup_completed"] = json!(false);
    assert_eq!(call(&app, put_json("/api/settings", &original)).await.0, StatusCode::OK);

    let path = "/api/system/hardware/apply";
    for invalid in [
        json!({"audio_profile": "invalid"}),
        json!({"sheetsage_tier": "invalid"}),
    ] {
        assert!(call(&app, post_json(path, &invalid)).await.0.is_client_error());
    }
    let (status, bytes) = call(&app, post_json(path, &json!({
        "dismiss_only": true, "audio_profile": "bit_perfect", "enable_sheetsage": true
    }))).await;
    assert_eq!(status, StatusCode::OK);
    original["hardware_setup_completed"] = json!(true);
    assert_eq!(json_body(&bytes), original);

    let (status, bytes) = call(&app, post_json(path, &json!({
        "audio_profile": "bit_perfect", "set_audio_output_device": true,
        "audio_output_device": "wasapi-dac", "enable_sheetsage": true,
        "sheetsage_tier": "cuda128", "sheetsage_idle_unload_secs": 5
    }))).await;
    assert_eq!(status, StatusCode::OK);
    let config = json_body(&bytes);
    assert_eq!(config["audio_profile"], "bit_perfect");
    assert_eq!(config["audio_output_device"], "wasapi-dac");
    assert_eq!(config["wasapi_exclusive"], true);
    assert_eq!(config["eq"]["pure_direct"], true);
    assert_eq!(config["sheetsage"]["enabled"], true);
    assert_eq!(config["sheetsage"]["preferred_tier"], "cuda128");
    assert_eq!(config["sheetsage"]["idle_unload_secs"], 60);

    let (_, bytes) = call(&app, get_auth("/api/system/hardware")).await;
    assert_eq!(json_body(&bytes)["recommended_audio_profile"], "bit_perfect");

    let (status, bytes) = call(&app, post_json(path, &json!({
        "audio_profile": "wireless_safe", "set_audio_output_device": true,
        "audio_output_device": null, "enable_sheetsage": true,
        "sheetsage_tier": "skip_lightweight", "sheetsage_idle_unload_secs": 0
    }))).await;
    assert_eq!(status, StatusCode::OK);
    let config = json_body(&bytes);
    assert_eq!(config["audio_profile"], "wireless_safe");
    assert_eq!(config["audio_output_device"], Value::Null);
    assert_eq!(config["wasapi_exclusive"], false);
    assert_eq!(config["bluetooth_music_mode"], true);
    assert_eq!(config["eq"]["pure_direct"], false);
    assert_eq!(config["eq"]["loudness_norm"], true);
    assert_eq!(config["sheetsage"]["enabled"], false);
    assert_eq!(config["sheetsage"]["preferred_tier"], "skip_lightweight");
    assert_eq!(config["sheetsage"]["idle_unload_secs"], 0);
}
