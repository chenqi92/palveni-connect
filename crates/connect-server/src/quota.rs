//! Optional limits shared by all nodes and guests of one owner. The control
//! server reserves relay-capable grants. Byte counts are cooperative estimates
//! from the home node, not provider billing records: its process can stop
//! between syncs and the relay library exposes no per-peer byte counters.

use palveni_connect_proto::api::{RelayQuota, RelayUsage};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::ops::ONLINE_WINDOW_SECS;
use crate::store::audit;

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS relay_quotas (
            owner_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
            byte_limit INTEGER,
            concurrent_limit INTEGER,
            month TEXT,
            bytes_used INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS relay_meters (
            node_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
            owner_id TEXT NOT NULL REFERENCES relay_quotas(owner_id) ON DELETE CASCADE,
            meter INTEGER NOT NULL,
            bytes INTEGER NOT NULL,
            seen INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS relay_meters_owner ON relay_meters(owner_id);
        CREATE TABLE IF NOT EXISTS relay_leases (
            node_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            client_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            owner_id TEXT NOT NULL REFERENCES relay_quotas(owner_id) ON DELETE CASCADE,
            expires_at INTEGER NOT NULL,
            PRIMARY KEY (node_id, client_id)
        );
        CREATE INDEX IF NOT EXISTS relay_leases_owner ON relay_leases(owner_id, expires_at);",
    )?;
    Ok(())
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub bytes_used: u64,
    pub byte_limit: Option<u64>,
    pub concurrent_used: u64,
    pub concurrent_limit: Option<u64>,
}

impl Summary {
    fn enabled(self) -> bool {
        self.byte_limit.is_some() || self.concurrent_limit.is_some()
    }

    fn exhausted(self) -> bool {
        self.byte_limit
            .is_some_and(|limit| self.bytes_used >= limit)
            || self.concurrent_limit == Some(0)
    }
}

/// Use the control server's clock for calendar months (UTC+08:00). A report
/// spanning midnight is assigned to the month in which it is first accepted.
pub fn summary(c: &Connection, owner: &str, now: u64) -> Result<Summary> {
    Ok(c.query_row(
        "SELECT byte_limit, concurrent_limit,
           CASE WHEN month = strftime('%Y-%m', ?2, 'unixepoch', '+8 hours')
                THEN bytes_used ELSE 0 END,
           (SELECT COUNT(*) FROM relay_leases WHERE owner_id=?1 AND expires_at > ?2)
         FROM relay_quotas WHERE owner_id = ?1",
        params![owner, now],
        |r| {
            Ok(Summary {
                byte_limit: r.get(0)?,
                concurrent_limit: r.get(1)?,
                bytes_used: r.get(2)?,
                concurrent_used: r.get(3)?,
            })
        },
    )
    .optional()?
    .unwrap_or_default())
}

/// Unset arguments leave existing limits unchanged. Some(None) clears one.
pub fn configure(
    c: &mut Connection,
    owner: &str,
    bytes: Option<Option<u64>>,
    concurrent: Option<Option<u64>>,
    now: u64,
) -> Result<Summary> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous = summary(&tx, owner, now)?;
    let bytes = bytes.unwrap_or(previous.byte_limit);
    let concurrent = concurrent.unwrap_or(previous.concurrent_limit);
    if bytes
        .into_iter()
        .chain(concurrent)
        .any(|n| i64::try_from(n).is_err())
    {
        return Err(Error::invalid("a relay quota exceeds the supported range"));
    }
    if bytes.is_none() && concurrent.is_none() {
        tx.execute("DELETE FROM relay_quotas WHERE owner_id=?1", [owner])?;
    } else {
        tx.execute(
            "INSERT INTO relay_quotas (owner_id, byte_limit, concurrent_limit)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(owner_id) DO UPDATE SET
               byte_limit=excluded.byte_limit, concurrent_limit=excluded.concurrent_limit,
               bytes_used=CASE WHEN excluded.byte_limit IS NULL THEN 0 ELSE bytes_used END",
            params![owner, bytes, concurrent],
        )?;
        if bytes.is_none() {
            tx.execute(
                "UPDATE relay_meters SET bytes=0, meter=0 WHERE owner_id=?1",
                [owner],
            )?;
        }
        if concurrent.is_none() {
            tx.execute("DELETE FROM relay_leases WHERE owner_id=?1", [owner])?;
        }
    }
    audit(&tx, now, None, "user.relay.quota", owner)?;
    let current = summary(&tx, owner, now)?;
    tx.commit()?;
    Ok(current)
}

/// Accept usage only for the authenticated node. A zero meter requests a new
/// epoch after a restart. Late reports from a previous epoch cannot add bytes.
pub fn report(
    c: &Connection,
    node: &str,
    owner: &str,
    usage: Option<&RelayUsage>,
    now: u64,
) -> Result<RelayQuota> {
    if !summary(c, owner, now)?.enabled() {
        return Ok(RelayQuota::default());
    }
    let tx = Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
    let limits = summary(&tx, owner, now)?;
    if !limits.enabled() {
        return Ok(RelayQuota::default());
    }
    let Some(report) = usage else {
        tx.execute("DELETE FROM relay_meters WHERE node_id=?1", [node])?;
        tx.commit()?;
        return Ok(RelayQuota {
            meter: 0,
            blocked: true,
        });
    };
    let mut meter = 0;
    let mut counter = 0;
    let mut used = limits.bytes_used;
    if limits.byte_limit.is_some() {
        let last = tx
            .query_row(
                "SELECT meter, bytes FROM relay_meters WHERE node_id=?1 AND owner_id=?2",
                params![node, owner],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, u64>(1)?)),
            )
            .optional()?;
        if let Some((id, previous)) = last.filter(|(id, _)| *id != 0 && report.meter != 0) {
            meter = id;
            counter = previous;
            if report.meter == meter && report.bytes > previous {
                if i64::try_from(report.bytes).is_err() {
                    return Err(Error::invalid("relay usage exceeds the supported range"));
                }
                counter = report.bytes;
                used = used.saturating_add(counter - previous).min(i64::MAX as u64);
                tx.execute(
                    "UPDATE relay_quotas SET bytes_used=?2,
                       month=strftime('%Y-%m', ?3, 'unixepoch', '+8 hours')
                     WHERE owner_id=?1",
                    params![owner, used, now],
                )?;
            }
        } else {
            meter = tx.query_row("SELECT abs(random()) | 1", [], |r| r.get(0))?;
        }
    }
    tx.execute(
        "INSERT INTO relay_meters (node_id, owner_id, meter, bytes, seen)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(node_id) DO UPDATE SET
           meter=excluded.meter, bytes=excluded.bytes, seen=excluded.seen",
        params![node, owner, meter, counter, now],
    )?;
    tx.commit()?;
    Ok(RelayQuota {
        meter,
        blocked: Summary {
            bytes_used: used,
            ..limits
        }
        .exhausted(),
    })
}

/// Used for both local and remote relay admission. Quota-limited nodes
/// must have a current sync from a compatible implementation.
pub(crate) fn available(c: &Connection, owner: &str, node: Option<&str>, now: u64) -> Result<bool> {
    let limits = summary(c, owner, now)?;
    if !limits.enabled() {
        return Ok(true);
    }
    if limits.exhausted() {
        return Ok(false);
    }
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM relay_meters
          WHERE owner_id=?1 AND (?2 IS NULL OR node_id=?2)
            AND seen >= ?3 AND (?4 OR meter != 0))",
        params![
            owner,
            node,
            now.saturating_sub(ONLINE_WINDOW_SECS),
            limits.byte_limit.is_none()
        ],
        |r| r.get(0),
    )?)
}

/// A seat is one unexpired relay authorization per node/client pair.
/// Renewing the same pair or moving between edges does not take another.
/// No slot means a direct-only grant, never a denial of node access.
pub fn reserve(
    c: &Connection,
    owner: &str,
    node: &str,
    client: &str,
    now: u64,
    expires_at: u64,
) -> Result<bool> {
    if !summary(c, owner, now)?.enabled() {
        return Ok(true);
    }
    let tx = Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
    if !available(&tx, owner, Some(node), now)? {
        return Ok(false);
    }
    if let Some(limit) = summary(&tx, owner, now)?.concurrent_limit {
        tx.execute(
            "DELETE FROM relay_leases WHERE owner_id=?1 AND expires_at<=?2",
            params![owner, now],
        )?;
        let others: u64 = tx.query_row(
            "SELECT COUNT(*) FROM relay_leases
             WHERE owner_id=?1 AND NOT (node_id=?2 AND client_id=?3)",
            params![owner, node, client],
            |r| r.get(0),
        )?;
        if others >= limit {
            tx.commit()?;
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO relay_leases (node_id, client_id, owner_id, expires_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(node_id, client_id) DO UPDATE SET expires_at=excluded.expires_at",
            params![node, client, owner, expires_at],
        )?;
    }
    tx.commit()?;
    Ok(true)
}

pub(crate) fn release_device(c: &Connection, device: &str) -> Result<()> {
    c.execute("DELETE FROM relay_leases WHERE client_id=?", [device])?;
    Ok(())
}

pub(crate) fn release(c: &Connection, node: &str, grantee: &str) -> Result<()> {
    c.execute(
        "DELETE FROM relay_leases WHERE node_id=?1
         AND client_id IN (SELECT id FROM devices WHERE user_id=?2)",
        params![node, grantee],
    )?;
    Ok(())
}

pub(crate) fn prune(c: &Connection, now: u64) -> Result<()> {
    c.execute("DELETE FROM relay_leases WHERE expires_at<=?1", [now])?;
    c.execute(
        "UPDATE relay_quotas SET month=NULL, bytes_used=0
         WHERE month < strftime('%Y-%m', ?1, 'unixepoch', '+8 hours')",
        [now],
    )?;
    Ok(())
}
