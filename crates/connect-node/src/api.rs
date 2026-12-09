//! The node's management interface: JSON over HTTP, served on this
//! machine's control socket (`paln`, the command line) and, with checks in
//! front, to the web page.
//!
//! Changing the node lock is local access: it is served on the control
//! socket only, never to the web page or through a NAS gateway.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::lock::{check_key_count, normalize_keys};
use palveni_connect_proto::time::unix_now;
use serde::{Deserialize, Serialize};

use crate::host::{HostError, NodeHost};
use crate::lock::LockState;
use crate::services::{NewService, ServicePatch};

/// Who is asking, by how they reached the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The control socket: local access.
    Local,
    /// The web page or a NAS gateway, after their own checks.
    Web,
}

#[derive(Clone)]
pub struct ApiState {
    pub host: NodeHost,
    pub access: Access,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: String,
    pub message: String,
}

pub struct ApiError(pub StatusCode, pub String, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(ApiErrorBody {
                error: self.1,
                message: self.2,
            }),
        )
            .into_response()
    }
}

impl From<HostError> for ApiError {
    fn from(error: HostError) -> Self {
        let status = match error.code() {
            "not_found" => StatusCode::NOT_FOUND,
            "name_taken" | "id_taken" | "already_joined" | "in_node_toml" => StatusCode::CONFLICT,
            "internal" => StatusCode::INTERNAL_SERVER_ERROR,
            "enroll_failed" | "update_failed" => StatusCode::BAD_GATEWAY,
            _ => StatusCode::BAD_REQUEST,
        };
        Self(status, error.code().to_owned(), error.to_string())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal".into(),
            format!("{error:#}"),
        )
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes(state: ApiState) -> Router {
    let mut router = Router::new()
        .route("/v1/status", get(status))
        .route("/v1/services", get(list_services).post(add_service))
        .route(
            "/v1/services/{id}",
            patch(update_service).delete(remove_service),
        )
        .route("/v1/services/probe", post(probe))
        .route("/v1/enroll", post(enroll).delete(cancel_enroll))
        .route("/v1/update", get(update_status))
        .route("/v1/update/check", post(check_update))
        .route("/v1/update/apply", post(apply_update))
        .route("/v1/logs", get(logs));
    router = if state.access == Access::Local {
        router
            .route("/v1/lock", get(lock_status).post(change_lock))
            .route("/v1/update/restart", post(restart_node))
            .route("/v1/web", post(open_web))
            .route("/v1/web/setup-code", post(setup_code))
            .route("/v1/web/reset-password", post(reset_password))
    } else {
        router.route("/v1/lock", get(lock_status))
    };
    router.with_state(Arc::new(state))
}

async fn status(State(state): State<Arc<ApiState>>) -> ApiResult<crate::host::HostStatus> {
    Ok(Json(state.host.status()))
}

async fn list_services(
    State(state): State<Arc<ApiState>>,
) -> ApiResult<Vec<crate::services::ListedService>> {
    Ok(Json(state.host.services()?))
}

async fn add_service(
    State(state): State<Arc<ApiState>>,
    Json(new): Json<NewService>,
) -> ApiResult<crate::services::ManagedService> {
    Ok(Json(state.host.add_service(new)?))
}

async fn update_service(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(patch): Json<ServicePatch>,
) -> ApiResult<crate::services::ManagedService> {
    Ok(Json(state.host.update_service(&id, patch)?))
}

async fn remove_service(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> ApiResult<crate::services::ManagedService> {
    Ok(Json(state.host.remove_service(&id)?))
}

async fn probe(State(state): State<Arc<ApiState>>) -> ApiResult<Vec<crate::probe::Found>> {
    let known: Vec<String> = state
        .host
        .services()?
        .into_iter()
        .map(|listed| listed.target)
        .collect();
    let mut found = crate::probe::probe().await;
    found.retain(|service| !known.contains(&service.target));
    Ok(Json(found))
}

#[derive(Debug, Default, Deserialize)]
pub struct EnrollRequest {
    /// A one-time key from the app; without one, the node shows a code.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollReply {
    pub account: Option<crate::host::AccountView>,
}

async fn enroll(
    State(state): State<Arc<ApiState>>,
    Json(request): Json<EnrollRequest>,
) -> ApiResult<EnrollReply> {
    match request.key.as_deref().map(str::trim) {
        Some(key) if !key.is_empty() => Ok(Json(EnrollReply {
            account: Some(state.host.join_with_key(key).await?),
        })),
        _ => {
            state.host.start_code()?;
            Ok(Json(EnrollReply { account: None }))
        }
    }
}

async fn cancel_enroll(State(state): State<Arc<ApiState>>) -> StatusCode {
    state.host.cancel_code();
    StatusCode::NO_CONTENT
}

#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub limit: Option<usize>,
}

async fn logs(
    State(state): State<Arc<ApiState>>,
    Query(query): Query<LogsQuery>,
) -> ApiResult<Vec<crate::logs::LogLine>> {
    let limit = query.limit.unwrap_or(500).min(crate::logs::TAIL_LINES);
    Ok(Json(state.host.logs().since(query.after, limit)))
}

async fn lock_status(State(state): State<Arc<ApiState>>) -> ApiResult<crate::host::LockView> {
    Ok(Json(state.host.lock_view()))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LockRequest {
    /// Trust exactly these lock keys.
    Set { keys: Vec<EndpointKey> },
    /// Unlock; the owner's app may set a first lock within 30 minutes.
    Reset,
}

/// `palveni-node lock set|reset`, from `paln`: local access only.
async fn change_lock(
    State(state): State<Arc<ApiState>>,
    Json(request): Json<LockRequest>,
) -> ApiResult<crate::host::LockView> {
    let config = state.host.config();
    let path = config.lock_path();
    let stored = LockState::load(&path)?;
    let (mut lock, _) = LockState::reconcile(stored, &config.lock.keys, &[], None)?;
    match request {
        LockRequest::Set { keys } => {
            let keys = normalize_keys(keys);
            check_key_count(&keys).map_err(|error| {
                ApiError(StatusCode::BAD_REQUEST, "invalid".into(), error.to_string())
            })?;
            lock.set_locally(keys);
        }
        LockRequest::Reset => lock.reset(unix_now()),
    }
    lock.save(&path)?;
    Ok(Json(state.host.lock_view()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenWeb {
    /// How long to open the page for (at most four hours); 0 closes it.
    pub open_secs: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebOpened {
    pub open_until: Option<u64>,
}

/// Opens the TCP page for a while, or closes it: local access only.
async fn open_web(
    State(state): State<Arc<ApiState>>,
    Json(request): Json<OpenWeb>,
) -> ApiResult<WebOpened> {
    let open_until = crate::web::open_for(&state.host.config().data_dir, request.open_secs)
        .map_err(|error| {
            ApiError(
                StatusCode::BAD_REQUEST,
                "invalid".into(),
                format!("{error:#}"),
            )
        })?;
    Ok(Json(WebOpened { open_until }))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupCode {
    pub code: String,
    pub expires_at: u64,
}

/// A one-time code for setting the page's password: local access only.
async fn setup_code(State(state): State<Arc<ApiState>>) -> ApiResult<SetupCode> {
    let (code, expires_at) = crate::web::issue_setup_code(&state.host.config().data_dir)?;
    Ok(Json(SetupCode { code, expires_at }))
}

/// Forgets the page's password, ending every session: local access only.
async fn reset_password(State(state): State<Arc<ApiState>>) -> ApiResult<serde_json::Value> {
    crate::web::reset_password(&state.host.config().data_dir)?;
    Ok(Json(serde_json::json!({})))
}

async fn update_status(State(state): State<Arc<ApiState>>) -> ApiResult<crate::update::UpdateView> {
    Ok(Json(state.host.update_view()))
}

async fn check_update(State(state): State<Arc<ApiState>>) -> ApiResult<crate::update::UpdateView> {
    Ok(Json(state.host.check_update().await?))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdateRequest {
    #[serde(default)]
    pub restart: Option<bool>,
}

async fn apply_update(
    State(state): State<Arc<ApiState>>,
    body: Option<Json<ApplyUpdateRequest>>,
) -> ApiResult<crate::update::UpdateView> {
    let restart = body.and_then(|b| b.0.restart).unwrap_or(true);
    let view = state.host.apply_update().await?;
    if restart && view.pending_restart_version.is_some() && state.host.auto_reexec_enabled() {
        let host = state.host.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            host.request_restart();
        });
    }
    Ok(Json(view))
}

async fn restart_node(State(state): State<Arc<ApiState>>) -> ApiResult<serde_json::Value> {
    let host = state.host.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        host.request_restart();
    });
    Ok(Json(serde_json::json!({ "restarting": true })))
}
