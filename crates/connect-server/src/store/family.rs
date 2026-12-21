//! An App owner may delegate household management to one website identity.
//! This never adds a login to external_identities or transfers ownership.
use super::shares::Share;
use palveni_connect_proto::cert::MAX_CERTIFICATES;
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::family::{
    DeviceClaim, InviteCode, InviteKind, InviteRequest, PendingInvite,
};
use palveni_connect_proto::{EndpointKey, ServiceScope};
use rusqlite::{Connection, OptionalExtension, params};

use super::{AuditActor, audit_by, new_id, secret_hash};
use crate::error::{Error, Result, conflict_on_unique};

const MAX_PENDING: usize = 32;
const MAX_MANAGED: usize = 20;

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS family_sites (
            owner TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
            provider TEXT NOT NULL, subject TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS family_site_identity ON family_sites(provider,subject);
        CREATE TABLE IF NOT EXISTS family_node_locks (
            node TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
            public_keys TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS family_invites (
            id TEXT PRIMARY KEY, code_hash TEXT UNIQUE,
            owner TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            kind TEXT NOT NULL CHECK(kind IN ('app','member','web')),
            node TEXT REFERENCES devices(id) ON DELETE CASCADE,
            services TEXT NOT NULL, expires INTEGER NOT NULL, access_until INTEGER,
            device TEXT REFERENCES devices(id) ON DELETE CASCADE,
            provider TEXT, subject TEXT, display_name TEXT
        );
        CREATE INDEX IF NOT EXISTS family_pending ON family_invites(owner,expires);
        CREATE INDEX IF NOT EXISTS family_requested ON family_invites(device,expires);
        CREATE INDEX IF NOT EXISTS family_expiry ON family_invites(expires);
        CREATE TABLE IF NOT EXISTS family_access_codes (
            id TEXT PRIMARY KEY,
            issuer TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            recipient TEXT REFERENCES devices(id) ON DELETE CASCADE,
            code_hash TEXT UNIQUE, presence_key TEXT NOT NULL, personal INTEGER NOT NULL,
            targets TEXT NOT NULL, expires INTEGER NOT NULL, access_until INTEGER,
            challenge TEXT, comparison TEXT
        );
        CREATE INDEX IF NOT EXISTS family_access_issuer ON family_access_codes(issuer,expires);
        CREATE INDEX IF NOT EXISTS family_access_recipient ON family_access_codes(recipient,expires);
        CREATE TABLE IF NOT EXISTS family_shares (
            share TEXT PRIMARY KEY REFERENCES shares(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS family_devices (
            share TEXT NOT NULL REFERENCES family_shares(share) ON DELETE CASCADE,
            device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            certificate TEXT, services TEXT NOT NULL, expires INTEGER,
            PRIMARY KEY (device,share)
        );
        CREATE INDEX IF NOT EXISTS family_by_share ON family_devices(share);
        CREATE TABLE IF NOT EXISTS family_approvals (
            device TEXT NOT NULL, share TEXT NOT NULL, claim TEXT NOT NULL,
            PRIMARY KEY (device,share),
            FOREIGN KEY (device,share) REFERENCES family_devices(device,share) ON DELETE CASCADE
        );
    ",
    )?;
    Ok(())
}

pub fn record_lock(c: &Connection, node: &str, keys: &[EndpointKey]) -> Result<()> {
    if keys.len() > palveni_connect_proto::lock::MAX_LOCK_KEYS {
        return Err(Error::invalid("too many node lock keys"));
    }
    c.execute(
        "INSERT INTO family_node_locks(node,public_keys) VALUES(?,?)
         ON CONFLICT(node) DO UPDATE SET public_keys=excluded.public_keys
         WHERE public_keys<>excluded.public_keys",
        params![node, serde_json::to_string(keys).map_err(Error::internal)?],
    )?;
    Ok(())
}

pub fn lock_keys(c: &Connection, node: &str) -> Result<Option<Vec<EndpointKey>>> {
    c.query_row(
        "SELECT public_keys FROM family_node_locks WHERE node=?",
        [node],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(|s| serde_json::from_str(&s).map_err(Error::internal))
    .transpose()
}

fn code_hash(code: &str) -> Result<String> {
    if code.len() > 128
        || code
            .chars()
            .any(|ch| !ch.is_ascii_alphanumeric() && ch != '-' && !ch.is_whitespace())
    {
        return Err(Error::NotFound);
    }
    let Some(EnrollCode::Full(full)) = EnrollCode::parse(code) else {
        return Err(Error::NotFound);
    };
    Ok(secret_hash(&format!("family:{full}")))
}

pub(crate) fn new_code() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    const SYMBOLS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let symbols: String = bytes
        .into_iter()
        .map(|n| char::from(SYMBOLS[usize::from(n & 31)]))
        .collect();
    Ok(EnrollCode::parse(&symbols)
        .ok_or_else(|| Error::internal("invalid invitation"))?
        .as_str()
        .to_owned())
}

pub(crate) fn check_pending_limit(c: &Connection, owner: &str, now: u64) -> Result<()> {
    let count: usize = c.query_row(
        "SELECT count(*) FROM family_invites WHERE owner=? AND expires>?",
        params![owner, now],
        |r| r.get(0),
    )?;
    if count >= MAX_PENDING {
        return Err(Error::RateLimited);
    }
    Ok(())
}

pub fn create(
    c: &Connection,
    owner: &str,
    request: &InviteRequest,
    now: u64,
) -> Result<InviteCode> {
    check_pending_limit(c, owner, now)?;
    let (kind, ttl) = match request.kind {
        InviteKind::App => ("app", 300),
        InviteKind::Member => ("member", 86400),
        InviteKind::Web => ("web", 300),
    };
    let expires_at = request.access_until.map_or(now + ttl, |t| t.min(now + ttl));
    let code = new_code()?;
    let id = new_id("fi");
    c.execute("INSERT INTO family_invites (id,code_hash,owner,kind,node,services,expires,access_until) VALUES(?,?,?,?,?,?,?,?)",
        params![id, code_hash(&code)?,owner,kind,request.node_id,serde_json::to_string(&request.services).map_err(Error::internal)?,expires_at,request.access_until])?;
    Ok(InviteCode {
        id,
        code,
        expires_at,
    })
}

pub fn claim(c: &Connection, code: &str, device: &str, now: u64) -> Result<String> {
    c.query_row(
        "UPDATE family_invites SET code_hash=NULL,device=?1
        WHERE code_hash=?2 AND kind IN ('app','member') AND expires>?3
        AND owner IN (SELECT id FROM users WHERE disabled=0)
        AND owner<>(SELECT user_id FROM devices WHERE id=?1 AND kind='client') RETURNING id",
        params![device, code_hash(code)?, now],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Error::NotFound)
}

pub fn claim_site(
    c: &Connection,
    code: &str,
    provider: &str,
    subject: &str,
    name: &str,
    now: u64,
) -> Result<String> {
    c.query_row("UPDATE family_invites SET code_hash=NULL,provider=?,subject=?,display_name=?
        WHERE code_hash=? AND kind='web' AND expires>? AND owner IN (SELECT id FROM users WHERE disabled=0 AND is_admin=0) RETURNING id",
        params![provider,subject,name,code_hash(code)?,now], |r| r.get(0)).optional()?.ok_or(Error::NotFound)
}

pub struct Invitation {
    pub view: PendingInvite,
    pub device: Option<String>,
    pub site: Option<(String, String)>,
}

pub fn pending(c: &Connection, owner: &str, now: u64) -> Result<Vec<Invitation>> {
    let mut stmt = c.prepare("SELECT i.id,i.kind,i.node,i.services,i.expires,i.access_until,
         COALESCE(i.display_name,u.username),d.endpoint_id,d.name,i.device,i.provider,i.subject,p.app
         FROM family_invites i LEFT JOIN devices d ON i.device=d.id LEFT JOIN users u ON u.id=d.user_id
         LEFT JOIN device_products p ON p.device=d.id
         WHERE i.owner=? AND i.expires>? ORDER BY i.id")?;
    let mut rows = stmt.query(params![owner, now])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let kind = match row.get::<_, String>(1)?.as_str() {
            "app" => InviteKind::App,
            "member" => InviteKind::Member,
            "web" => InviteKind::Web,
            _ => return Err(Error::internal("invalid invitation kind")),
        };
        let view = PendingInvite {
            id: row.get(0)?,
            kind,
            node_id: row.get(2)?,
            services: serde_json::from_str(&row.get::<_, String>(3)?).map_err(Error::internal)?,
            expires_at: row.get(4)?,
            access_until: row.get(5)?,
            claimant: row.get(6)?,
            device_key: row
                .get::<_, Option<String>>(7)?
                .map(|s| s.parse())
                .transpose()
                .map_err(Error::internal)?,
            device_name: row.get(8)?,
            app: row.get(12)?,
        };
        result.push(Invitation {
            view,
            device: row.get(9)?,
            site: row.get::<_, Option<String>>(10)?.zip(row.get(11)?),
        });
    }
    Ok(result)
}

pub fn remove(c: &Connection, owner: &str, id: &str) -> Result<()> {
    if c.execute(
        "DELETE FROM family_invites WHERE owner=? AND id=?",
        params![owner, id],
    )? == 0
    {
        return Err(Error::NotFound);
    }
    Ok(())
}

pub fn linked(c: &Connection, owner: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM family_sites WHERE owner=?)",
        [owner],
        |r| r.get(0),
    )?)
}

pub fn managed(c: &Connection, provider: &str, subject: &str) -> Result<Vec<String>> {
    let mut stmt =
        c.prepare("SELECT owner FROM family_sites WHERE provider=? AND subject=? ORDER BY owner")?;
    Ok(stmt
        .query_map(params![provider, subject], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn bind(c: &Connection, owner: &str, provider: &str, subject: &str) -> Result<()> {
    if managed(c, provider, subject)?.len() >= MAX_MANAGED {
        return Err(Error::Conflict("too many linked accounts".into()));
    }
    c.execute(
        "INSERT INTO family_sites(owner,provider,subject) VALUES(?,?,?)",
        params![owner, provider, subject],
    )
    .map_err(|e| conflict_on_unique(e, "unlink the current website account first"))?;
    c.execute(
        "DELETE FROM family_invites WHERE owner=? AND kind='web'",
        [owner],
    )?;
    Ok(())
}

pub fn unlink(c: &Connection, owner: &str) -> Result<()> {
    if c.execute("DELETE FROM family_sites WHERE owner=?", [owner])? == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

pub fn forget_site(
    c: &Connection,
    provider: &str,
    subject: &str,
    actor: AuditActor<'_>,
    now: u64,
) -> Result<()> {
    let n = c.execute(
        "DELETE FROM family_sites WHERE provider=? AND subject=?",
        params![provider, subject],
    )?;
    let claimed = c.execute(
        "DELETE FROM family_invites WHERE provider=? AND subject=?",
        params![provider, subject],
    )?;
    if n + claimed > 0 {
        audit_by(c, now, actor, "family.site.delete", provider)?;
    }
    Ok(())
}

/// Keep the restriction even when the last approved device is deleted.
/// The account overview aggregates current devices. Grants and a device's
/// own snapshot use only that device's services and deadline.
pub fn visible(
    c: &Connection,
    mut share: Share,
    device: Option<&str>,
    now: u64,
) -> Result<Option<Share>> {
    if !restricted(c, &share.id)? {
        return Ok(Some(share));
    }
    let mut stmt = c.prepare(
        "SELECT services, expires FROM family_devices WHERE share=?1
         AND (?2 IS NULL OR device=?2) AND (expires IS NULL OR expires>?3)",
    )?;
    let mut rows = stmt.query(params![share.id, device, now])?;
    let mut ids = std::collections::BTreeSet::new();
    let mut until = Some(0_u64);
    while let Some(row) = rows.next()? {
        let scope: ServiceScope =
            serde_json::from_str(&row.get::<_, String>(0)?).map_err(Error::internal)?;
        ids.extend(scope.ids().iter().cloned());
        until = until
            .zip(row.get::<_, Option<u64>>(1)?)
            .map(|(a, b)| a.max(b));
    }
    if ids.is_empty() {
        return Ok(None);
    }
    share.services = ServiceScope::only(ids);
    share.expires_at = until;
    Ok(Some(share))
}

pub fn reset_share(c: &Connection, share: &str) -> Result<()> {
    c.execute("DELETE FROM family_shares WHERE share=?", [share])?;
    Ok(())
}

pub fn restricted(c: &Connection, share: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM family_shares WHERE share=?)",
        [share],
        |r| r.get(0),
    )?)
}

pub fn certificates(c: &Connection, device: &str, now: u64) -> Result<Vec<String>> {
    let mut stmt = c.prepare(
        "SELECT f.certificate FROM family_devices f JOIN shares s ON f.share=s.id
        WHERE f.device=?1 AND f.certificate IS NOT NULL AND (f.expires IS NULL OR f.expires>?2)
        AND (s.expires_at IS NULL OR s.expires_at>?2) ORDER BY f.share",
    )?;
    Ok(stmt
        .query_map(params![device, now], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// An approval replaces only this device's prior receipt. The foreign key
/// removes it when that device leaves or its share is withdrawn.
pub fn record_approval(c: &Connection, device: &str, share: &str, claim: &str) -> Result<()> {
    c.execute(
        "INSERT INTO family_approvals (device,share,claim) VALUES(?,?,?)
         ON CONFLICT(device,share) DO UPDATE SET claim=excluded.claim",
        params![device, share, claim],
    )?;
    Ok(())
}

pub fn claims(c: &Connection, device: &str, now: u64) -> Result<Vec<DeviceClaim>> {
    let mut query = c.prepare(
        "SELECT id, NULL FROM family_invites WHERE device=?1 AND expires>?2
         UNION ALL
         SELECT a.claim, a.share FROM family_approvals a
         JOIN family_devices d ON d.device=a.device AND d.share=a.share
         JOIN shares s ON s.id=a.share
         WHERE a.device=?1 AND (d.expires IS NULL OR d.expires>?2)
         AND (s.expires_at IS NULL OR s.expires_at>?2)
         ORDER BY 1",
    )?;
    Ok(query
        .query_map(params![device, now], |row| {
            Ok(DeviceClaim {
                id: row.get(0)?,
                share_id: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn approve_device(
    c: &Connection,
    share: &str,
    device: &super::devices::Device,
    scope: &ServiceScope,
    token: Option<&str>,
    expires: Option<u64>,
    now: u64,
) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO family_shares(share) VALUES(?)",
        [share],
    )?;
    let prior: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM family_devices WHERE share=? AND device=?)",
        params![share, device.id],
        |row| row.get(0),
    )?;
    c.execute(
        "INSERT INTO family_devices (share,device,certificate,services,expires) VALUES(?,?,?,?,?)
         ON CONFLICT(device,share) DO UPDATE SET certificate=excluded.certificate,
         services=excluded.services,expires=excluded.expires",
        params![
            share,
            device.id,
            token,
            serde_json::to_string(scope).map_err(Error::internal)?,
            expires
        ],
    )?;
    let current = super::shares::by_id(c, share)?.ok_or(Error::NotFound)?;
    let summary = visible(c, current, None, now)?.ok_or(Error::NotFound)?;
    if prior {
        super::revocations::record(c, &summary.node_id, &device.endpoint, now)?;
        c.execute(
            "DELETE FROM relay_leases WHERE node_id=? AND client_id=?",
            params![summary.node_id, device.id],
        )?;
    }
    c.execute(
        "UPDATE shares SET services_json=?,expires_at=? WHERE id=?",
        params![
            serde_json::to_string(&summary.services).map_err(Error::internal)?,
            summary.expires_at,
            share
        ],
    )?;
    // The SDK also presents the owner's own certificate on a locked node.
    if token.is_some() && certificates(c, &device.id, now)?.len() >= MAX_CERTIFICATES {
        return Err(Error::Conflict("device certificate limit reached".into()));
    }
    Ok(())
}

pub fn prune(c: &Connection, now: u64) -> Result<()> {
    c.execute("DELETE FROM family_access_codes WHERE expires<=?", [now])?;
    c.execute("DELETE FROM family_invites WHERE expires<=?", [now])?;
    c.execute("DELETE FROM family_devices WHERE expires<=?", [now])?;
    Ok(())
}
