//! Operations behind the HTTP API.
//!
//! Each function runs synchronously inside one database transaction and
//! receives the current time, so it can be tested without a server. Password
//! hashing happens before these functions are called.

use palveni_connect_proto::api::{
    DataRelayMode, DeviceKind, DeviceView, EnrollPollResult, EnrollStart, EnrollStarted,
    EnrollStatus, EnrollWithKey, GrantReply, GrantRequest, NodeCredentials, NodeDial, NodeSync,
    NodeSyncReply, NodeView, RegisterDevice, RelayDirectory, RelayInfo, RelayTier, Session,
    Settings, SettingsPatch, ShareRequest, ShareView, UserView,
};
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::grant::GRANT_VERSION;
use palveni_connect_proto::proof::{ProofPurpose, verify_proof};
use palveni_connect_proto::{GrantClaims, SecretIdentity, is_valid_service_id};
use rusqlite::Connection;

use crate::error::{Error, Result};
use crate::policy::{self, NodeAccess};
use crate::store::devices::{self, Device};
use crate::store::users::{self, User};
use crate::store::{
    AuditActor, audit, audit_by, challenges, enroll, new_id, new_secret, revocations, secret_hash,
    sessions, settings, shares,
};

/// Grants live ten minutes; clients renew them on the open tunnel.
pub const GRANT_TTL_SECS: u64 = 600;
/// A node counts as online if it synced within this window.
pub const ONLINE_WINDOW_SECS: u64 = 90;
/// An app device counts as active if it was issued a grant within this
/// window. Open tunnels renew their grant every eight minutes or so.
pub const ACTIVE_WINDOW_SECS: u64 = 15 * 60;
const MAX_SERVICES_PER_NODE: usize = 64;
/// Per account. Caps keep one account from growing the revocation feeds,
/// the relays' admitted population or the database without bound.
pub const MAX_CLIENT_DEVICES: usize = 20;
pub const MAX_NODES: usize = 10;
/// Accounts one node may be shared with.
pub const MAX_SHARES_PER_NODE: usize = 32;

pub fn user_view(settings: &Settings, user: &User) -> UserView {
    UserView {
        id: user.id.clone(),
        username: user.username.clone(),
        is_admin: user.is_admin,
        data_relay: policy::data_relay_entitled(settings, user),
    }
}

pub fn open_session(c: &Connection, user: &User, now: u64) -> Result<Session> {
    let (token, expires_at) = sessions::create(c, &user.id, now)?;
    let settings = settings::load(c)?;
    Ok(Session {
        token,
        expires_at,
        user: user_view(&settings, user),
    })
}

// ---------------------------------------------------------------- devices

/// Registers an app install under `user` after checking its proof of key possession.
pub fn register_device(
    c: &mut Connection,
    user: &User,
    request: &RegisterDevice,
    now: u64,
) -> Result<DeviceView> {
    let tx = c.transaction()?;
    let fresh = challenges::consume(
        &tx,
        &request.challenge,
        ProofPurpose::RegisterDevice,
        Some(&user.id),
        now,
    )?;
    if !fresh
        || !verify_proof(
            &request.endpoint_id,
            ProofPurpose::RegisterDevice,
            &request.challenge,
            &request.signature,
        )
    {
        tx.commit()?;
        return Err(Error::forbidden("the key proof is invalid or expired"));
    }
    // The same install re-registering (for example after reinstalling its
    // account session) keeps its device row.
    if let Some(existing) = devices::by_endpoint(&tx, &request.endpoint_id)? {
        if existing.user_id == user.id && existing.kind == DeviceKind::Client {
            tx.commit()?;
            return Ok(existing.view());
        }
        return Err(Error::Conflict(
            "this endpoint key is already registered".into(),
        ));
    }
    if devices::list_by_kind(&tx, &user.id, DeviceKind::Client)?.len() >= MAX_CLIENT_DEVICES {
        return Err(Error::Conflict(format!(
            "an account can register at most {MAX_CLIENT_DEVICES} devices; remove one first"
        )));
    }
    let device = devices::insert(
        &tx,
        &user.id,
        DeviceKind::Client,
        &request.endpoint_id,
        &request.name,
        request.platform.as_deref(),
        None,
        now,
    )?;
    audit(&tx, now, Some(&user.id), "device.register", &device.id)?;
    tx.commit()?;
    Ok(device.view())
}

pub fn list_devices(c: &Connection, user: &User) -> Result<Vec<DeviceView>> {
    Ok(devices::list_for_user(c, &user.id)?
        .iter()
        .map(Device::view)
        .collect())
}

/// Removes one of the caller's devices and closes the tunnels involving it.
pub fn remove_device(c: &mut Connection, user: &User, device_id: &str, now: u64) -> Result<()> {
    let tx = c.transaction()?;
    let device = devices::by_id(&tx, device_id)?
        .filter(|device| device.user_id == user.id)
        .ok_or(Error::NotFound)?;
    match device.kind {
        DeviceKind::Client => policy::revoke_device_everywhere(&tx, &device, now)?,
        DeviceKind::Node => policy::revoke_all_on_node(&tx, &device, now)?,
    }
    devices::delete(&tx, &device.id)?;
    audit(&tx, now, Some(&user.id), "device.remove", &device.id)?;
    tx.commit()?;
    Ok(())
}

// ------------------------------------------------------------- enrollment

fn check_node_proof(
    c: &Connection,
    endpoint: &palveni_connect_proto::EndpointKey,
    challenge: &str,
    signature: &str,
    now: u64,
) -> Result<()> {
    let fresh = challenges::consume(c, challenge, ProofPurpose::EnrollNode, None, now)?;
    if fresh && verify_proof(endpoint, ProofPurpose::EnrollNode, challenge, signature) {
        Ok(())
    } else {
        Err(Error::forbidden("the key proof is invalid or expired"))
    }
}

fn check_endpoint_free(
    c: &Connection,
    endpoint: &palveni_connect_proto::EndpointKey,
) -> Result<()> {
    if devices::by_endpoint(c, endpoint)?.is_some() {
        Err(Error::Conflict(
            "this endpoint key is already registered".into(),
        ))
    } else {
        Ok(())
    }
}

/// A node starts the code flow from the network `origin_network` (a
/// [`enroll::NetworkKey::tag`] of its address).
pub fn enroll_start(
    c: &mut Connection,
    request: &EnrollStart,
    origin_network: &str,
    now: u64,
) -> Result<EnrollStarted> {
    devices::validate_name(&request.name)?;
    let tx = c.transaction()?;
    let proof = check_node_proof(
        &tx,
        &request.endpoint_id,
        &request.challenge,
        &request.signature,
        now,
    );
    if let Err(error) = proof {
        tx.commit()?;
        return Err(error);
    }
    check_endpoint_free(&tx, &request.endpoint_id)?;
    let started = enroll::insert(
        &tx,
        &request.endpoint_id,
        &request.name,
        request.platform.as_deref(),
        origin_network,
        now,
    )?;
    tx.commit()?;
    Ok(EnrollStarted {
        enroll_id: started.enrollment.id,
        user_code: started.code,
        poll_secret: started.poll_secret,
        expires_at: started.enrollment.expires_at,
        interval_secs: enroll::ENROLL_POLL_INTERVAL_SECS,
    })
}

/// The owner approves a code shown by a node; the node joins their account.
/// `network` is the [`enroll::NetworkKey::tag`] of the approver's address.
///
/// The full code (16 symbols) counts from anywhere. The short code (its
/// first 8) counts only from the network the node started from, and is
/// refused with [`Error::DifferentNetwork`] elsewhere, so that guessing 40
/// bits is not enough to take someone's node from afar. A code that already
/// added its node answers that node again to the same account (a retried
/// request), and [`Error::CodeUsed`] to any other, so its owner learns
/// that someone else got there first. Every other input, including a full
/// code with one symbol wrong, is [`Error::NotFound`].
pub fn enroll_approve(
    c: &mut Connection,
    user: &User,
    user_code: &str,
    network: &str,
    now: u64,
) -> Result<DeviceView> {
    let code = EnrollCode::parse(user_code).ok_or(Error::NotFound)?;
    let tx = c.transaction()?;
    let node = approve_enrollment(
        &tx,
        user,
        AuditActor::Account(Some(&user.id)),
        code,
        network,
        now,
    )?;
    tx.commit()?;
    Ok(node)
}

pub(crate) fn approve_enrollment(
    tx: &Connection,
    user: &User,
    actor: AuditActor<'_>,
    code: EnrollCode,
    network: &str,
    now: u64,
) -> Result<DeviceView> {
    if user.device_test {
        return Err(Error::forbidden("device test accounts cannot enroll nodes"));
    }
    let enrollment = enroll::by_short_code(tx, code.short(), now)?
        .filter(|enrollment| match &code {
            EnrollCode::Short(_) => true,
            EnrollCode::Full(full) => enrollment.full_code_matches(full),
        })
        .ok_or(Error::NotFound)?;
    if enrollment.status != enroll::Status::Pending {
        return approved_before(tx, user, &enrollment);
    }
    if !code.is_full() && !enrollment.started_from(network) {
        return Err(Error::DifferentNetwork);
    }
    check_endpoint_free(tx, &enrollment.endpoint)?;
    check_node_quota(tx, &user.id)?;
    let node = devices::insert(
        tx,
        &user.id,
        DeviceKind::Node,
        &enrollment.endpoint,
        &enrollment.name,
        enrollment.platform.as_deref(),
        None,
        now,
    )?;
    enroll::mark_approved(tx, &enrollment.id, &user.id, &node.id)?;
    audit_by(tx, now, actor, "node.enroll.approve", &node.id)?;
    Ok(node.view())
}

/// A code typed again after it added its node: that node, to the account
/// it joined; [`Error::CodeUsed`] to any other account.
fn approved_before(
    c: &Connection,
    user: &User,
    enrollment: &enroll::Enrollment,
) -> Result<DeviceView> {
    if enrollment.user_id.as_deref() != Some(user.id.as_str()) {
        return Err(Error::CodeUsed);
    }
    // Removed since: the code has nothing left to add.
    enrollment
        .device_id
        .as_deref()
        .map(|id| devices::by_id(c, id))
        .transpose()?
        .flatten()
        .filter(|node| node.is_node() && node.user_id == user.id)
        .map(|node| node.view())
        .ok_or(Error::NotFound)
}

fn check_node_quota(c: &Connection, user_id: &str) -> Result<()> {
    if devices::list_by_kind(c, user_id, DeviceKind::Node)?.len() >= MAX_NODES {
        return Err(Error::Conflict(format!(
            "an account can have at most {MAX_NODES} nodes; remove one first"
        )));
    }
    Ok(())
}

fn issue_node_credentials(
    c: &Connection,
    node: &Device,
    owner: &User,
    server_key: &SecretIdentity,
) -> Result<NodeCredentials> {
    let token = new_secret("pcn")?;
    devices::set_token_hash(c, &node.id, &secret_hash(&token))?;
    Ok(NodeCredentials {
        device_id: node.id.clone(),
        token,
        owner_id: owner.id.clone(),
        owner_name: owner.username.clone(),
        server_key: server_key.public(),
    })
}

/// The node polls with its secret; credentials are handed out exactly once.
pub fn enroll_poll(
    c: &mut Connection,
    server_key: &SecretIdentity,
    enroll_id: &str,
    poll_secret: &str,
    now: u64,
) -> Result<EnrollPollResult> {
    let tx = c.transaction()?;
    let enrollment = enroll::by_id(&tx, enroll_id)?
        .filter(|e| e.poll_secret_hash == secret_hash(poll_secret))
        .ok_or(Error::NotFound)?;
    let result = match enrollment.status {
        enroll::Status::Pending if enrollment.expires_at <= now => EnrollPollResult {
            status: EnrollStatus::Expired,
            credentials: None,
        },
        enroll::Status::Pending => EnrollPollResult {
            status: EnrollStatus::Pending,
            credentials: None,
        },
        enroll::Status::Approved => {
            let node = enrollment
                .device_id
                .as_deref()
                .map(|id| devices::by_id(&tx, id))
                .transpose()?
                .flatten()
                .ok_or(Error::NotFound)?;
            let owner = users::by_id(&tx, &node.user_id)?.ok_or(Error::NotFound)?;
            let credentials = issue_node_credentials(&tx, &node, &owner, server_key)?;
            enroll::mark_claimed(&tx, &enrollment.id)?;
            EnrollPollResult {
                status: EnrollStatus::Approved,
                credentials: Some(credentials),
            }
        }
        // Already delivered; a node that lost them has to enroll again.
        enroll::Status::Claimed => EnrollPollResult {
            status: EnrollStatus::Approved,
            credentials: None,
        },
    };
    tx.commit()?;
    Ok(result)
}

pub fn create_enroll_key(c: &Connection, user: &User, now: u64) -> Result<(String, u64)> {
    if user.device_test {
        return Err(Error::forbidden("device test accounts cannot enroll nodes"));
    }
    let key = enroll::insert_key(c, &user.id, now)?;
    audit(c, now, Some(&user.id), "node.enroll_key.create", "")?;
    Ok(key)
}

/// A headless node enrolls with a one-time key from its owner.
pub fn enroll_with_key(
    c: &mut Connection,
    server_key: &SecretIdentity,
    request: &EnrollWithKey,
    now: u64,
) -> Result<NodeCredentials> {
    devices::validate_name(&request.name)?;
    let tx = c.transaction()?;
    let proof = check_node_proof(
        &tx,
        &request.endpoint_id,
        &request.challenge,
        &request.signature,
        now,
    );
    if let Err(error) = proof {
        tx.commit()?;
        return Err(error);
    }
    check_endpoint_free(&tx, &request.endpoint_id)?;
    let owner = enroll::consume_key(&tx, &request.enroll_key, now)?
        .map(|user_id| users::by_id(&tx, &user_id))
        .transpose()?
        .flatten()
        .filter(|owner| !owner.disabled && !owner.device_test);
    let Some(owner) = owner else {
        tx.commit()?;
        return Err(Error::forbidden("the enrollment key is invalid or expired"));
    };
    check_node_quota(&tx, &owner.id)?;
    let node = devices::insert(
        &tx,
        &owner.id,
        DeviceKind::Node,
        &request.endpoint_id,
        &request.name,
        request.platform.as_deref(),
        None,
        now,
    )?;
    let credentials = issue_node_credentials(&tx, &node, &owner, server_key)?;
    audit(&tx, now, Some(&owner.id), "node.enroll.key", &node.id)?;
    tx.commit()?;
    Ok(credentials)
}

// ------------------------------------------------------------------ nodes

/// Authenticates a node token. A node whose owner is disabled is refused.
pub fn node_for_token(c: &Connection, token: &str) -> Result<Option<(Device, User)>> {
    let Some(node) = devices::node_by_token_hash(c, &secret_hash(token))? else {
        return Ok(None);
    };
    let owner =
        users::by_id(c, &node.user_id)?.filter(|owner| !owner.disabled && !owner.device_test);
    Ok(owner.map(|owner| (node, owner)))
}

/// Checks the services a node reports. Direct addresses, which older nodes
/// still send, are not looked at: they are ignored and never stored.
fn validate_sync(sync: &NodeSync) -> Result<()> {
    if sync.services.len() > MAX_SERVICES_PER_NODE {
        return Err(Error::invalid("too many services"));
    }
    for service in &sync.services {
        if !is_valid_service_id(&service.id)
            || service.name.chars().count() > 64
            || service.kind.chars().count() > 32
        {
            return Err(Error::invalid(format!(
                "service `{}` is not valid",
                service.id.chars().take(40).collect::<String>()
            )));
        }
    }
    Ok(())
}

/// A node reports its home relay and what it offers, and collects
/// revocations. Only the relay is kept of where it is: the control server
/// stores no network address of any node.
pub fn node_sync(
    c: &Connection,
    relays: &RelayDirectory,
    node: &Device,
    owner: &User,
    sync: &NodeSync,
    now: u64,
) -> Result<NodeSyncReply> {
    validate_sync(sync)?;
    // Older nodes have no lock report. An omitted field cannot clear a known lock.
    if let Some(keys) = &sync.lock_keys {
        crate::store::family::record_lock(c, &node.id, keys)?;
    }
    let relay_quota = crate::quota::report(c, &node.id, &owner.id, sync.relay_usage.as_ref(), now)?;
    let settings = settings::load(c)?;
    let current = current_relays(c, relays, &settings, now)?;
    // Only relays this server lists: a node must not make the apps of the
    // people it is shared with dial an arbitrary URL.
    let relay_url = sync.addr.relay_url.as_deref().filter(|url| {
        current
            .signal
            .iter()
            .chain(&current.data)
            .any(|relay| relay.url == *url)
    });
    let allow_backup_relay = current.signal.len() > 1
        && (relay_quota.blocked || !policy::tunnel_may_use_relay(&settings, &current, owner));
    let backup = sync.addr.backup_relay_url.as_deref().filter(|url| {
        allow_backup_relay
            && relay_url.is_some_and(|primary| primary != *url)
            && current.signal.iter().any(|entry| entry.url == *url)
    });
    devices::record_sync(c, &node.id, relay_url, backup, &sync.services, now)?;
    let (revocations, cursor, more) = revocations::since(c, &node.id, sync.revocation_cursor)?;
    Ok(NodeSyncReply {
        allow_backup_relay,
        relay_quota,
        relays: if relay_quota.blocked {
            current.urls(policy::RelayTier::Signal)
        } else {
            policy::home_relays(&settings, &current, owner)
        },
        revocations,
        revocation_cursor: cursor,
        more,
        server_time: now,
    })
}

fn node_view(access: &NodeAccess, now: u64) -> NodeView {
    NodeView {
        id: access.node.id.clone(),
        name: access.node.name.clone(),
        endpoint_id: access.node.endpoint,
        owner_id: access.owner.id.clone(),
        owner_name: access.owner.username.clone(),
        shared: access.shared,
        online: access
            .node
            .last_seen_at
            .is_some_and(|seen| now.saturating_sub(seen) <= ONLINE_WINDOW_SECS),
        last_seen_at: access.node.last_seen_at,
        services: access
            .node
            .services
            .iter()
            .filter(|service| access.scope.allows(&service.id))
            .cloned()
            .collect(),
        scope: access.scope.clone(),
    }
}

pub fn list_nodes(c: &Connection, user: &User, now: u64) -> Result<Vec<NodeView>> {
    list_nodes_for_device(c, user, None, now)
}

pub(crate) fn list_nodes_for_device(
    c: &Connection,
    user: &User,
    device: Option<&str>,
    now: u64,
) -> Result<Vec<NodeView>> {
    Ok(policy::accessible_nodes_for_device(c, user, device, now)?
        .iter()
        .map(|access| node_view(access, now))
        .collect())
}

/// Signs a grant for one of the caller's client devices to reach a node.
pub fn issue_grant(
    c: &Connection,
    server_key: &SecretIdentity,
    relays: &RelayDirectory,
    user: &User,
    node_id: &str,
    request: &GrantRequest,
    now: u64,
) -> Result<GrantReply> {
    issue_session_grant(c, server_key, relays, user, node_id, request, (now, ""))
}

pub(crate) fn issue_session_grant(
    c: &Connection,
    server_key: &SecretIdentity,
    relays: &RelayDirectory,
    user: &User,
    node_id: &str,
    request: &GrantRequest,
    (now, token): (u64, &str),
) -> Result<GrantReply> {
    let device = devices::by_id(c, &request.device_id)?
        .filter(|device| device.user_id == user.id && device.kind == DeviceKind::Client)
        .ok_or(Error::NotFound)?;
    let access = policy::node_access_for_device(c, user, node_id, Some(&device.id), now)?
        .ok_or(Error::NotFound)?;
    let product_end = crate::store::products::authorize(c, &user.id, token, &device.id, now)?;
    if request
        .services
        .as_ref()
        .is_some_and(|scope| !scope.is_well_formed())
    {
        return Err(Error::invalid(
            "services must be [\"*\"] or a list of service ids",
        ));
    }
    let services = access
        .scope
        .narrow(request.services.as_ref())
        .ok_or_else(|| Error::forbidden("the requested services are not shared with you"))?;
    if access.expires_at.is_some_and(|end| end <= now + 1) {
        return Err(Error::NotFound);
    }
    let settings = settings::load(c)?;
    let current = current_relays(c, relays, &settings, now)?;
    let deadline = access
        .expires_at
        .map_or(now + GRANT_TTL_SECS, |end| end.min(now + GRANT_TTL_SECS));
    let deadline = product_end.map_or(deadline, |end| end.min(deadline));
    let claims = GrantClaims {
        v: GRANT_VERSION,
        iss: server_key.public(),
        jti: new_id("g"),
        iat: now,
        exp: deadline,
        node: access.node.endpoint,
        node_device: access.node.id.clone(),
        client: device.endpoint,
        client_device: device.id.clone(),
        user: user.id.clone(),
        owner: access.owner.id.clone(),
        services,
        relay: !user.device_test
            && policy::tunnel_may_use_relay(&settings, &current, &access.owner)
            && crate::quota::reserve(
                c,
                &access.owner.id,
                &access.node.id,
                &device.id,
                now,
                deadline,
            )?,
        is_owner: access.owner.id == user.id,
    };
    let grant = claims.sign(server_key).map_err(Error::internal)?;
    devices::touch(c, &device.id, now)?;
    // Edges can disappear between heartbeats. Never return an address the
    // operator has removed, even if a node has not synced again yet.
    let primary = access
        .node
        .relay_url
        .as_ref()
        .filter(|url| {
            current
                .signal
                .iter()
                .chain(&current.data)
                .any(|entry| entry.url == **url)
        })
        .cloned();
    let backup = if !claims.relay {
        devices::backup_relay(c, node_id)?
            .filter(|url| current.signal.iter().any(|entry| entry.url == *url))
    } else {
        None
    };
    let (relay_url, backup_relay_url) = if primary.is_some() {
        (primary, backup)
    } else {
        (backup, None)
    };
    Ok(GrantReply {
        grant,
        expires_at: claims.exp,
        // The node's key and home relay are all an app needs: the two ends
        // find a direct path between themselves once connected.
        node: NodeDial {
            endpoint_id: access.node.endpoint,
            relay_url,
            backup_relay_url,
            direct_addrs: Vec::new(),
        },
        relay: claims.relay,
    })
}

// ----------------------------------------------------------------- shares

fn owned_node(c: &Connection, owner: &User, node_id: &str) -> Result<Device> {
    devices::by_id(c, node_id)?
        .filter(|node| node.is_node() && node.user_id == owner.id)
        .ok_or(Error::NotFound)
}

/// Shares a node, or changes an existing share. Changing a share closes the
/// grantee's open tunnels so they reconnect with the new scope.
pub fn share_node(
    c: &mut Connection,
    owner: &User,
    node_id: &str,
    request: &ShareRequest,
    now: u64,
) -> Result<ShareView> {
    if !request.services.is_well_formed() {
        return Err(Error::invalid(
            "services must be [\"*\"] or a list of service ids",
        ));
    }
    if request.expires_at.is_some_and(|at| at <= now) {
        return Err(Error::invalid("the expiry is in the past"));
    }
    let tx = c.transaction()?;
    let node = owned_node(&tx, owner, node_id)?;
    let grantee = users::by_name(&tx, &request.username)?
        .filter(|grantee| !grantee.disabled && !grantee.device_test)
        .ok_or(Error::NotFound)?;
    if grantee.id == owner.id {
        return Err(Error::invalid("you cannot share a node with yourself"));
    }
    let share = grant_share(
        &tx,
        owner,
        &node,
        &grantee,
        &request.services,
        request.expires_at,
        now,
    )?;
    tx.commit()?;
    Ok(share)
}

fn grant_share(
    tx: &Connection,
    owner: &User,
    node: &Device,
    grantee: &User,
    services: &palveni_connect_proto::ServiceScope,
    expires_at: Option<u64>,
    now: u64,
) -> Result<ShareView> {
    let existing = shares::list_for_node(tx, &node.id)?;
    let replacing = existing
        .iter()
        .any(|(share, _)| share.grantee_id == grantee.id);
    if !replacing && existing.len() >= MAX_SHARES_PER_NODE {
        return Err(Error::Conflict(format!(
            "a node can be shared with at most {MAX_SHARES_PER_NODE} accounts"
        )));
    }
    let share = shares::upsert(tx, &node.id, &grantee.id, services, expires_at, now)?;
    // Replacements (including renewals) must close tunnels with the old scope.
    // A first share has no old grants. Revoking it would also reject grants
    // issued in the same second as its creation.
    if replacing {
        crate::store::family::reset_share(tx, &share.id)?;
        policy::revoke_user_on_node(tx, &node.id, &grantee.id, now)?;
    }
    audit(tx, now, Some(&owner.id), "share.upsert", &share.id)?;
    Ok(share.view(&grantee.username))
}

pub fn list_shares(c: &Connection, owner: &User, node_id: &str) -> Result<Vec<ShareView>> {
    let node = owned_node(c, owner, node_id)?;
    Ok(shares::list_for_node(c, &node.id)?
        .iter()
        .map(|(share, name)| share.view(name))
        .collect())
}

/// The owner withdraws a share, or the grantee leaves it.
pub fn remove_share(c: &mut Connection, user: &User, share_id: &str, now: u64) -> Result<()> {
    let tx = c.transaction()?;
    remove_share_by(
        &tx,
        user,
        AuditActor::Account(Some(&user.id)),
        share_id,
        now,
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn remove_share_by(
    tx: &Connection,
    user: &User,
    actor: AuditActor<'_>,
    share_id: &str,
    now: u64,
) -> Result<()> {
    let share = shares::by_id(tx, share_id)?.ok_or(Error::NotFound)?;
    let node = devices::by_id(tx, &share.node_id)?.ok_or(Error::NotFound)?;
    if node.user_id != user.id && share.grantee_id != user.id {
        return Err(Error::NotFound);
    }
    policy::revoke_user_on_node(tx, &node.id, &share.grantee_id, now)?;
    shares::delete(tx, &share.id)?;
    audit_by(tx, now, actor, "share.remove", &share.id)?;
    Ok(())
}

// --------------------------------------------------------------- accounts

/// Ends an account's sessions and every tunnel to and from it: its app
/// devices are revoked on every node they may reach, and every device on its
/// own nodes. Its nodes also stop being served: the control server refuses
/// them from their next sync on (see [`node_for_token`]), and a refused node
/// closes all its tunnels.
fn cut_off(c: &Connection, user_id: &str, now: u64) -> Result<()> {
    sessions::delete_for_user(c, user_id)?;
    policy::revoke_user_everywhere(c, user_id, now)?;
    for node in devices::list_by_kind(c, user_id, DeviceKind::Node)? {
        policy::revoke_all_on_node(c, &node, now)?;
    }
    Ok(())
}

/// Deletes the caller's own account with everything that belongs to it: its
/// sessions, app devices and home nodes, the shares of its nodes and the
/// shares it holds, its identity links (that identity then signs up afresh,
/// to a new and empty account, where its provider allows sign-up), its
/// enrollment keys, enrollments and challenges. Tunnels end as with
/// [`remove_device`] for each device: other people's nodes drop its devices
/// at their next sync, and its own nodes, refused from their next sync on,
/// close every tunnel. The audit log keeps its records, which name the
/// account by id only, until they age out.
///
/// An administrator may delete their account while another enabled
/// administrator remains; the last one is refused, as demoting it is (see
/// [`patch_user`]), so the server always keeps one.
pub fn delete_account(c: &mut Connection, user: &User, now: u64) -> Result<()> {
    let tx = c.transaction()?;
    // Read the account again: the session was checked before this
    // transaction began.
    let user = users::by_id(&tx, &user.id)?
        .filter(|user| !user.disabled)
        .ok_or(Error::Unauthorized)?;
    delete_account_by(&tx, AuditActor::Account(Some(&user.id)), &user, now)?;
    tx.commit()?;
    Ok(())
}

/// [`delete_account`] for any kind of actor, inside the caller's
/// transaction, which read `user` in it and decided that this actor may
/// delete it (the internal API, for example, also deletes disabled
/// accounts). The last enabled administrator is refused here too.
pub fn delete_account_by(
    tx: &rusqlite::Transaction<'_>,
    actor: AuditActor<'_>,
    user: &User,
    now: u64,
) -> Result<()> {
    if user.is_admin && !user.disabled && users::count_admins(tx)? <= 1 {
        return Err(Error::Conflict(
            "this is the last administrator account: make another account an administrator \
             before deleting this one"
                .into(),
        ));
    }
    // Revocations are found through the devices and shares, so they come
    // before the rows go.
    cut_off(tx, &user.id, now)?;
    challenges::delete_for_user(tx, &user.id)?;
    users::delete(tx, &user.id)?;
    audit_by(tx, now, actor, "user.delete", &user.id)?;
    Ok(())
}

// ------------------------------------------------------------------ admin

/// `actor_id` is the administrator (or `None` for the command line).
pub fn update_settings(
    c: &Connection,
    actor_id: Option<&str>,
    patch: &SettingsPatch,
    now: u64,
) -> Result<Settings> {
    update_settings_by(c, AuditActor::Account(actor_id), patch, now)
}

pub fn update_settings_by(
    c: &Connection,
    actor: AuditActor<'_>,
    patch: &SettingsPatch,
    now: u64,
) -> Result<Settings> {
    let updated = settings::apply(c, patch)?;
    audit_by(
        c,
        now,
        actor,
        "settings.update",
        &serde_json::to_string(patch).unwrap_or_default(),
    )?;
    Ok(updated)
}

/// Applies an administrator's change to an account. Disabling an account ends
/// its sessions and every tunnel to and from it.
pub fn patch_user(
    c: &mut Connection,
    actor_id: Option<&str>,
    user_id: &str,
    patch: &palveni_connect_proto::api::AdminUserPatch,
    now: u64,
) -> Result<User> {
    patch_user_by(c, AuditActor::Account(actor_id), user_id, patch, now)
}

/// [`patch_user`] for any kind of actor.
pub fn patch_user_by(
    c: &mut Connection,
    actor: AuditActor<'_>,
    user_id: &str,
    patch: &palveni_connect_proto::api::AdminUserPatch,
    now: u64,
) -> Result<User> {
    let tx = c.transaction()?;
    let before = users::by_id(&tx, user_id)?.ok_or(Error::NotFound)?;
    let demotes_last_admin = before.is_admin
        && !before.disabled
        && (patch.disabled == Some(true) || patch.is_admin == Some(false))
        && users::count_admins(&tx)? <= 1;
    if demotes_last_admin {
        return Err(Error::invalid(
            "the last active administrator cannot be removed",
        ));
    }
    let changes = user_changes(&tx, patch)?;
    let after = users::update(&tx, user_id, &changes)?;
    if after.disabled && !before.disabled {
        cut_off(&tx, &after.id, now)?;
    }
    audit_by(
        &tx,
        now,
        actor,
        "user.patch",
        &format!(
            "{user_id} {}",
            serde_json::to_string(patch).unwrap_or_default()
        ),
    )?;
    tx.commit()?;
    Ok(after)
}

/// Resolves an administrator's patch: the channel by id or name, and the old
/// yes/no allowance (yes is `on`, no is `inherit`) unless a mode is given.
fn user_changes(
    c: &Connection,
    patch: &palveni_connect_proto::api::AdminUserPatch,
) -> Result<users::Changes> {
    let data_relay_mode = patch.data_relay_mode.or(patch.data_relay_allowed.map(|on| {
        if on {
            DataRelayMode::On
        } else {
            DataRelayMode::Inherit
        }
    }));
    let channel_id = match &patch.channel {
        None => None,
        Some(None) => Some(None),
        Some(Some(name)) if name.trim().is_empty() => Some(None),
        Some(Some(name)) => {
            let channel = crate::store::channels::find(c, name)?
                .ok_or_else(|| Error::invalid(format!("there is no channel `{name}`")))?;
            Some(Some(channel.id))
        }
    };
    Ok(users::Changes {
        disabled: patch.disabled,
        is_admin: patch.is_admin,
        data_relay_mode,
        channel_id,
    })
}

// ----------------------------------------------------------------- relays

/// Relays available now: this server's own (`own`, whatever the settings)
/// plus enabled edges that sent a heartbeat recently. Data relays are left
/// out while the operator switch is off.
pub fn current_relays(
    c: &Connection,
    own: &RelayDirectory,
    settings: &Settings,
    now: u64,
) -> Result<RelayDirectory> {
    let mut current = own.clone();
    for edge in crate::store::edges::list(c)? {
        if !edge.enabled || !edge.online(now) {
            continue;
        }
        for relay in &edge.relays {
            let info = RelayInfo {
                url: relay.url.clone(),
                name: edge.name.clone(),
                region: edge.region.clone(),
            };
            match relay.tier {
                RelayTier::Signal => current.signal.push(info),
                RelayTier::Data => current.data.push(info),
            }
        }
    }
    if !settings.data_relay_enabled {
        current.data.clear();
    }
    Ok(current)
}

/// Housekeeping: expired sessions, challenges, enrollments and old revocations.
pub fn prune(c: &Connection, now: u64) -> Result<()> {
    crate::store::edges::prune(c, now)?;
    crate::store::family::prune(c, now)?;
    crate::quota::prune(c, now)?;
    crate::store::identities::prune(c, now)?;
    crate::store::prune_audit(c, now)?;
    sessions::prune(c, now)?;
    challenges::prune(c, now)?;
    enroll::prune(c, now)?;
    enroll::prune_keys(c, now)?;
    revocations::prune(c, now)?;
    Ok(())
}

#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod account_tests;
#[cfg(test)]
mod channel_tests;
pub mod channels;
#[cfg(test)]
mod device_test_tests;
pub mod edges;
pub mod family;
#[cfg(test)]
mod family_tests;
pub mod identities;
pub mod internal;
#[cfg(test)]
mod internal_tests;
#[cfg(test)]
mod tests;
pub mod web_console;
