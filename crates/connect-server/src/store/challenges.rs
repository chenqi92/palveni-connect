//! Single-use challenges for proofs of key possession.

use palveni_connect_proto::proof::ProofPurpose;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::store::new_secret;

pub const CHALLENGE_TTL_SECS: u64 = 300;

/// Issues a challenge. Device registration challenges are tied to the user
/// who asked for them; node enrollment challenges are anonymous.
pub fn issue(
    c: &Connection,
    purpose: ProofPurpose,
    user_id: Option<&str>,
    now: u64,
) -> Result<(String, u64)> {
    // Anyone may ask for an enrollment challenge, signed-in people for
    // device challenges: cap what is outstanding so neither can fill the table.
    let outstanding: i64 = match user_id {
        Some(user_id) => c.query_row(
            "SELECT COUNT(*) FROM challenges WHERE user_id = ?1 AND expires_at > ?2",
            params![user_id, now],
            |row| row.get(0),
        )?,
        None => c.query_row(
            "SELECT COUNT(*) FROM challenges WHERE user_id IS NULL AND expires_at > ?1",
            params![now],
            |row| row.get(0),
        )?,
    };
    let limit = if user_id.is_some() { 20 } else { 5_000 };
    if outstanding >= limit {
        return Err(crate::error::Error::RateLimited);
    }
    let challenge = new_secret("pch")?;
    let expires_at = now + CHALLENGE_TTL_SECS;
    c.execute(
        "INSERT INTO challenges (challenge, purpose, user_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![challenge, purpose.as_str(), user_id, expires_at],
    )?;
    Ok((challenge, expires_at))
}

/// Consumes a challenge; true only if it existed, matched and had not expired.
/// The row is deleted either way, so a challenge never verifies twice.
pub fn consume(
    c: &Connection,
    challenge: &str,
    purpose: ProofPurpose,
    user_id: Option<&str>,
    now: u64,
) -> Result<bool> {
    let row: Option<(String, Option<String>, u64)> = c
        .query_row(
            "DELETE FROM challenges WHERE challenge = ?1 RETURNING purpose, user_id, expires_at",
            [challenge],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(
        row.is_some_and(|(stored_purpose, stored_user, expires_at)| {
            stored_purpose == purpose.as_str()
                && stored_user.as_deref() == user_id
                && expires_at > now
        }),
    )
}

/// Forgets the challenges an account asked for (when it is deleted).
pub fn delete_for_user(c: &Connection, user_id: &str) -> Result<()> {
    c.execute("DELETE FROM challenges WHERE user_id = ?1", [user_id])?;
    Ok(())
}

pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute("DELETE FROM challenges WHERE expires_at <= ?1", [now])?)
}
