//! Identities at other services (identity providers) linked to accounts,
//! and the sign-in tickets already used.

use palveni_connect_proto::api::LinkedIdentity;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Error, Result, conflict_on_unique};

/// The account an identity signs into.
pub fn user_for(c: &Connection, provider: &str, subject: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT user_id FROM external_identities WHERE provider = ?1 AND subject = ?2",
        params![provider, subject],
        |row| row.get(0),
    )
    .optional()?)
}

/// An identity's link to its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityLink {
    pub user_id: String,
    pub created_at: u64,
    /// The latest sign-in with it; `None` for an account provisioned ahead
    /// of the person's first sign-in.
    pub last_seen_at: Option<u64>,
}

pub fn get(c: &Connection, provider: &str, subject: &str) -> Result<Option<IdentityLink>> {
    Ok(c.query_row(
        "SELECT user_id, created_at, last_seen_at FROM external_identities
         WHERE provider = ?1 AND subject = ?2",
        params![provider, subject],
        |row| {
            Ok(IdentityLink {
                user_id: row.get(0)?,
                created_at: row.get(1)?,
                last_seen_at: row.get(2)?,
            })
        },
    )
    .optional()?)
}

/// Links an identity that is signing in right now.
pub fn link(c: &Connection, provider: &str, subject: &str, user_id: &str, now: u64) -> Result<()> {
    insert_link(c, provider, subject, user_id, now, Some(now))
}

/// Links an identity before its first sign-in (provisioned by the operator).
pub fn link_unseen(
    c: &Connection,
    provider: &str,
    subject: &str,
    user_id: &str,
    now: u64,
) -> Result<()> {
    insert_link(c, provider, subject, user_id, now, None)
}

fn insert_link(
    c: &Connection,
    provider: &str,
    subject: &str,
    user_id: &str,
    now: u64,
    seen: Option<u64>,
) -> Result<()> {
    c.execute(
        "INSERT INTO external_identities (provider, subject, user_id, created_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![provider, subject, user_id, now, seen],
    )
    .map_err(|e| conflict_on_unique(e, "this identity already signs into an account"))?;
    Ok(())
}

pub fn touch(c: &Connection, provider: &str, subject: &str, now: u64) -> Result<()> {
    c.execute(
        "UPDATE external_identities SET last_seen_at = ?3 WHERE provider = ?1 AND subject = ?2",
        params![provider, subject, now],
    )?;
    Ok(())
}

pub fn list_for_user(c: &Connection, user_id: &str) -> Result<Vec<LinkedIdentity>> {
    let mut statement = c.prepare(
        "SELECT provider, subject, created_at, last_seen_at FROM external_identities
         WHERE user_id = ?1 ORDER BY created_at",
    )?;
    let identities = statement
        .query_map([user_id], |row| {
            Ok(LinkedIdentity {
                provider: row.get(0)?,
                subject: row.get(1)?,
                created_at: row.get(2)?,
                last_seen_at: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(identities)
}

pub fn unlink(c: &Connection, user_id: &str, provider: &str) -> Result<()> {
    let removed = c.execute(
        "DELETE FROM external_identities WHERE user_id = ?1 AND provider = ?2",
        params![user_id, provider],
    )?;
    if removed == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Unlinks one identity, whichever account it signs into.
pub fn unlink_subject(c: &Connection, provider: &str, subject: &str) -> Result<()> {
    let removed = c.execute(
        "DELETE FROM external_identities WHERE provider = ?1 AND subject = ?2",
        params![provider, subject],
    )?;
    if removed == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Records a ticket as used; false if it was used before.
pub fn consume_ticket(c: &Connection, provider: &str, jti: &str, expires_at: u64) -> Result<bool> {
    let inserted = c.execute(
        "INSERT OR IGNORE INTO ticket_uses (provider, jti, expires_at) VALUES (?1, ?2, ?3)",
        params![provider, jti, expires_at],
    )?;
    Ok(inserted == 1)
}

/// Forgets used tickets that can no longer verify anyway.
pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute(
        "DELETE FROM ticket_uses WHERE expires_at < ?1",
        [now.saturating_sub(3_600)],
    )?)
}
