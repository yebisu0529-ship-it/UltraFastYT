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
    build_router(Arc::new(ServerState::new(mock, TOKEN)))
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
        album: None,
        album_id: None,
        duration_ms,
        thumbnail_url: String::new(),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: MediaSource::YouTubeMusic,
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
    assert_eq!(body["version"], "0.1.0");
    assert!(body["ram_mb"].as_f64().unwrap() > 0.0);
    assert_eq!(body["rustyoutube_compiled"], true);
    assert_eq!(body["youtube_axis_enabled"], true);
    assert_eq!(body["axis"], "music");
    assert_eq!(body["audio_engine"], "rust-cpal-symphonia");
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
    assert_eq!(json_body(&bytes)["theme"], "obsidian-vinyl");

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

    let (status, bytes) = call(&app, get_auth("/api/youtube/search?q=ambient")).await;
    assert_eq!(status, StatusCode::OK);
    let body = json_body(&bytes);
    assert_eq!(body["query"], "ambient");
    let all = body["items"].as_array().unwrap().len();

    let (_, bytes) = call(&app, get_auth("/api/youtube/search?q=ambient&hide_shorts=true")).await;
    let filtered = json_body(&bytes);
    let items = filtered["items"].as_array().unwrap();
    assert!(items.len() < all);
    assert!(items.iter().all(|item| item["is_short"] == false));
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
        "audio/mp4"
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
        "video/mp4"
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
