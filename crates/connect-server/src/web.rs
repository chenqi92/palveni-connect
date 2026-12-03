//! The web console at `/admin`. Served only with `[api] web` (which needs
//! `[api] admin`), and then only while the operator has opened it on the
//! server for a while (`crate::ops::web_console`); otherwise these paths do
//! not exist.
//!
//! The console is three static files compiled into the binary. It loads
//! nothing from elsewhere, runs no inline code, and talks only to this API
//! with a bearer token kept in the tab's session storage (no cookies, so no
//! cross-site request forgery). The headers below lock the page down so that
//! even a bug in the console's own code has little room to do harm.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::api::{ApiError, AppState};
use crate::error::Error;

const INDEX: &str = include_str!("../web/index.html");
const STYLES: &str = include_str!("../web/app.css");
const SCRIPT: &str = include_str!("../web/app.js");
const ICON: &str = include_str!("../web/icon.svg");

/// Only this origin, only these files, no framing, no inline code.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; \
     style-src 'self'; img-src 'self' data:; connect-src 'self'; font-src 'self'; \
     frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/admin", get(index))
        .route("/admin/", get(index))
        .route("/admin/app.css", get(styles))
        .route("/admin/app.js", get(script))
        .route("/admin/icon.svg", get(icon))
}

async fn serve(state: &AppState, content_type: &'static str, body: &'static str) -> Response {
    match state.web_console_reachable().await {
        Ok(true) => {}
        Ok(false) => return ApiError(Error::NotFound).into_response(),
        Err(error) => return ApiError(error).into_response(),
    }
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, content_type),
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    response
}

async fn index(State(state): State<Arc<AppState>>) -> Response {
    serve(&state, "text/html; charset=utf-8", INDEX).await
}

async fn styles(State(state): State<Arc<AppState>>) -> Response {
    serve(&state, "text/css; charset=utf-8", STYLES).await
}

async fn script(State(state): State<Arc<AppState>>) -> Response {
    serve(&state, "text/javascript; charset=utf-8", SCRIPT).await
}

async fn icon(State(state): State<Arc<AppState>>) -> Response {
    serve(&state, "image/svg+xml", ICON).await
}
