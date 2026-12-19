//! Claiming a code only requests access. Approval rechecks both accounts,
//! the device, current service list and the exact scope the owner selected.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use palveni_connect_proto::api::{DeviceKind, ServiceInfo, ShareView};
use palveni_connect_proto::cert::{DeviceCertificate, verify_certificate};
use palveni_connect_proto::family::{
    Approval, Claim, ClaimRequest, Family, InviteCode, InviteKind, InviteRequest, PendingInvite,
};
use palveni_connect_proto::{EndpointKey, ServiceScope};
use rusqlite::Connection;
use serde::Serialize;

use super::{ONLINE_WINDOW_SECS, grant_share, owned_node};
use crate::error::{Error, Result};
use crate::store::{
    AuditActor, audit, audit_by,
    devices::{self, Device},
    family as db, identities, shares,
    users::{self, User},
};

fn active(c: &Connection, id: &str) -> Result<User> {
    users::by_id(c, id)?
        .filter(|u| !u.disabled)
        .ok_or(Error::NotFound)
}

fn client(c: &Connection, user: &str, device: &str) -> Result<Device> {
    devices::by_id(c, device)?
        .filter(|d| d.user_id == user && !d.is_node())
        .ok_or(Error::NotFound)
}

fn check_services(node: &Device, services: &[String]) -> Result<ServiceScope> {
    let scope = ServiceScope::only(services.iter().cloned());
    if !scope.is_well_formed()
        || scope.is_all()
        || services.len() != scope.ids().len()
        || services
            .iter()
            .any(|id| !node.services.iter().any(|s| &s.id == id))
    {
        return Err(Error::invalid(
            "select specific services currently available on this node",
        ));
    }
    Ok(scope)
}

pub fn create(
    c: &Connection,
    owner: &User,
    actor: AuditActor<'_>,
    request: &InviteRequest,
    now: u64,
) -> Result<InviteCode> {
    if request
        .access_until
        .is_some_and(|t| t <= now + 1 || t > i64::MAX as u64)
    {
        return Err(Error::invalid("invalid access expiration"));
    }
    let owner = active(c, &owner.id)?;
    match request.kind {
        InviteKind::Web => {
            if !matches!(actor, AuditActor::Account(_))
                || owner.is_admin
                || request.node_id.is_some()
                || !request.services.is_empty()
                || request.access_until.is_some()
            {
                return Err(Error::invalid("website linking is for an app account only"));
            }
            if db::linked(c, &owner.id)? {
                return Err(Error::Conflict("this account is already linked".into()));
            }
        }
        _ => {
            let node = owned_node(
                c,
                &owner,
                request
                    .node_id
                    .as_deref()
                    .ok_or_else(|| Error::invalid("node required"))?,
            )?;
            check_services(&node, &request.services)?;
        }
    }
    let result = db::create(c, &owner.id, request, now)?;
    audit_by(c, now, actor, "family.invite", &result.id)?;
    Ok(result)
}

pub fn claim(c: &mut Connection, user: &User, request: &ClaimRequest, now: u64) -> Result<Claim> {
    let tx = c.transaction()?;
    active(&tx, &user.id)?;
    client(&tx, &user.id, &request.device_id)?;
    let id = db::claim(&tx, &request.code, &request.device_id, now)?;
    audit(&tx, now, Some(&user.id), "family.claim", &id)?;
    tx.commit()?;
    Ok(Claim { id })
}

pub fn cancel(
    c: &Connection,
    owner: &User,
    actor: AuditActor<'_>,
    id: &str,
    now: u64,
) -> Result<()> {
    db::remove(c, &owner.id, id)?;
    audit_by(c, now, actor, "family.cancel", id)
}

pub fn unlink(c: &Connection, owner: &User, actor: AuditActor<'_>, now: u64) -> Result<()> {
    db::unlink(c, &owner.id)?;
    audit_by(c, now, actor, "family.unlink", &owner.id)
}

// Only the node can establish trust in the signer's key. Here we reject
// malformed or overly broad certificates before handing them to a device.
fn check_certificate(
    token: &str,
    device: &EndpointKey,
    node: &EndpointKey,
    scope: &ServiceScope,
    until: Option<u64>,
    now: u64,
) -> Result<()> {
    let invalid = || Error::invalid("certificate does not match the invitation");
    if token.len() > 4096 {
        return Err(invalid());
    }
    let raw = URL_SAFE_NO_PAD
        .decode(token.split('.').nth(1).ok_or_else(invalid)?)
        .map_err(|_| invalid())?;
    let payload: DeviceCertificate = serde_json::from_slice(&raw).map_err(|_| invalid())?;
    let cert = verify_certificate(token, &[payload.signer]).map_err(|_| invalid())?;
    cert.check(device, node, now).map_err(|_| invalid())?;
    if cert.nodes != [*node] || cert.services != *scope || cert.expires_at != until {
        return Err(invalid());
    }
    Ok(())
}

pub fn approve(
    c: &mut Connection,
    user: &User,
    id: &str,
    request: &Approval,
    now: u64,
) -> Result<()> {
    let tx = c.transaction()?;
    let owner = active(&tx, &user.id)?;
    let invite = db::pending(&tx, &owner.id, now)?
        .into_iter()
        .find(|i| i.view.id == id)
        .ok_or(Error::NotFound)?;
    let view = invite.view;
    if view.kind == InviteKind::Web {
        let (provider, subject) = invite.site.ok_or(Error::NotFound)?;
        if request.certificate.is_some() || owner.is_admin {
            return Err(Error::NotFound);
        }
        if identities::user_for(&tx, &provider, &subject)?.as_deref() == Some(&owner.id) {
            return Err(Error::Conflict(
                "the website already signs into this account".into(),
            ));
        }
        db::bind(&tx, &owner.id, &provider, &subject)?;
    } else {
        let node = owned_node(&tx, &owner, view.node_id.as_deref().ok_or(Error::NotFound)?)?;
        let scope = check_services(&node, &view.services)?;
        let device = devices::by_id(&tx, invite.device.as_deref().ok_or(Error::NotFound)?)?
            .filter(|d| !d.is_node() && d.user_id != owner.id)
            .ok_or(Error::NotFound)?;
        let grantee = active(&tx, &device.user_id)?;
        if view.access_until.is_some_and(|t| t <= now + 1) {
            return Err(Error::NotFound);
        }
        if let Some(token) = &request.certificate {
            check_certificate(
                token,
                &device.endpoint,
                &node.endpoint,
                &scope,
                view.access_until,
                now,
            )?;
        }
        let previous = shares::active_for(&tx, &node.id, &grantee.id, now)?;
        let share = if let Some(existing) = previous
            && db::restricted(&tx, &existing.id)?
        {
            existing.view(&grantee.username)
        } else {
            grant_share(&tx, &owner, &node, &grantee, &scope, view.access_until, now)?
        };
        db::approve_device(
            &tx,
            &share.id,
            &device,
            &scope,
            request.certificate.as_deref(),
            view.access_until,
            now,
        )?;
        db::record_approval(&tx, &device.id, &share.id, id)?;
        db::remove(&tx, &owner.id, id)?;
    }
    audit(&tx, now, Some(&owner.id), "family.approve", id)?;
    tx.commit()?;
    Ok(())
}

fn outgoing(c: &Connection, owner: &str, now: u64) -> Result<Vec<ShareView>> {
    let mut result = Vec::new();
    for node in devices::list_by_kind(c, owner, DeviceKind::Node)? {
        for (share, name) in shares::list_for_node(c, &node.id)? {
            if share.is_active(now)
                && let Some(current) = db::visible(c, share, None, now)?
            {
                result.push(current.view(&name));
            }
        }
    }
    Ok(result)
}

pub fn get(c: &Connection, user: &User, device: Option<&str>, now: u64) -> Result<Family> {
    let (certificates, claims) = if let Some(id) = device {
        client(c, &user.id, id)?;
        (db::certificates(c, id, now)?, db::claims(c, id, now)?)
    } else {
        (Vec::new(), Vec::new())
    };
    let mut received = Vec::new();
    for share in shares::active_for_grantee(c, &user.id, now)? {
        if let Some(current) = db::visible(c, share, device, now)? {
            received.push(current.view(&user.username));
        }
    }
    Ok(Family {
        claims,
        invites: db::pending(c, &user.id, now)?
            .into_iter()
            .map(|i| i.view)
            .collect(),
        shares: outgoing(c, &user.id, now)?,
        received,
        web_linked: db::linked(c, &user.id)?,
        certificates,
    })
}

#[derive(Serialize)]
pub struct SiteNode {
    id: String,
    name: String,
    online: bool,
    services: Vec<ServiceInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SiteReceived {
    id: String,
    node_name: String,
    owner_name: String,
    services: ServiceScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
}

fn incoming(c: &Connection, account: &str, now: u64) -> Result<Vec<SiteReceived>> {
    let mut result = Vec::new();
    for share in shares::active_for_grantee(c, account, now)? {
        // Leaving applies to the entire share, including every approved device.
        let Some(current) = db::visible(c, share, None, now)? else {
            continue;
        };
        let node = devices::by_id(c, &current.node_id)?.ok_or(Error::NotFound)?;
        let owner = users::by_id(c, &node.user_id)?.ok_or(Error::NotFound)?;
        result.push(SiteReceived {
            id: current.id,
            node_name: node.name,
            owner_name: owner.username,
            services: current.services,
            expires_at: current.expires_at,
        });
    }
    Ok(result)
}

#[derive(Serialize)]
pub struct SiteAccount {
    id: String,
    username: String,
    direct: bool,
    nodes: Vec<SiteNode>,
    invites: Vec<PendingInvite>,
    shares: Vec<ShareView>,
    received: Vec<SiteReceived>,
    quota: crate::quota::Summary,
}

#[derive(Serialize)]
pub struct SiteFamily {
    pub accounts: Vec<SiteAccount>,
}

pub struct Site {
    pub provider: String,
    pub subject: String,
    pub actor: String,
}

impl Site {
    pub fn actor(&self) -> AuditActor<'_> {
        AuditActor::Service(&self.actor)
    }

    pub fn claim(&self, c: &mut Connection, code: &str, name: &str, now: u64) -> Result<Claim> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(Error::invalid("invalid display name"));
        }
        let tx = c.transaction()?;
        let id = db::claim_site(&tx, code, &self.provider, &self.subject, name, now)?;
        audit_by(&tx, now, self.actor(), "family.site.claim", &id)?;
        tx.commit()?;
        Ok(Claim { id })
    }

    fn accounts(&self, c: &Connection) -> Result<Vec<(String, bool)>> {
        let direct = identities::user_for(c, &self.provider, &self.subject)?;
        let mut result = Vec::new();
        if let Some(id) = &direct {
            result.push((id.clone(), true));
        }
        for id in db::managed(c, &self.provider, &self.subject)? {
            if Some(&id) != direct.as_ref() {
                result.push((id, false));
            }
        }
        Ok(result)
    }

    pub fn owner(&self, c: &Connection, id: &str) -> Result<(User, bool)> {
        let (_, direct) = self
            .accounts(c)?
            .into_iter()
            .find(|(key, _)| key == id)
            .ok_or(Error::NotFound)?;
        let owner = active(c, id)?;
        if owner.is_admin {
            return Err(Error::NotFound);
        }
        Ok((owner, direct))
    }

    pub fn get(&self, c: &Connection, now: u64) -> Result<SiteFamily> {
        let mut accounts = Vec::new();
        for (id, direct) in self.accounts(c)? {
            let Some(user) = users::by_id(c, &id)?.filter(|u| !u.disabled && !u.is_admin) else {
                continue;
            };
            let nodes = devices::list_by_kind(c, &id, DeviceKind::Node)?
                .into_iter()
                .map(|node| SiteNode {
                    id: node.id,
                    name: node.name,
                    online: node
                        .last_seen_at
                        .is_some_and(|t| now.saturating_sub(t) <= ONLINE_WINDOW_SECS),
                    services: node.services,
                })
                .collect();
            let invites = db::pending(c, &id, now)?
                .into_iter()
                .filter(|i| i.view.kind != InviteKind::Web)
                .map(|i| PendingInvite {
                    device_key: None,
                    device_name: None,
                    ..i.view
                })
                .collect();
            accounts.push(SiteAccount {
                username: user.username,
                direct,
                nodes,
                invites,
                shares: outgoing(c, &id, now)?,
                received: incoming(c, &id, now)?,
                quota: crate::quota::summary(c, &id, now)?,
                id,
            });
        }
        Ok(SiteFamily { accounts })
    }
}
