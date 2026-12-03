//! `rytm-server` — the local loopback HTTP + WebSocket server for RustYouTubeMusic (`rytm`).
//!
//! It exposes the REST/WS contract documented in `docs/API_CONTRACT.md` on top of a pluggable
//! [`RytmBackend`]. During Wave 1 the backend is the in-memory [`MockBackend`]; in Wave 2 the
//! desktop integrator (`neon-desktop-integrator`) wires `rytm_innertube`, `rytm_audio`,
//! `rytm_db` and `rytm_services` behind the same trait without touching this crate.
//!
//! ```ignore
//! let state = ServerState::new(Arc::new(real_backend), session_token);
//! let (port, task) = start_server(Arc::new(state), 0).await?;
//! ```

pub mod auth;
pub mod backend;
pub mod mock;
pub mod proxy;
pub mod routes;
pub mod ws;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use tokio::task::JoinHandle;

pub use backend::{
    BackendError, BackendResult, BoxedFut, EnqueueRequest, ExportFormat, PlayRequest, RytmBackend,
    SpectrumFrame, StreamResolution,
};
pub use mock::MockBackend;
pub use ws::{WsBroadcaster, SPECTRUM_INTERVAL};

/// Factory for static UI assets. Given a path such as `"index.html"` or `"js/api.js"` it
/// returns the asset bytes plus a full `Content-Type` value, or `None` when unknown.
pub type StaticAssetFn = Arc<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

/// A [`StaticAssetFn`] that serves nothing (placeholder until the UI shell is embedded).
pub fn noop_assets() -> StaticAssetFn {
    Arc::new(|_| None)
}

/// Errors produced by [`start_server`].
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// The TCP listener could not be bound.
    #[error("failed to bind 127.0.0.1 listener: {0}")]
    Bind(#[from] std::io::Error),
}

/// Result alias for [`start_server`].
pub type ServerResult<T> = Result<T, ServerError>;

/// Shared state handed to every route, the auth middleware and the WebSocket sessions.
pub struct ServerState {
    /// Backend implementation (mock during Wave 1, real engine wiring in Wave 2).
    pub backend: Arc<dyn RytmBackend>,
    /// Session token required on every `/api/*` and `/ws` request.
    pub token: String,
    /// Broadcast hub pushing `WsEvent`s to `/ws` clients.
    pub ws: WsBroadcaster,
    /// HTTP client used by the streaming proxy for upstream media fetches.
    pub http: reqwest::Client,
    /// Static UI asset provider for `/` and `/styles/*`, `/js/*`, `/assets/*`.
    pub static_assets: StaticAssetFn,
}

impl ServerState {
    /// Create a state with a default HTTP client and no static assets.
    pub fn new(backend: Arc<dyn RytmBackend>, token: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            backend,
            token: token.into(),
            ws: WsBroadcaster::new(),
            http,
            static_assets: noop_assets(),
        }
    }

    /// Override the static asset provider.
    pub fn with_static_assets(mut self, assets: StaticAssetFn) -> Self {
        self.static_assets = assets;
        self
    }

    /// Override the upstream HTTP client (useful for tests).
    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }
}

/// Build the full application router: authenticated `/api/*` + `/ws`, plus unauthenticated
/// static UI routes (`/` and the asset catch-all).
pub fn build_router(state: Arc<ServerState>) -> Router {
    let api = routes::api_router().layer(axum::middleware::from_fn_with_state(
        state.clone(),
        auth::auth_middleware,
    ));
    let ws_router = Router::new()
        .route("/ws", get(ws::ws_handler))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_middleware,
        ));
    let assets = Router::new()
        .route("/", get(routes::index))
        .route("/{*path}", get(routes::static_asset));

    api.merge(ws_router)
        .merge(assets)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

/// Bind `127.0.0.1:<port>` (port `0` picks a free one) and serve the router until the
/// returned [`JoinHandle`] is aborted. Returns the actually bound port.
pub async fn start_server(
    state: Arc<ServerState>,
    port: u16,
) -> ServerResult<(u16, JoinHandle<()>)> {
    let router = build_router(state);
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let bound_port = listener.local_addr()?.port();
    let handle = tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router.into_make_service()).await {
            tracing::error!(error = %err, "rytm server terminated");
        }
    });
    Ok((bound_port, handle))
}
