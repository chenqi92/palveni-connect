//! Node enrollment: the code flow and one-time enrollment keys.
//!
//! Code flow (like signing a NAS into a vendor ID): the node proves its key
//! and receives a short user code plus a poll secret. The owner types the code
//! into an app where they are signed in, which binds the node to their
//! account. The node's next poll, which must carry the poll secret, returns
//! the node credentials exactly once.

use palveni_connect_proto::EndpointKey;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::{new_id, new_secret, secret_hash};

pub const ENROLL_TTL_SECS: u64 = 600;
pub const ENROLL_POLL_INTERVAL_SECS: u64 = 3;
pub const ENROLL_KEY_TTL_SECS: u64 = 3600;
/// No 0/O or 1/I: codes are read off a screen and typed by hand.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending,
    Approved,
    Claimed,
}

#[derive(Debug, Clone)]
pub struct Enrollment {
    pub id: String,
    pub user_code: String,
    pub poll_secret_hash: String,
    pub endpoint: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub status: Status,
    pub user_id: Option<String>,
    pub device_id: Option<String>,
    pub expires_at: u64,
}

const COLUMNS: &str = "id, user_code, poll_secret_hash, endpoint_id, name, platform, status, user_id, device_id, expires_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Enrollment> {
    let conversion = |index: usize, error: String| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, error.into())
    };
    let endpoint: String = row.get(3)?;
    let status = match row.get::<_, String>(6)?.as_str() {
        "pending" => Status::Pending,
        "approved" => Status::Approved,
        "claimed" => Status::Claimed,
        other => return Err(conversion(6, format!("unknown status {other}"))),
    };
    Ok(Enrollment {
        id: row.get(0)?,
        user_code: row.get(1)?,
        poll_secret_hash: row.get(2)?,
        endpoint: endpoint
            .parse()
            .map_err(|e: palveni_connect_proto::IdentityError| conversion(3, e.to_string()))?,
        name: row.get(4)?,
        platform: row.get(5)?,
        status,
        user_id: row.get(7)?,
        device_id: row.get(8)?,
        expires_at: row.get(9)?,
    })
}

/// Eight symbols shown as `XXXX-XXXX` (40 bits).
fn new_user_code() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    let mut code = String::with_capacity(9);
    for (index, byte) in bytes.iter().enumerate() {
        if index == 4 {
            code.push('-');
        }
        // 256 is a multiple of 32, so the low five bits are uniform.
        code.push(char::from(CODE_ALPHABET[usize::from(byte & 31)]));
    }
    Ok(code)
}

/// Accepts lowercase, spaces and a missing dash.
pub fn normalize_user_code(input: &str) -> String {
    let symbols: String = input
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if symbols.len() == 8 {
        format!("{}-{}", &symbols[..4], &symbols[4..])
    } else {
        symbols
    }
}

/// Creates a pending enrollment; returns it with the plaintext poll secret.
/// Pending enrollments the server keeps at most (anyone may start one).
pub const MAX_PENDING: i64 = 2_000;
/// Unused enrollment keys per account.
pub const MAX_KEYS_PER_USER: i64 = 10;

pub fn insert(
    c: &Connection,
    endpoint: &EndpointKey,
    name: &str,
    platform: Option<&str>,
    now: u64,
) -> Result<(Enrollment, String)> {
    let pending: i64 = c.query_row(
        "SELECT COUNT(*) FROM enrollments WHERE status = 'pending' AND expires_at > ?1",
        [now],
        |row| row.get(0),
    )?;
    if pending >= MAX_PENDING {
        return Err(Error::RateLimited);
    }
    let poll_secret = new_secret("pcp")?;
    for _ in 0..8 {
        let enrollment = Enrollment {
            id: new_id("e"),
            user_code: new_user_code()?,
            poll_secret_hash: secret_hash(&poll_secret),
            endpoint: *endpoint,
            name: name.trim().to_owned(),
            platform: platform.map(str::to_owned),
            status: Status::Pending,
            user_id: None,
            device_id: None,
            expires_at: now + ENROLL_TTL_SECS,
        };
        // Only a hash of the code is stored: whoever can read the database
        // must not be able to approve pending nodes into their own account.
        let inserted = c.execute(
            "INSERT INTO enrollments (id, user_code, poll_secret_hash, endpoint_id, name, platform,
                                      status, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
            params![
                enrollment.id,
                secret_hash(&enrollment.user_code),
                enrollment.poll_secret_hash,
                endpoint.to_string(),
                enrollment.name,
                enrollment.platform,
                now,
                enrollment.expires_at
            ],
        );
        match inserted.map_err(|e| conflict_on_unique(e, "code collision")) {
            Ok(_) => return Ok((enrollment, poll_secret)),
            Err(Error::Conflict(_)) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(Error::internal(
        "could not allocate a unique enrollment code",
    ))
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<Enrollment>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM enrollments WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn pending_by_code(c: &Connection, user_code: &str, now: u64) -> Result<Option<Enrollment>> {
    Ok(c.query_row(
        &format!(
            "SELECT {COLUMNS} FROM enrollments
             WHERE user_code = ?1 AND status = 'pending' AND expires_at > ?2"
        ),
        params![secret_hash(&normalize_user_code(user_code)), now],
        from_row,
    )
    .optional()?)
}

pub fn mark_approved(c: &Connection, id: &str, user_id: &str, device_id: &str) -> Result<()> {
    c.execute(
        "UPDATE enrollments SET status = 'approved', user_id = ?2, device_id = ?3 WHERE id = ?1",
        params![id, user_id, device_id],
    )?;
    Ok(())
}

pub fn mark_claimed(c: &Connection, id: &str) -> Result<()> {
    c.execute(
        "UPDATE enrollments SET status = 'claimed' WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute(
        "DELETE FROM enrollments WHERE expires_at <= ?1",
        [now.saturating_sub(3600)],
    )?)
}

/// Creates a one-time enrollment key for `user_id`.
pub fn insert_key(c: &Connection, user_id: &str, now: u64) -> Result<(String, u64)> {
    let unused: i64 = c.query_row(
        "SELECT COUNT(*) FROM enroll_keys WHERE user_id = ?1 AND expires_at > ?2",
        params![user_id, now],
        |row| row.get(0),
    )?;
    if unused >= MAX_KEYS_PER_USER {
        return Err(Error::Conflict(
            "too many unused enrollment keys; wait for them to expire".into(),
        ));
    }
    let key = new_secret("pck")?;
    let expires_at = now + ENROLL_KEY_TTL_SECS;
    c.execute(
        "INSERT INTO enroll_keys (key_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![secret_hash(&key), user_id, now, expires_at],
    )?;
    Ok((key, expires_at))
}

/// Consumes a key; returns its owner if it existed and had not expired.
pub fn consume_key(c: &Connection, key: &str, now: u64) -> Result<Option<String>> {
    let row: Option<(String, u64)> = c
        .query_row(
            "DELETE FROM enroll_keys WHERE key_hash = ?1 RETURNING user_id, expires_at",
            [secret_hash(key)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row.and_then(|(user_id, expires_at)| (expires_at > now).then_some(user_id)))
}

pub fn prune_keys(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute("DELETE FROM enroll_keys WHERE expires_at <= ?1", [now])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_codes() {
        let code = new_user_code().unwrap();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert!(
            code.chars()
                .all(|c| c == '-' || CODE_ALPHABET.contains(&(c as u8)))
        );
        assert_eq!(normalize_user_code("abcd efgh"), "ABCD-EFGH");
        assert_eq!(normalize_user_code(" AbCd-EfGh "), "ABCD-EFGH");
        assert_eq!(normalize_user_code("ABC"), "ABC");
    }
}
