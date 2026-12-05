//! Node enrollment: the code flow and one-time enrollment keys.
//!
//! Code flow (like signing a NAS into a vendor ID): the node proves its key
//! and receives a user code plus a poll secret. The owner types the code into
//! an app where they are signed in, which binds the node to their account.
//! The node's next poll, which must carry the poll secret, returns the node
//! credentials exactly once.
//!
//! The code has 16 symbols. Its first 8, the short code, count only from the
//! network the node started from; the full code counts from anywhere (see
//! [`palveni_connect_proto::enroll_code`]). The database keeps hashes of
//! both, and of that network only a keyed hash (see [`NetworkKey`]).

use std::net::IpAddr;

use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::enroll_code::{EnrollCode, FULL_SYMBOLS};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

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
    pub poll_secret_hash: String,
    /// Hash of the full code; `None` for enrollments started before full
    /// codes existed, which only their short code finds.
    pub full_code_hash: Option<String>,
    /// Keyed hash of the network the node started from (see
    /// [`NetworkKey::tag`]); `None` once approved, and for enrollments
    /// started before networks were recorded.
    pub origin_network: Option<String>,
    pub endpoint: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub status: Status,
    pub user_id: Option<String>,
    pub device_id: Option<String>,
    pub expires_at: u64,
}

impl Enrollment {
    /// Whether `full` (canonical, see [`EnrollCode`]) is this enrollment's
    /// full code. The hashes are compared in constant time.
    pub fn full_code_matches(&self, full: &str) -> bool {
        self.full_code_hash
            .as_deref()
            .is_some_and(|stored| constant_time_eq(stored, &secret_hash(full)))
    }

    /// Whether the node started from the network `tag` names. Enrollments
    /// that recorded no network never match.
    pub fn started_from(&self, tag: &str) -> bool {
        self.origin_network
            .as_deref()
            .is_some_and(|origin| constant_time_eq(origin, tag))
    }
}

/// Compares two strings without stopping at the first difference.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let difference = a
        .iter()
        .zip(b)
        .fold(0u8, |acc, (x, y)| std::hint::black_box(acc | (x ^ y)));
    difference == 0
}

const COLUMNS: &str = "id, poll_secret_hash, full_code_hash, origin_network, endpoint_id, name, \
                       platform, status, user_id, device_id, expires_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Enrollment> {
    let conversion = |index: usize, error: String| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, error.into())
    };
    let endpoint: String = row.get(4)?;
    let status = match row.get::<_, String>(7)?.as_str() {
        "pending" => Status::Pending,
        "approved" => Status::Approved,
        "claimed" => Status::Claimed,
        other => return Err(conversion(7, format!("unknown status {other}"))),
    };
    Ok(Enrollment {
        id: row.get(0)?,
        poll_secret_hash: row.get(1)?,
        full_code_hash: row.get(2)?,
        origin_network: row.get(3)?,
        endpoint: endpoint
            .parse()
            .map_err(|e: palveni_connect_proto::IdentityError| conversion(4, e.to_string()))?,
        name: row.get(5)?,
        platform: row.get(6)?,
        status,
        user_id: row.get(8)?,
        device_id: row.get(9)?,
        expires_at: row.get(10)?,
    })
}

/// Sixteen symbols shown as `XXXX-XXXX-XXXX-XXXX` (80 bits).
fn new_code() -> Result<EnrollCode> {
    let mut bytes = [0u8; FULL_SYMBOLS];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    // 256 is a multiple of 32, so the low five bits are uniform.
    let symbols: String = bytes
        .iter()
        .map(|byte| char::from(CODE_ALPHABET[usize::from(byte & 31)]))
        .collect();
    EnrollCode::parse(&symbols).ok_or_else(|| Error::internal("malformed enrollment code"))
}

/// The key of the hashes that stand for networks in enrollments. It lives
/// only in the server's memory, so the database holds nothing from which an
/// address could be recovered; after a restart, pending enrollments no
/// longer match any network (their full code still works).
pub struct NetworkKey([u8; 32]);

impl std::fmt::Debug for NetworkKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NetworkKey(..)")
    }
}

impl NetworkKey {
    pub fn random() -> Result<Self> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(Error::internal)?;
        Ok(Self(key))
    }

    #[cfg(test)]
    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self(key)
    }

    /// Stands for the network of `address`: an IPv4 address itself, the
    /// first 64 bits of an IPv6 address (one subnet). IPv4 addresses written
    /// as IPv6 (`::ffff:203.0.113.7`) count as IPv4. Equal tags mean the
    /// same network.
    pub fn tag(&self, address: IpAddr) -> String {
        let network = match address.to_canonical() {
            IpAddr::V4(v4) => format!("v4 {v4}"),
            IpAddr::V6(v6) => {
                let [a, b, c, d, ..] = v6.segments();
                format!("v6 {a:x}:{b:x}:{c:x}:{d:x}::/64")
            }
        };
        let mut hasher = Sha256::new();
        hasher.update(self.0);
        hasher.update(network.as_bytes());
        hex::encode(hasher.finalize())
    }
}

/// A new pending enrollment, with the code and poll secret in plain text
/// (the database keeps only their hashes). Not `Debug`, so neither ends up
/// in a log by accident.
pub struct Started {
    pub enrollment: Enrollment,
    pub code: String,
    pub poll_secret: String,
}

/// Pending enrollments the server keeps at most (anyone may start one).
pub const MAX_PENDING: i64 = 2_000;
/// Unused enrollment keys per account.
pub const MAX_KEYS_PER_USER: i64 = 10;

/// Creates a pending enrollment for a node that started from the network
/// `origin_network` (a [`NetworkKey::tag`]).
pub fn insert(
    c: &Connection,
    endpoint: &EndpointKey,
    name: &str,
    platform: Option<&str>,
    origin_network: &str,
    now: u64,
) -> Result<Started> {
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
        let code = new_code()?;
        let enrollment = Enrollment {
            id: new_id("e"),
            poll_secret_hash: secret_hash(&poll_secret),
            full_code_hash: Some(secret_hash(code.as_str())),
            origin_network: Some(origin_network.to_owned()),
            endpoint: *endpoint,
            name: name.trim().to_owned(),
            platform: platform.map(str::to_owned),
            status: Status::Pending,
            user_id: None,
            device_id: None,
            expires_at: now + ENROLL_TTL_SECS,
        };
        // Only hashes of the code are stored: whoever can read the database
        // must not be able to approve pending nodes into their own account.
        // `user_code` holds the short code's, which finds the enrollment; it
        // is unique among all enrollments still kept, so a short code never
        // stands for two of them.
        let inserted = c.execute(
            "INSERT INTO enrollments (id, user_code, full_code_hash, origin_network,
                                      poll_secret_hash, endpoint_id, name, platform,
                                      status, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10)",
            params![
                enrollment.id,
                secret_hash(code.short()),
                enrollment.full_code_hash,
                enrollment.origin_network,
                enrollment.poll_secret_hash,
                endpoint.to_string(),
                enrollment.name,
                enrollment.platform,
                now,
                enrollment.expires_at
            ],
        );
        match inserted.map_err(|e| conflict_on_unique(e, "code collision")) {
            Ok(_) => {
                return Ok(Started {
                    enrollment,
                    code: code.as_str().to_owned(),
                    poll_secret,
                });
            }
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

/// The enrollment that `short` (a canonical short code) finds, in any
/// state, as long as it has not expired.
pub fn by_short_code(c: &Connection, short: &str, now: u64) -> Result<Option<Enrollment>> {
    Ok(c.query_row(
        &format!(
            "SELECT {COLUMNS} FROM enrollments
             WHERE user_code = ?1 AND expires_at > ?2"
        ),
        params![secret_hash(short), now],
        from_row,
    )
    .optional()?)
}

/// Approved: the network it started from is no longer needed and goes.
pub fn mark_approved(c: &Connection, id: &str, user_id: &str, device_id: &str) -> Result<()> {
    c.execute(
        "UPDATE enrollments SET status = 'approved', user_id = ?2, device_id = ?3,
                                origin_network = NULL
         WHERE id = ?1",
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

/// Deletes enrollments an hour after they expired. Until they expire,
/// approved ones still answer their code (see `ops::enroll_approve`).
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
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn codes_have_sixteen_symbols() {
        let code = new_code().unwrap();
        let text = code.as_str();
        assert!(code.is_full());
        assert_eq!(text.len(), 19);
        assert_eq!(text.matches('-').count(), 3);
        assert!(
            text.chars()
                .all(|c| c == '-' || CODE_ALPHABET.contains(&(c as u8)))
        );
        assert_eq!(code.short(), &text[..9]);
    }

    #[test]
    fn networks() {
        let key = NetworkKey::from_bytes([7; 32]);
        let tag = |address: &str| key.tag(address.parse().unwrap());
        // IPv4: the address itself.
        assert_eq!(tag("203.0.113.7"), tag("203.0.113.7"));
        assert_ne!(tag("203.0.113.7"), tag("203.0.113.8"));
        // IPv6: the /64.
        assert_eq!(
            tag("2001:db8:1:2::10"),
            tag("2001:db8:1:2:aaaa:bbbb:cccc:dddd")
        );
        assert_ne!(tag("2001:db8:1:2::10"), tag("2001:db8:1:3::10"));
        // IPv4 written as IPv6 is IPv4.
        assert_eq!(tag("::ffff:203.0.113.7"), tag("203.0.113.7"));
        assert_ne!(tag("::ffff:203.0.113.7"), tag("203.0.113.8"));
        // An IPv4 address is never the same network as an IPv6 one.
        assert_ne!(tag("0.0.0.0"), tag("::"));
        // Another key, other tags: the database alone reveals nothing.
        let other = NetworkKey::from_bytes([8; 32]);
        assert_ne!(
            other.tag("203.0.113.7".parse().unwrap()),
            tag("203.0.113.7")
        );
        assert!(!tag("203.0.113.7").contains("203"));
        assert_eq!(format!("{key:?}"), "NetworkKey(..)");
    }

    #[test]
    fn constant_time_comparison() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
        assert!(constant_time_eq("", ""));
    }
}
