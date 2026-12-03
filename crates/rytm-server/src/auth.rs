//! Token authentication middleware for every `/api/*` route and `/ws`.
//!
//! The session token must be supplied either as the `X-Rytm-Token` header or as a `?token=`
//! query parameter (browser `WebSocket`s and `<audio>`/`<video>` tags cannot set headers).
//! Anything else gets `401 {"error":"unauthorized"}` exactly as specified by
//! `docs/API_CONTRACT.md`. Static UI routes are registered outside this layer so the
//! initial HTML can bootstrap.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::ServerState;

/// Header carrying the session token.
pub const TOKEN_HEADER: &str = "x-rytm-token";

/// Axum middleware enforcing the session token.
pub async fn auth_middleware(
    State(state): State<Arc<ServerState>>,
    req: Request,
    next: Next,
) -> Response {
    let provided = req
        .headers()
        .get(TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .or_else(|| token_from_query(req.uri()));

    if provided.as_deref() == Some(state.token.as_str()) {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response()
    }
}

/// Extract `?token=...` from a request URI, percent-decoded. First occurrence wins.
pub fn token_from_query(uri: &Uri) -> Option<String> {
    let query = uri.query()?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        if key != "token" {
            return None;
        }
        urlencoding::decode(value).ok().map(|decoded| decoded.into_owned())
    })
}
