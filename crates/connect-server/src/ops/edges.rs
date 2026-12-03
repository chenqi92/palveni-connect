//! Edge relays: invitation, joining, heartbeats and admission questions.

use std::collections::HashSet;

use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::{
    EdgeAdmit, EdgeCredentials, EdgeHeartbeat, EdgeHeartbeatReply, EdgeInvite, EdgeInviteReply,
    EdgeJoin, EdgePatch, EdgeRelay, EdgeView, RelayDirectory, TierEndpoints,
};
use rusqlite::Connection;

use crate::error::{Error, Result};
use crate::policy;
use crate::store::edges::{self, Edge};
use crate::store::relay_status::{self, RelayStatus};
use crate::store::{audit, settings};

/// Upper bound on endpoints one heartbeat may ask about.
pub const MAX_HEARTBEAT_ENDPOINTS: usize = 50_000;
/// Figures beyond these are not believed (they are only displayed).
const MAX_REPORTED_CLIENTS: u64 = 100_000_000;
const MAX_REPORTED_RTT_MS: u64 = 600_000;
const MAX_URL_LEN: usize = 512;

pub fn invite(
    c: &Connection,
    actor_id: Option<&str>,
    request: &EdgeInvite,
    now: u64,
) -> Result<EdgeInviteReply> {
    let (edge, join_token, expires_at) =
        edges::invite(c, &request.name, request.region.as_deref(), now)?;
    audit(c, now, actor_id, "edge.invite", &edge.id)?;
    Ok(EdgeInviteReply {
        join_token,
        expires_at,
    })
}

/// Normalises a relay URL the way iroh writes it, so it compares equal to
/// the relay URLs endpoints publish.
fn normalize_relay_url(url: &str) -> Result<String> {
    if url.len() > MAX_URL_LEN || !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(Error::invalid("relay URLs must be http(s) URLs"));
    }
    let parsed: iroh_base::RelayUrl = url
        .parse()
        .map_err(|_| Error::invalid(format!("invalid relay URL {url}")))?;
    Ok(parsed.to_string())
}

pub fn join(
    c: &Connection,
    server_key: EndpointKey,
    request: &EdgeJoin,
    now: u64,
) -> Result<EdgeCredentials> {
    if request.relays.is_empty() || request.relays.len() > 2 {
        return Err(Error::invalid("an edge runs one or two relays"));
    }
    if let [first, second] = request.relays.as_slice()
        && first.tier == second.tier
    {
        return Err(Error::invalid("an edge runs at most one relay per tier"));
    }
    let relays = request
        .relays
        .iter()
        .map(|relay| {
            Ok(EdgeRelay {
                tier: relay.tier,
                url: normalize_relay_url(&relay.url)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let version: String = request.version.chars().take(64).collect();
    let (edge, token) = edges::join(c, &request.join_token, &relays, &version, now)?;
    audit(c, now, None, "edge.join", &edge.id)?;
    Ok(EdgeCredentials {
        edge_id: edge.id,
        name: edge.name,
        token,
        server_key,
    })
}

/// Records the heartbeat and lists the connected endpoints that lost access.
/// `own` lists the control server's own relays.
pub fn heartbeat(
    c: &Connection,
    own: &RelayDirectory,
    edge: &Edge,
    beat: &EdgeHeartbeat,
    now: u64,
) -> Result<EdgeHeartbeatReply> {
    let total: usize = beat
        .connected
        .iter()
        .map(|group| group.endpoints.len())
        .sum();
    if total > MAX_HEARTBEAT_ENDPOINTS {
        return Err(Error::invalid("too many endpoints in one heartbeat"));
    }
    let version: String = beat.version.chars().take(64).collect();
    edges::heartbeat(c, &edge.id, &version, now)?;
    if let Some(stats) = &beat.stats {
        let mut status = RelayStatus {
            source: edge.id.clone(),
            version: Some(version.clone()),
            started_at: Some(now.saturating_sub(stats.uptime_secs)),
            reported_at: now,
            control_rtt_ms: stats
                .control_rtt_ms
                .filter(|rtt| *rtt <= MAX_REPORTED_RTT_MS),
            ..RelayStatus::default()
        };
        let counts: Vec<_> = stats
            .clients
            .iter()
            .filter(|entry| edge.relay_url(entry.tier).is_some())
            .map(|entry| palveni_connect_proto::api::TierClients {
                tier: entry.tier,
                clients: entry.clients.min(MAX_REPORTED_CLIENTS),
            })
            .collect();
        status.set_clients(&counts);
        relay_status::record(c, &status)?;
    }
    if !edge.enabled {
        return Ok(EdgeHeartbeatReply {
            enabled: false,
            disconnect: Vec::new(),
            server_time: now,
        });
    }
    let settings = settings::load(c)?;
    let current = crate::ops::current_relays(c, own, &settings, now)?;
    let mut disconnect = Vec::new();
    for group in &beat.connected {
        let runs_tier = edge.relay_url(group.tier).is_some();
        let mut seen = HashSet::new();
        let mut lost = Vec::new();
        for endpoint in &group.endpoints {
            if !seen.insert(*endpoint) {
                continue;
            }
            if !runs_tier
                || !policy::relay_admission(c, &settings, &current, group.tier, endpoint, now)?
            {
                lost.push(*endpoint);
            }
        }
        if !lost.is_empty() {
            disconnect.push(TierEndpoints {
                tier: group.tier,
                endpoints: lost,
            });
        }
    }
    Ok(EdgeHeartbeatReply {
        enabled: true,
        disconnect,
        server_time: now,
    })
}

/// Whether an endpoint may use one of this edge's relays.
pub fn admit(
    c: &Connection,
    own: &RelayDirectory,
    edge: &Edge,
    request: &EdgeAdmit,
    now: u64,
) -> Result<bool> {
    if !edge.enabled || edge.relay_url(request.tier).is_none() {
        return Ok(false);
    }
    let settings = settings::load(c)?;
    let current = crate::ops::current_relays(c, own, &settings, now)?;
    policy::relay_admission(c, &settings, &current, request.tier, &request.endpoint, now)
}

/// Every edge with the figures of its latest heartbeat.
pub fn list(c: &Connection, now: u64) -> Result<Vec<EdgeView>> {
    edges::list(c)?
        .iter()
        .map(|edge| {
            let mut view = edge.view(now);
            if let Some(status) = relay_status::get(c, &edge.id)? {
                view.started_at = status.started_at;
                view.clients = status.clients();
                view.control_rtt_ms = status.control_rtt_ms;
            }
            Ok(view)
        })
        .collect()
}

fn find(c: &Connection, id_or_name: &str) -> Result<Edge> {
    match edges::by_id(c, id_or_name)? {
        Some(edge) => Ok(edge),
        None => edges::by_name(c, id_or_name)?.ok_or(Error::NotFound),
    }
}

/// `edge` is an id or a name.
pub fn patch(
    c: &Connection,
    actor_id: Option<&str>,
    edge: &str,
    patch: &EdgePatch,
    now: u64,
) -> Result<EdgeView> {
    let edge = find(c, edge)?;
    if let Some(enabled) = patch.enabled {
        edges::set_enabled(c, &edge.id, enabled)?;
    }
    audit(
        c,
        now,
        actor_id,
        "edge.patch",
        &format!(
            "{} {}",
            edge.id,
            serde_json::to_string(patch).unwrap_or_default()
        ),
    )?;
    Ok(find(c, &edge.id)?.view(now))
}

/// `edge` is an id or a name. The edge's token stops working at once; its
/// relays leave the directory, so nodes move to other relays.
pub fn remove(c: &Connection, actor_id: Option<&str>, edge: &str, now: u64) -> Result<()> {
    let edge = find(c, edge)?;
    edges::remove(c, &edge.id)?;
    relay_status::remove(c, &edge.id)?;
    audit(c, now, actor_id, "edge.remove", &edge.id)?;
    Ok(())
}
