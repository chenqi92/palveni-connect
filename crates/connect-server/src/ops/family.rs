//! Claiming a code only requests access. Approval rechecks both accounts,
//! the device, current service list and the exact scope the owner selected.
use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::api::{DeviceKind, ServiceInfo, ShareView};
use palveni_connect_proto::cert::verify_certificate;
use palveni_connect_proto::family::{
    Approval, Claim, ClaimRequest, Family, InviteCode, InviteKind, InviteRequest, NodeInvitation,
    PendingInvite,
};
use rusqlite::Connection;
use serde::Serialize;

pub mod access;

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
    if owner.device_test {
        return Err(Error::forbidden(
            "device test accounts can only join invitations",
        ));
    }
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

fn invitation(c: &Connection, owner: &str, id: &str, now: u64) -> Result<db::Invitation> {
    db::pending(c, owner, now)?
        .into_iter()
        .find(|i| i.view.id == id)
        .ok_or(Error::NotFound)
}

/// The device confirms its own website pairing. Guest access is decided separately.
pub fn approve_pairing(
    c: &mut Connection,
    user: &User,
    id: &str,
    request: &Approval,
    now: u64,
) -> Result<()> {
    let tx = c.transaction()?;
    let owner = active(&tx, &user.id)?;
    let invite = invitation(&tx, &owner.id, id, now)?;
    if invite.view.kind != InviteKind::Web
        || request.certificate.is_some()
        || owner.is_admin
        || owner.device_test
    {
        return Err(Error::NotFound);
    }
    let (provider, subject) = invite.site.ok_or(Error::NotFound)?;
    if identities::user_for(&tx, &provider, &subject)?.as_deref() == Some(&owner.id) {
        return Err(Error::Conflict(
            "the website already signs into this account".into(),
        ));
    }
    db::bind(&tx, &owner.id, &provider, &subject)?;
    audit(&tx, now, Some(&owner.id), "family.pair", id)?;
    tx.commit()?;
    Ok(())
}

pub fn node_requests(c: &Connection, node: &Device, now: u64) -> Result<Vec<NodeInvitation>> {
    let node = owned_node(c, &active(c, &node.user_id)?, &node.id)?;
    Ok(db::pending(c, &node.user_id, now)?
        .into_iter()
        .filter_map(|invite| {
            let v = invite.view;
            if v.node_id.as_deref() != Some(&node.id)
                || v.kind == InviteKind::Web
                || v.access_until.is_some_and(|end| end <= now + 1)
                || check_services(&node, &v.services).is_err()
            {
                return None;
            }
            Some(NodeInvitation {
                id: v.id,
                device_key: v.device_key?,
                device_name: v.device_name?,
                claimant: v.claimant?,
                app: v.app,
                services: v.services,
                expires_at: v.expires_at,
                access_until: v.access_until,
            })
        })
        .collect())
}

pub fn approve_on_node(
    c: &mut Connection,
    node: &Device,
    id: &str,
    approval: &Approval,
    now: u64,
) -> Result<()> {
    let tx = c.transaction()?;
    let owner = active(&tx, &node.user_id)?;
    let proof = approval
        .certificate
        .as_deref()
        .ok_or_else(|| Error::invalid("a certificate from the node owner is required"))?;
    let actor = format!("node:{}", node.id);
    approve_member(
        &tx,
        &owner,
        id,
        Some((&node.id, proof)),
        AuditActor::Service(&actor),
        now,
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn approve_member(
    tx: &Connection,
    owner: &User,
    id: &str,
    signed: Option<(&str, &str)>,
    actor: AuditActor<'_>,
    now: u64,
) -> Result<()> {
    let invite = invitation(tx, &owner.id, id, now)?;
    let view = invite.view;
    let node = owned_node(tx, owner, view.node_id.as_deref().ok_or(Error::NotFound)?)?;
    let scope = check_services(&node, &view.services)?;
    let device = devices::by_id(tx, invite.device.as_deref().ok_or(Error::NotFound)?)?
        .filter(|d| !d.is_node() && d.user_id != owner.id && Some(d.endpoint) == view.device_key)
        .ok_or(Error::NotFound)?;
    let grantee = active(tx, &device.user_id)?;
    if grantee.device_test
        && !crate::store::products::allows_relay(tx, &grantee.id, &device.id, now)?
    {
        return Err(Error::NotFound);
    }
    if view.access_until.is_some_and(|t| t <= now + 1) {
        return Err(Error::NotFound);
    }
    let keys = db::lock_keys(tx, &node.id)?.unwrap_or_default();
    if id.starts_with("fa_")
        && signed.is_none()
        && !matches!(actor, AuditActor::Account(Some(who)) if who == owner.id)
    {
        return Err(Error::forbidden("this request requires a node signature"));
    }
    let certificate = match signed {
        None if keys.is_empty() => None,
        None => {
            return Err(Error::Conflict(
                "approve this request on the locked node".into(),
            ));
        }
        Some((node_id, token)) => {
            if node_id != node.id {
                return Err(Error::NotFound);
            }
            let invalid =
                || Error::invalid("certificate does not match the invitation or node lock");
            if token.len() > 4096 || keys.is_empty() {
                return Err(invalid());
            }
            let cert = verify_certificate(token, &keys).map_err(|_| invalid())?;
            cert.check(&device.endpoint, &node.endpoint, now)
                .map_err(|_| invalid())?;
            if cert.nodes != [node.endpoint]
                || cert.services != scope
                || cert.expires_at != view.access_until
            {
                return Err(invalid());
            }
            Some(token)
        }
    };
    let previous = shares::active_for(tx, &node.id, &grantee.id, now)?;
    let share = if let Some(existing) = previous
        && db::restricted(tx, &existing.id)?
    {
        existing.view(&grantee.username)
    } else {
        grant_share(tx, owner, &node, &grantee, &scope, view.access_until, now)?
    };
    db::approve_device(
        tx,
        &share.id,
        &device,
        &scope,
        certificate,
        view.access_until,
        now,
    )?;
    db::record_approval(tx, &device.id, &share.id, id)?;
    db::remove(tx, &owner.id, id)?;
    audit_by(tx, now, actor, "family.approve", id)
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
#[serde(rename_all = "camelCase")]
struct SiteInvite {
    #[serde(flatten)]
    invite: PendingInvite,
    device_fingerprint: Option<String>,
    approval_mode: &'static str,
}

#[derive(Serialize)]
pub struct SiteAccount {
    id: String,
    username: String,
    direct: bool,
    nodes: Vec<SiteNode>,
    invites: Vec<SiteInvite>,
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
    fn require_site_identity(&self) -> Result<()> {
        if crate::store::products::test_app(&self.provider, &self.subject)?.is_some() {
            return Err(Error::forbidden(
                "device tests cannot manage website accounts",
            ));
        }
        Ok(())
    }

    pub fn actor(&self) -> AuditActor<'_> {
        AuditActor::Service(&self.actor)
    }

    pub fn claim(&self, c: &mut Connection, code: &str, name: &str, now: u64) -> Result<Claim> {
        self.require_site_identity()?;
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
        self.require_site_identity()?;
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
        if owner.is_admin || owner.device_test {
            return Err(Error::NotFound);
        }
        Ok((owner, direct))
    }

    pub fn approve(&self, c: &mut Connection, account: &str, id: &str, now: u64) -> Result<()> {
        let tx = c.transaction()?;
        let (owner, _) = self.owner(&tx, account)?;
        approve_member(&tx, &owner, id, None, self.actor(), now)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get(&self, c: &Connection, now: u64) -> Result<SiteFamily> {
        let mut accounts = Vec::new();
        for (id, direct) in self.accounts(c)? {
            let Some(user) =
                users::by_id(c, &id)?.filter(|u| !u.disabled && !u.is_admin && !u.device_test)
            else {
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
                .map(|i| {
                    let mut invite = i.view;
                    let keys = db::lock_keys(c, invite.node_id.as_deref().ok_or(Error::NotFound)?)?;
                    let approval_mode = match keys {
                        None => "unknown",
                        Some(keys) if keys.is_empty() => "website",
                        Some(_) => "node",
                    };
                    let device_fingerprint = invite
                        .device_key
                        .take()
                        .as_ref()
                        .map(palveni_connect_proto::lock::fingerprint);
                    Ok(SiteInvite {
                        invite,
                        device_fingerprint,
                        approval_mode,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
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
