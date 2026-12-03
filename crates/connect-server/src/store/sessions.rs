//! Login sessions. Only a hash of each bearer token is stored.

use rusqlite::{Connection, params};

use crate::error::Result;
use crate::store::users::{self, User};
use crate::store::{new_secret, secret_hash};

pub const SESSION_TTL_SECS: u64 = 30 * 24 * 3600;

/// Returns the bearer token and its expiry.
pub fn create(c: &Connection, user_id: &str, now: u64) -> Result<(String, u64)> {
    let token = new_secret("pcs")?;
    let expires_at = now + SESSION_TTL_SECS;
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![secret_hash(&token), user_id, now, expires_at],
    )?;
    Ok((token, expires_at))
}

/// The active, enabled user behind a token.
pub fn user_for(c: &Connection, token: &str, now: u64) -> Result<Option<User>> {
    let user_id: Option<String> = rusqlite::OptionalExtension::optional(c.query_row(
        "SELECT user_id FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
        params![secret_hash(token), now],
        |row| row.get(0),
    ))?;
    let Some(user_id) = user_id else {
        return Ok(None);
    };
    Ok(users::by_id(c, &user_id)?.filter(|user| !user.disabled))
}

pub fn delete(c: &Connection, token: &str) -> Result<()> {
    c.execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        [secret_hash(token)],
    )?;
    Ok(())
}

pub fn delete_for_user(c: &Connection, user_id: &str) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
    Ok(())
}

pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?)
}
