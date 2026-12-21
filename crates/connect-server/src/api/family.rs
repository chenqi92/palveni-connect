use super::{ApiJson, AppResult, AppState, NodeAuth, SessionUser, Shared, client_address};
use crate::ops::family;
use crate::ops::family::access;
use crate::store::AuditActor;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use palveni_connect_proto::family::{
    Approval, Claim, ClaimRequest, Family, InviteCode, InviteRequest, NodeInvitation,
};
use palveni_connect_proto::time::unix_now;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/v1/family", get(view))
        .route("/v1/family/access", get(access_state).post(access_action))
        .route("/v1/family/invites", post(create))
        .route("/v1/family/invites/{id}", delete(cancel))
        .route("/v1/family/invites/{id}/approve", post(approve))
        .route("/v1/family/claim", post(claim))
        .route("/v1/family/web", delete(unlink))
        .route("/v1/node/family/invites", get(node_requests))
        .route("/v1/node/family/invites/{id}/approve", post(node_approve))
        .layer(axum::middleware::map_response(
            |mut result: axum::response::Response| async move {
                result.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                result
            },
        ))
}

async fn access_state(
    State(state): Shared,
    SessionUser(user): SessionUser,
    headers: HeaderMap,
) -> AppResult<Json<access::State>> {
    let token = super::bearer(&headers, "pcs_")
        .ok_or(crate::error::Error::Unauthorized)?
        .to_owned();
    Ok(Json(
        state
            .store
            .call(move |c| access::state(c, &user, &token, unix_now()))
            .await?,
    ))
}

async fn access_action(
    State(state): Shared,
    SessionUser(user): SessionUser,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(action): ApiJson<access::Action>,
) -> AppResult<Json<access::Reply>> {
    let token = super::bearer(&headers, "pcs_")
        .ok_or(crate::error::Error::Unauthorized)?
        .to_owned();
    let address = client_address(&state, &headers, peer);
    let claim = matches!(action, access::Action::Claim { .. });
    if claim {
        state.address_limiter.attempt(&address)?;
        state.code_limiter.attempt(&format!("claim:{}", user.id))?;
        state.global_code_limiter.attempt("family")?;
    } else if matches!(
        action,
        access::Action::Personal { .. } | access::Action::Guest { .. }
    ) {
        state.code_limiter.attempt(&format!("create:{}", user.id))?;
    }
    let result = state
        .store
        .call(move |c| access::act(c, &user, &token, action, unix_now()))
        .await?;
    if claim {
        state.address_limiter.refund(&address);
        state.global_code_limiter.refund("family");
    }
    state.access_changed.notify_one();
    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Filter {
    device_id: Option<String>,
}

async fn view(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Query(filter): Query<Filter>,
) -> AppResult<Json<Family>> {
    Ok(Json(
        state
            .store
            .call(move |c| family::get(c, &user, filter.device_id.as_deref(), unix_now()))
            .await?,
    ))
}

async fn create(
    State(state): Shared,
    SessionUser(user): SessionUser,
    ApiJson(body): ApiJson<InviteRequest>,
) -> AppResult<Json<InviteCode>> {
    state.code_limiter.attempt(&format!("create:{}", user.id))?;
    Ok(Json(
        state
            .store
            .call(move |c| {
                let tx = c.transaction()?;
                let result = family::create(
                    &tx,
                    &user,
                    AuditActor::Account(Some(&user.id)),
                    &body,
                    unix_now(),
                )?;
                tx.commit()?;
                Ok(result)
            })
            .await?,
    ))
}

async fn claim(
    State(state): Shared,
    SessionUser(user): SessionUser,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<ClaimRequest>,
) -> AppResult<Json<Claim>> {
    let address = client_address(&state, &headers, peer);
    state.address_limiter.attempt(&address)?;
    state.code_limiter.attempt(&format!("claim:{}", user.id))?;
    state.global_code_limiter.attempt("family")?;
    let result = state
        .store
        .call(move |c| family::claim(c, &user, &body, unix_now()))
        .await?;
    state.address_limiter.refund(&address);
    state.global_code_limiter.refund("family");
    Ok(Json(result))
}

async fn approve(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Approval>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| family::approve_pairing(c, &user, &id, &body, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn node_requests(
    State(state): Shared,
    auth: NodeAuth,
) -> AppResult<Json<Vec<NodeInvitation>>> {
    Ok(Json(
        state
            .store
            .call(move |c| family::node_requests(c, &auth.node, unix_now()))
            .await?,
    ))
}

async fn node_approve(
    State(state): Shared,
    auth: NodeAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Approval>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| family::approve_on_node(c, &auth.node, &id, &body, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| {
            family::cancel(
                c,
                &user,
                AuditActor::Account(Some(&user.id)),
                &id,
                unix_now(),
            )
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink(State(state): Shared, SessionUser(user): SessionUser) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| family::unlink(c, &user, AuditActor::Account(Some(&user.id)), unix_now()))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
