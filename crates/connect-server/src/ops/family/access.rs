//! App-to-app handoff. No login ticket or owner session changes hands.
use super::*;
use crate::store::{new_id, new_secret, products, secret_hash, sessions};
use palveni_connect_proto::EndpointKey;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    Personal {
        presence_key: EndpointKey,
    },
    Guest {
        presence_key: EndpointKey,
        node_id: String,
        services: Vec<String>,
        days: u64,
    },
    Claim {
        code: String,
    },
    Confirm {
        id: String,
        signature: String,
        presence_signature: String,
    },
    Cancel {
        id: String,
    },
    Revoke {
        id: String,
    },
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub id: String,
    pub code: Option<String>,
    pub expires_at: Option<u64>,
    pub already_owner: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    id: String,
    name: String,
    locked: Option<bool>,
    services: Vec<ServiceInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    id: String,
    expires_at: u64,
    access_until: Option<u64>,
    targets: Vec<Target>,
    presence_key: String,
    personal: bool,
    comparison: Option<String>,
    device_name: Option<String>,
    device_key: Option<String>,
    app: Option<String>,
    account: Option<String>,
    challenge: Option<String>,
    #[serde(skip)]
    recipient: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Grant {
    id: String,
    node: String,
    device_name: String,
    app: Option<String>,
    account: String,
    services: Vec<String>,
    access_until: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    nodes: Vec<Target>,
    outgoing: Vec<Request>,
    incoming: Vec<Check>,
    grants: Vec<Grant>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    personal: bool,
    comparison: String,
    expires_at: u64,
}

fn caller(c: &Connection, user: &User, token: &str, now: u64) -> Result<Device> {
    let id = sessions::device(c, token)?.ok_or(Error::Unauthorized)?;
    let device = client(c, &user.id, &id)?;
    products::authorize(c, &user.id, token, &device.id, now)?;
    Ok(device)
}

fn owned(c: &Connection, owner: &User) -> Result<Vec<Target>> {
    if owner.device_test || owner.is_admin {
        return Ok(Vec::new());
    }
    devices::list_by_kind(c, &owner.id, DeviceKind::Node)?
        .into_iter()
        .filter(|node| !node.services.is_empty())
        .map(|node| {
            Ok(Target {
                locked: db::lock_keys(c, &node.id)?.map(|keys| !keys.is_empty()),
                id: node.id,
                name: node.name,
                services: node.services,
            })
        })
        .collect()
}

fn outgoing_requests(c: &Connection, issuer: &str, now: u64) -> Result<Vec<Request>> {
    let mut q = c.prepare(
        "SELECT r.id,r.expires,r.access_until,r.targets,r.presence_key,r.comparison,
       d.name,d.endpoint_id,p.app,u.username,r.challenge,r.recipient,r.personal FROM family_access_codes r
       LEFT JOIN devices d ON d.id=r.recipient LEFT JOIN users u ON u.id=d.user_id
       LEFT JOIN device_products p ON p.device=d.id WHERE r.issuer=? AND r.expires>? ORDER BY r.id",
    )?;
    let mut rows = q.query(params![issuer, now])?;
    let mut requests = Vec::new();
    while let Some(row) = rows.next()? {
        requests.push(Request {
            id: row.get(0)?,
            expires_at: row.get(1)?,
            access_until: row.get(2)?,
            targets: serde_json::from_str(&row.get::<_, String>(3)?).map_err(Error::internal)?,
            presence_key: row.get(4)?,
            comparison: row.get(5)?,
            device_name: row.get(6)?,
            device_key: row.get(7)?,
            app: row.get(8)?,
            account: row.get(9)?,
            challenge: row.get(10)?,
            recipient: row.get(11)?,
            personal: row.get(12)?,
        });
    }
    Ok(requests)
}

pub fn state(c: &Connection, user: &User, token: &str, now: u64) -> Result<State> {
    let owner = active(c, &user.id)?;
    let device = caller(c, &owner, token, now)?;
    let mut q = c.prepare(
        "SELECT id,personal,comparison,expires FROM family_access_codes
        WHERE recipient=? AND expires>? ORDER BY id",
    )?;
    let incoming = q
        .query_map(params![device.id, now], |r| {
            Ok(Check {
                id: r.get(0)?,
                personal: r.get(1)?,
                comparison: r.get(2)?,
                expires_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut q = c.prepare(
        "SELECT a.claim,n.name,d.name,p.app,u.username,f.services,f.expires
        FROM family_devices f JOIN family_approvals a ON a.device=f.device AND a.share=f.share
        JOIN shares s ON s.id=f.share JOIN devices n ON n.id=s.node_id
        JOIN devices d ON d.id=f.device JOIN users u ON u.id=d.user_id
        LEFT JOIN device_products p ON p.device=d.id
        WHERE n.user_id=?1 AND (f.expires IS NULL OR f.expires>?2)
        AND (s.expires_at IS NULL OR s.expires_at>?2) ORDER BY a.claim",
    )?;
    let mut rows = q.query(params![owner.id, now])?;
    let mut grants = Vec::new();
    while let Some(row) = rows.next()? {
        let scope: ServiceScope =
            serde_json::from_str(&row.get::<_, String>(5)?).map_err(Error::internal)?;
        grants.push(Grant {
            id: row.get(0)?,
            node: row.get(1)?,
            device_name: row.get(2)?,
            app: row.get(3)?,
            account: row.get(4)?,
            services: scope.ids().to_vec(),
            access_until: row.get(6)?,
        });
    }
    Ok(State {
        nodes: owned(c, &owner)?,
        outgoing: outgoing_requests(c, &device.id, now)?,
        incoming,
        grants,
    })
}

fn issue(
    c: &Connection,
    issuer: &Device,
    targets: &[Target],
    key: EndpointKey,
    duration: Option<u64>,
    now: u64,
) -> Result<Reply> {
    if key == issuer.endpoint {
        return Err(Error::invalid("independent authentication required"));
    }
    if targets.is_empty()
        || targets
            .iter()
            .any(|t| t.locked.is_none() || t.services.is_empty())
    {
        return Err(Error::invalid("sync the node and its lock state first"));
    }
    let pending: i64 = c.query_row(
        "SELECT count(*) FROM family_access_codes WHERE issuer=? AND expires>?",
        params![issuer.id, now],
        |r| r.get(0),
    )?;
    if pending >= 8 {
        return Err(Error::RateLimited);
    }
    let (prefix, ttl) = if duration.is_none() {
        ("ME", 300)
    } else {
        ("SH", 86400)
    };
    let code = format!("{prefix}-{}", db::new_code()?);
    let id = new_id("fa");
    let until = duration.filter(|d| *d != 0).map(|d| now + d * 86400);
    let expires = now + ttl;
    c.execute("INSERT INTO family_access_codes(id,issuer,code_hash,presence_key,personal,targets,expires,access_until)
        VALUES(?,?,?,?,?,?,?,?)",params![id,issuer.id,secret_hash(&format!("access:{code}")),key.to_string(),duration.is_none(),
        serde_json::to_string(targets).map_err(Error::internal)?,expires,until])?;
    audit(c, now, Some(&issuer.user_id), "access.create", &id)?;
    Ok(Reply {
        id,
        code: Some(code),
        expires_at: Some(expires),
        already_owner: false,
    })
}

fn claim(c: &Connection, user: &User, device: &Device, code: &str, now: u64) -> Result<Reply> {
    if code.len() != 22 || !code.is_ascii() {
        return Err(Error::NotFound);
    }
    let hash = secret_hash(&format!("access:{code}"));
    let (id, owner, personal): (String, String, bool) = c
        .query_row(
            "SELECT r.id,i.user_id,r.personal
        FROM family_access_codes r JOIN devices i ON r.issuer=i.id JOIN users u ON u.id=i.user_id
        WHERE code_hash=? AND expires>? AND recipient IS NULL AND u.disabled=0",
            params![hash, now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    if owner == user.id {
        c.execute("DELETE FROM family_access_codes WHERE id=?", [&id])?;
        audit(c, now, Some(&user.id), "access.already_owner", &id)?;
        return Ok(Reply {
            already_owner: true,
            ..Reply::default()
        });
    }
    if personal && user.device_test {
        return Err(Error::NotFound);
    }
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    let check = format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000);
    let challenge = new_secret("approval")?;
    if c.execute(
        "UPDATE family_access_codes SET code_hash=NULL,recipient=?,comparison=?,challenge=?
        WHERE id=? AND code_hash=?",
        params![device.id, check, challenge, id, hash],
    )? != 1
    {
        return Err(Error::NotFound);
    }
    audit(c, now, Some(&user.id), "access.claim", &id)?;
    Ok(Reply {
        id,
        ..Reply::default()
    })
}

fn verify(key: EndpointKey, message: &str, signature: &str) -> Result<()> {
    let bytes = hex::decode(signature).map_err(|_| Error::Unauthorized)?;
    key.verify(message.as_bytes(), &bytes)
        .map_err(|_| Error::Unauthorized)
}

fn confirm(
    c: &Connection,
    owner: &User,
    issuer: &Device,
    request: Request,
    signature: &str,
    second: &str,
    now: u64,
) -> Result<()> {
    let recipient = request.recipient.ok_or(Error::NotFound)?;
    let device = devices::by_id(c, &recipient)?.ok_or(Error::NotFound)?;
    let guest = active(c, &device.user_id)?;
    let personal = request.personal;
    if guest.id == owner.id
        || (personal && guest.device_test)
        || !products::allows_relay(c, &guest.id, &device.id, now)?
    {
        return Err(Error::NotFound);
    }
    let purpose = if personal { "ME" } else { "SH" };
    let message = format!(
        "palveni-connect/access/v1|{purpose}|{}|{}|{}|{}",
        request.id,
        device.endpoint,
        request.comparison.ok_or(Error::NotFound)?,
        request.challenge.ok_or(Error::NotFound)?
    );
    verify(issuer.endpoint, &message, signature)?;
    let key = request
        .presence_key
        .parse()
        .map_err(|_| Error::Unauthorized)?;
    verify(key, &message, second)?;
    for (index, target) in request.targets.iter().enumerate() {
        let node = owned_node(c, owner, &target.id)?;
        let keys = db::lock_keys(c, &node.id)?.ok_or(Error::NotFound)?;
        if node.name != target.name
            || target.locked != Some(!keys.is_empty())
            || !target.services.iter().all(|s| node.services.contains(s))
        {
            return Err(Error::Conflict("service or node lock changed".into()));
        }
        let services: Vec<_> = target.services.iter().map(|s| s.id.clone()).collect();
        check_services(&node, &services)?;
        if let Some(previous) = shares::active_for(c, &node.id, &guest.id, now)?
            && !db::restricted(c, &previous.id)?
        {
            return Err(Error::Conflict(
                "withdraw the account-wide share first".into(),
            ));
        }
        let id = format!("{}_{index}", request.id);
        // Only after the original device has approved can a locked node see the request.
        if !keys.is_empty() {
            db::check_pending_limit(c, &owner.id, now)?;
        }
        c.execute(
            "INSERT INTO family_invites(id,owner,kind,node,services,expires,access_until,device)
            VALUES(?,?,?,?,?,?,?,?)",
            params![
                id,
                owner.id,
                if personal { "app" } else { "member" },
                node.id,
                serde_json::to_string(&services).map_err(Error::internal)?,
                request.expires_at,
                request.access_until,
                recipient
            ],
        )?;
        if keys.is_empty() {
            approve_member(
                c,
                owner,
                &id,
                None,
                AuditActor::Account(Some(&owner.id)),
                now,
            )?;
        }
    }
    c.execute("DELETE FROM family_access_codes WHERE id=?", [&request.id])?;
    audit(c, now, Some(&owner.id), "access.confirm", &request.id)
}

fn revoke(c: &Connection, owner: &User, id: &str, now: u64) -> Result<()> {
    let (share, device, node): (String, String, String) = c
        .query_row(
            "SELECT a.share,a.device,n.id FROM family_approvals a JOIN shares s ON a.share=s.id
         JOIN devices n ON s.node_id=n.id WHERE n.user_id=? AND a.claim=?",
            params![owner.id, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    let key = devices::by_id(c, &device)?.ok_or(Error::NotFound)?.endpoint;
    crate::store::revocations::record(c, &node, &key, now)?;
    c.execute(
        "DELETE FROM relay_leases WHERE node_id=? AND client_id=?",
        params![node, device],
    )?;
    c.execute(
        "DELETE FROM family_devices WHERE device=? AND share=?",
        params![device, share],
    )?;
    let current = shares::by_id(c, &share)?.ok_or(Error::NotFound)?;
    if let Some(summary) = db::visible(c, current, None, now)? {
        c.execute(
            "UPDATE shares SET services_json=?,expires_at=? WHERE id=?",
            params![
                serde_json::to_string(&summary.services).map_err(Error::internal)?,
                summary.expires_at,
                share
            ],
        )?;
    } else {
        shares::delete(c, &share)?;
    }
    audit(c, now, Some(&owner.id), "access.revoke", id)
}

pub fn act(
    c: &mut Connection,
    user: &User,
    token: &str,
    action: Action,
    now: u64,
) -> Result<Reply> {
    let tx = c.transaction()?;
    let user = active(&tx, &user.id)?;
    let device = caller(&tx, &user, token, now)?;
    if (user.is_admin || user.device_test) && !matches!(action, Action::Claim { .. }) {
        return Err(Error::forbidden("access codes require a regular owner"));
    }
    let result = match action {
        Action::Personal { presence_key } => {
            issue(&tx, &device, &owned(&tx, &user)?, presence_key, None, now)?
        }
        Action::Guest {
            presence_key,
            node_id,
            services,
            days,
        } => {
            if !matches!(days, 0 | 1 | 7 | 30) {
                return Err(Error::invalid("invalid duration"));
            }
            let node = owned_node(&tx, &user, &node_id)?;
            check_services(&node, &services)?;
            let mut target = owned(&tx, &user)?
                .into_iter()
                .find(|n| n.id == node_id)
                .ok_or(Error::NotFound)?;
            target.services.retain(|s| services.contains(&s.id));
            issue(&tx, &device, &[target], presence_key, Some(days), now)?
        }
        Action::Claim { code } => claim(&tx, &user, &device, &code, now)?,
        Action::Confirm {
            id,
            signature,
            presence_signature,
        } => {
            let request = outgoing_requests(&tx, &device.id, now)?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or(Error::NotFound)?;
            confirm(
                &tx,
                &user,
                &device,
                request,
                &signature,
                &presence_signature,
                now,
            )?;
            Reply::default()
        }
        Action::Cancel { id } => {
            if tx.execute(
                "DELETE FROM family_access_codes WHERE id=? AND issuer=?",
                params![id, device.id],
            )? != 1
            {
                return Err(Error::NotFound);
            }
            audit(&tx, now, Some(&user.id), "access.cancel", &id)?;
            Reply::default()
        }
        Action::Revoke { id } => {
            revoke(&tx, &user, &id, now)?;
            Reply::default()
        }
    };
    tx.commit()?;
    Ok(result)
}
