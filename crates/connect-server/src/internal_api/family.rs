//! Website requests use the configured subject, never a Connect login.
//! Locked nodes require a certificate from the node administrator.
use super::{ApiJson, AppResult, InternalState, ServiceCaller, Shared, identity_path};
use crate::error::Error;
use crate::ops::{
    self,
    family::{self, Site, SiteFamily},
};
use crate::store::{AuditActor, products};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::family::{Claim, InviteCode, InviteRequest};
use palveni_connect_proto::time::unix_now;
use serde::Deserialize;
use std::sync::Arc;

pub fn routes() -> Router<Arc<InternalState>> {
    Router::new()
        .nest(
            "/internal/v1/family/{provider}/{subject}",
            Router::new()
                .route("/", get(view))
                .route("/claim", post(claim))
                .route("/{account}", delete(unlink))
                .route("/{account}/enroll", post(enroll))
                .route("/{account}/invites", post(create))
                .route("/{account}/invites/{id}", delete(cancel))
                .route("/{account}/invites/{id}/approve", post(approve))
                .route("/{account}/shares/{id}", delete(revoke)),
        )
        .route(
            "/internal/v1/identities/{provider}/{subject}/apps/{app}",
            put(set_product),
        )
}

fn site(
    state: &InternalState,
    caller: ServiceCaller,
    provider: String,
    subject: String,
) -> AppResult<Site> {
    let (provider, subject) = identity_path(state, Ok(Path((provider, subject))))?;
    Ok(Site {
        provider: provider.id,
        subject,
        actor: caller.audit_label(),
    })
}

async fn view(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s)): Path<(String, String)>,
) -> AppResult<Json<SiteFamily>> {
    let site = site(&state, caller, p, s)?;
    Ok(Json(
        state.store.call(move |c| site.get(c, unix_now())).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SiteClaim {
    code: String,
    display_name: String,
}

async fn claim(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s)): Path<(String, String)>,
    ApiJson(request): ApiJson<SiteClaim>,
) -> AppResult<Json<Claim>> {
    let site = site(&state, caller, p, s)?;
    state.family_codes.attempt(&site.subject)?;
    Ok(Json(
        state
            .store
            .call(move |c| site.claim(c, &request.code, &request.display_name, unix_now()))
            .await?,
    ))
}

type OwnerPath = Path<(String, String, String)>;
type ResourcePath = Path<(String, String, String, String)>;

async fn unlink(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, id)): OwnerPath,
) -> AppResult<StatusCode> {
    let site = site(&state, caller, p, s)?;
    state
        .store
        .call(move |c| {
            let tx = c.transaction()?;
            let (owner, direct) = site.owner(&tx, &id)?;
            if direct {
                return Err(Error::forbidden("this account uses site sign-in"));
            }
            family::unlink(&tx, &owner, site.actor(), unix_now())?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, id)): OwnerPath,
    ApiJson(request): ApiJson<InviteRequest>,
) -> AppResult<Json<InviteCode>> {
    let site = site(&state, caller, p, s)?;
    state.family_codes.attempt(&site.subject)?;
    let code = state
        .store
        .call(move |c| {
            let tx = c.transaction()?;
            let (owner, _) = site.owner(&tx, &id)?;
            let code = family::create(&tx, &owner, site.actor(), &request, unix_now())?;
            tx.commit()?;
            Ok(code)
        })
        .await?;
    Ok(Json(code))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {}

async fn approve(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, account, id)): ResourcePath,
    ApiJson(_): ApiJson<Confirmation>,
) -> AppResult<StatusCode> {
    let site = site(&state, caller, p, s)?;
    state
        .store
        .call(move |c| site.approve(c, &account, &id, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, account, id)): ResourcePath,
) -> AppResult<StatusCode> {
    let site = site(&state, caller, p, s)?;
    state
        .store
        .call(move |c| {
            let tx = c.transaction()?;
            let (owner, _) = site.owner(&tx, &account)?;
            family::cancel(&tx, &owner, site.actor(), &id, unix_now())?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, account, id)): ResourcePath,
) -> AppResult<StatusCode> {
    let site = site(&state, caller, p, s)?;
    state
        .store
        .call(move |c| {
            let tx = c.transaction()?;
            let (member, _) = site.owner(&tx, &account)?;
            ops::remove_share_by(&tx, &member, site.actor(), &id, unix_now())?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    code: String,
}

async fn enroll(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, account)): OwnerPath,
    ApiJson(request): ApiJson<Enrollment>,
) -> AppResult<Json<Claim>> {
    let site = site(&state, caller, p, s)?;
    state.family_codes.attempt(&site.subject)?;
    let Some(code @ EnrollCode::Full(_)) = EnrollCode::parse(&request.code) else {
        return Err(Error::NotFound.into());
    };
    let id = state
        .store
        .call(move |c| {
            let tx = c.transaction()?;
            let (owner, _) = site.owner(&tx, &account)?;
            let device = ops::approve_enrollment(&tx, &owner, site.actor(), code, "", unix_now())?;
            tx.commit()?;
            Ok(device.id)
        })
        .await?;
    Ok(Json(Claim { id }))
}

async fn set_product(
    State(state): Shared,
    caller: ServiceCaller,
    Path((p, s, app)): OwnerPath,
    ApiJson(access): ApiJson<products::Access>,
) -> AppResult<StatusCode> {
    let (provider, subject) = identity_path(&state, Ok(Path((p, s))))?;
    let actor = caller.audit_label();
    state
        .store
        .call(move |c| {
            products::set(
                c,
                AuditActor::Service(&actor),
                &provider.id,
                &subject,
                &app,
                &access,
                unix_now(),
            )
        })
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}
