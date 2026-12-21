//! Login sessions. Only a hash of each bearer token is stored.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::store::users::{self, User};
use crate::store::{new_secret, secret_hash};

/// A session lasts this long after its last renewal. Sessions slide: one
/// used with less than half of this left is extended to the full length, so
/// an app in regular use is never signed out, while one left unused for a
/// month is.
pub const SESSION_TTL_SECS: u64 = 30 * 24 * 3600;

/// Older clients request the node list without a device ID. Use the
/// installation that proved possession on this session to scope the list.
/// The actual tunnel grant always checks its own device independently.
pub fn remember_device(c: &Connection, token: &str, device: &str) -> Result<()> {
    c.execute(
        "INSERT INTO session_devices(session,device) VALUES(?,?)
         ON CONFLICT(session) DO UPDATE SET device=excluded.device",
        params![secret_hash(token), device],
    )?;
    Ok(())
}

pub fn device(c: &Connection, token: &str) -> Result<Option<String>> {
    // A removed device must not fall back to the unscoped legacy view.
    Ok(c.query_row(
        "SELECT COALESCE(device,'') FROM session_devices WHERE session=?",
        [secret_hash(token)],
        |row| row.get(0),
    )
    .optional()?)
}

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

/// The active, enabled user behind a token. Renews the session when less
/// than half of its lifetime is left.
pub fn user_for(c: &Connection, token: &str, now: u64) -> Result<Option<User>> {
    let hash = secret_hash(token);
    let found: Option<(String, u64)> = rusqlite::OptionalExtension::optional(c.query_row(
        "SELECT user_id, expires_at FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
        params![hash, now],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ))?;
    let Some((user_id, expires_at)) = found else {
        return Ok(None);
    };
    let Some(user) = users::by_id(c, &user_id)?.filter(|user| !user.disabled) else {
        return Ok(None);
    };
    if user.device_test {
        return Ok(super::products::test_deadline(c, &user_id, &hash, now)?.map(|_| user));
    }
    if expires_at.saturating_sub(now) < SESSION_TTL_SECS / 2 {
        c.execute(
            "UPDATE sessions SET expires_at = ?2 WHERE token_hash = ?1",
            params![hash, now + SESSION_TTL_SECS],
        )?;
    }
    Ok(Some(user))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    const DAY: u64 = 24 * 3600;

    fn expiry(c: &Connection, token: &str) -> u64 {
        c.query_row(
            "SELECT expires_at FROM sessions WHERE token_hash = ?1",
            [secret_hash(token)],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn sessions_in_use_slide_and_unused_ones_end() {
        let store = Store::open_in_memory().unwrap();
        store
            .call_blocking(|c| {
                let user = users::insert(c, "dora", "hash", false, 1_000)?;
                let (token, expires_at) = create(c, &user.id, 1_000)?;
                assert_eq!(expires_at, 1_000 + SESSION_TTL_SECS);

                // Early in its life a session is left as it is.
                assert!(user_for(c, &token, 1_000 + 10 * DAY)?.is_some());
                assert_eq!(expiry(c, &token), expires_at);

                // With less than half left, using it renews the full length.
                let later = 1_000 + 20 * DAY;
                assert!(user_for(c, &token, later)?.is_some());
                assert_eq!(expiry(c, &token), later + SESSION_TTL_SECS);

                // Unused for longer than that, it ends and is not revived.
                let gone = later + SESSION_TTL_SECS;
                assert!(user_for(c, &token, gone)?.is_none());
                assert_eq!(expiry(c, &token), later + SESSION_TTL_SECS);
                Ok(())
            })
            .unwrap();
    }
}
