//! Authorization decisions.
//!
//! Every answer to "may this account reach that node" and "may this endpoint
//! use that relay" is computed here and nowhere else, so the multi-tenant
//! rules can be read and tested in one place:
//!
//! 1. A node is reachable by its owner, and by accounts the owner shared it
//!    with (only the shared services, only until the share expires).
//! 2. Nothing is reachable through a disabled account, in either direction.
//! 3. Unreachable and non-existent node ids look the same to the caller.
//! 4. The signal relay admits every registered endpoint of an enabled account,
//!    except nodes that live on the data relay (rule 6).
//! 5. The data relay admits nothing while the operator has it switched off.
//!    When on, it admits endpoints of entitled accounts, plus client devices
//!    that hold a share of an entitled owner's node: relay use counts against
//!    the allowance of the owner of the node being reached. An account is
//!    entitled by its own mode (`on`), or, set to `inherit`, by its
//!    registration channel or by "open to every account"; `off` never is.
//! 6. A node whose owner may use the data relay, while one is available,
//!    homes there and is kept off the signal relay. Otherwise a client could
//!    keep reaching it through the signal relay (for example over a path
//!    remembered from before), and the node's replies would crawl at the
//!    signal relay's rate.

use palveni_connect_proto::ServiceScope;
pub use palveni_connect_proto::api::RelayTier;
use palveni_connect_proto::api::{DataRelayMode, DeviceKind, RelayDirectory, Settings};
use rusqlite::Connection;

use crate::error::Result;
use crate::store::devices::{self, Device};
use crate::store::users::{self, User};
use crate::store::{revocations, shares};

/// What one account may do with one node.
#[derive(Debug, Clone)]
pub struct NodeAccess {
    pub node: Device,
    pub owner: User,
    pub scope: ServiceScope,
    pub shared: bool,
    /// When access through a share ends; grants never outlive it.
    pub expires_at: Option<u64>,
}

/// Rule 1–3. `None` means "answer 404".
pub fn node_access(
    c: &Connection,
    user: &User,
    node_id: &str,
    now: u64,
) -> Result<Option<NodeAccess>> {
    node_access_for_device(c, user, node_id, None, now)
}

pub(crate) fn node_access_for_device(
    c: &Connection,
    user: &User,
    node_id: &str,
    device: Option<&str>,
    now: u64,
) -> Result<Option<NodeAccess>> {
    // Read the caller again: `user` may have been loaded before a request
    // body arrived, and the account may have been disabled meanwhile.
    let Some(user) = users::by_id(c, &user.id)?.filter(|user| !user.disabled) else {
        return Ok(None);
    };
    let Some(node) = devices::by_id(c, node_id)?.filter(Device::is_node) else {
        return Ok(None);
    };
    let Some(owner) =
        users::by_id(c, &node.user_id)?.filter(|owner| !owner.disabled && !owner.device_test)
    else {
        return Ok(None);
    };
    if owner.id == user.id {
        return Ok(Some(NodeAccess {
            node,
            owner,
            scope: ServiceScope::all(),
            shared: false,
            expires_at: None,
        }));
    }
    let Some(share) = shares::active_for(c, &node.id, &user.id, now)? else {
        return Ok(None);
    };
    if user.device_test && (device.is_none() || !crate::store::family::restricted(c, &share.id)?) {
        return Ok(None);
    }
    Ok(
        crate::store::family::visible(c, share, device, now)?.map(|share| NodeAccess {
            node,
            owner,
            scope: share.services,
            shared: true,
            expires_at: share.expires_at,
        }),
    )
}

/// Every node the account may reach: its own first, then shares.
pub fn accessible_nodes(c: &Connection, user: &User, now: u64) -> Result<Vec<NodeAccess>> {
    accessible_nodes_for_device(c, user, None, now)
}

pub(crate) fn accessible_nodes_for_device(
    c: &Connection,
    user: &User,
    device: Option<&str>,
    now: u64,
) -> Result<Vec<NodeAccess>> {
    if user.disabled {
        return Ok(Vec::new());
    }
    let mut node_ids: Vec<String> = devices::list_by_kind(c, &user.id, DeviceKind::Node)?
        .into_iter()
        .map(|node| node.id)
        .collect();
    node_ids.extend(
        shares::active_for_grantee(c, &user.id, now)?
            .into_iter()
            .map(|share| share.node_id),
    );
    let mut nodes = Vec::with_capacity(node_ids.len());
    for node_id in node_ids {
        if let Some(access) = node_access_for_device(c, user, &node_id, device, now)? {
            nodes.push(access);
        }
    }
    Ok(nodes)
}

/// Rule 5, for one account: the operator switch is on, the account is
/// enabled, and its data-relay mode allows it. `off` never does, `on` always
/// does, and `inherit` follows the account's channel (when the channel
/// exists, is enabled and grants it) or "open to every account".
pub fn data_relay_entitled(settings: &Settings, user: &User) -> bool {
    if !settings.data_relay_enabled || user.disabled || user.device_test {
        return false;
    }
    match user.data_relay_mode {
        DataRelayMode::Off => false,
        DataRelayMode::On => true,
        DataRelayMode::Inherit => user.channel_data_relay || settings.data_relay_open_to_all,
    }
}

/// Whether tunnels to nodes of `owner` may carry data over a relay.
/// `relays` is the current directory (see [`crate::ops::current_relays`]).
pub fn tunnel_may_use_relay(settings: &Settings, relays: &RelayDirectory, owner: &User) -> bool {
    !relays.data.is_empty() && data_relay_entitled(settings, owner)
}

/// The relays a node of `owner` should register with; it homes on the
/// nearest. Data relays when the owner may use them, signal relays otherwise.
pub fn home_relays(settings: &Settings, relays: &RelayDirectory, owner: &User) -> Vec<String> {
    if tunnel_may_use_relay(settings, relays, owner) {
        relays.urls(RelayTier::Data)
    } else {
        relays.urls(RelayTier::Signal)
    }
}

/// Rules 4 to 6, for an endpoint key the relay handshake has proven.
/// `relays` is the current directory (see [`crate::ops::current_relays`]).
pub fn relay_admission(
    c: &Connection,
    settings: &Settings,
    relays: &RelayDirectory,
    tier: RelayTier,
    endpoint: &palveni_connect_proto::EndpointKey,
    now: u64,
) -> Result<bool> {
    let Some(device) = devices::by_endpoint(c, endpoint)? else {
        return Ok(false);
    };
    let Some(user) = users::by_id(c, &device.user_id)?.filter(|user| !user.disabled) else {
        return Ok(false);
    };
    if user.device_test {
        // Shared nodes normally lend guests their owner's data relay allowance.
        return Ok(tier == RelayTier::Signal
            && !device.is_node()
            && crate::store::products::allows_relay(c, &user.id, &device.id, now)?);
    }
    match tier {
        RelayTier::Signal => Ok(!(device.is_node()
            && tunnel_may_use_relay(settings, relays, &user)
            && crate::quota::available(c, &user.id, Some(&device.id), now)?)),
        RelayTier::Data => {
            if !settings.data_relay_enabled
                || (!device.is_node()
                    && !crate::store::products::allows_relay(c, &user.id, &device.id, now)?)
            {
                return Ok(false);
            }
            if data_relay_entitled(settings, &user)
                && crate::quota::available(
                    c,
                    &user.id,
                    device.is_node().then_some(&device.id),
                    now,
                )?
            {
                return Ok(true);
            }
            if device.kind != DeviceKind::Client {
                return Ok(false);
            }
            for share in shares::active_for_grantee(c, &user.id, now)? {
                let Some(share) = crate::store::family::visible(c, share, Some(&device.id), now)?
                else {
                    continue;
                };
                let owner = devices::by_id(c, &share.node_id)?
                    .map(|node| users::by_id(c, &node.user_id))
                    .transpose()?
                    .flatten();
                if let Some(owner) = owner
                    && data_relay_entitled(settings, &owner)
                    && crate::quota::available(c, &owner.id, Some(&share.node_id), now)?
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

/// Node ids an account may hold tunnels to: its own nodes and its active
/// shares. Grants through a share never outlive the share, so expired shares
/// need no revocation. Used to fan out revocations.
fn reachable_node_ids(c: &Connection, user_id: &str) -> Result<Vec<String>> {
    let mut statement = c.prepare(
        "SELECT id FROM devices WHERE user_id = ?1 AND kind = 'node'
         UNION
         SELECT node_id FROM shares WHERE grantee_user_id = ?1
           AND (expires_at IS NULL OR expires_at > ?2)",
    )?;
    let ids = statement
        .query_map(
            rusqlite::params![user_id, palveni_connect_proto::time::unix_now()],
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// Closes every tunnel `user_id`'s devices hold to `node_id`.
pub fn revoke_user_on_node(c: &Connection, node_id: &str, user_id: &str, now: u64) -> Result<()> {
    crate::quota::release(c, node_id, user_id)?;
    for device in devices::list_by_kind(c, user_id, DeviceKind::Client)? {
        revocations::record(c, node_id, &device.endpoint, now)?;
    }
    Ok(())
}

/// Closes every tunnel one client device holds. Call before deleting it.
pub fn revoke_device_everywhere(c: &Connection, device: &Device, now: u64) -> Result<()> {
    if device.kind != DeviceKind::Client {
        return Ok(());
    }
    crate::quota::release_device(c, &device.id)?;
    for node_id in reachable_node_ids(c, &device.user_id)? {
        revocations::record(c, &node_id, &device.endpoint, now)?;
    }
    Ok(())
}

/// Closes every tunnel any device of the account holds.
pub fn revoke_user_everywhere(c: &Connection, user_id: &str, now: u64) -> Result<()> {
    let clients = devices::list_by_kind(c, user_id, DeviceKind::Client)?;
    for node_id in reachable_node_ids(c, user_id)? {
        crate::quota::release(c, &node_id, user_id)?;
        for device in &clients {
            revocations::record(c, &node_id, &device.endpoint, now)?;
        }
    }
    Ok(())
}

/// Closes every tunnel anyone holds to a node (before deleting the node, or
/// when its owner is disabled: the owner's own nodes stop serving others too).
pub fn revoke_all_on_node(c: &Connection, node: &Device, now: u64) -> Result<()> {
    revoke_user_on_node(c, &node.id, &node.user_id, now)?;
    for grantee in shares::grantees_of_node(c, &node.id)? {
        revoke_user_on_node(c, &node.id, &grantee, now)?;
    }
    Ok(())
}
