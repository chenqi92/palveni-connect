//! Service tokens of the internal API (`pci_`), created and revoked on the
//! server itself. Only a hash of each token is stored; a revoked token stays
//! listed (and keeps its label out of use only while it is active).

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::{new_id, new_secret, secret_hash};

/// Bearer tokens of the internal API start with `pci_`.
pub const PREFIX: &str = "pci";
/// `last_used_at` is written at most this often per token.
const TOUCH_EVERY_SECS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalToken {
    pub id: String,
    /// Names the caller in the audit log, e.g. `palveni-site`.
    pub label: String,
    pub created_at: u64,
    pub last_used_at: Option<u64>,
    pub revoked_at: Option<u64>,
}

impl InternalToken {
    pub fn active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// 1–32 characters: lowercase letters, digits, `.`, `_` or `-`.
pub fn validate_label(label: &str) -> Result<()> {
    let ok = (1..=32).contains(&label.len())
        && label.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
    if ok {
        Ok(())
    } else {
        Err(Error::invalid(
            "token labels have 1-32 characters: lowercase letters, digits, '.', '_' or '-'",
        ))
    }
}

const COLUMNS: &str = "id, label, created_at, last_used_at, revoked_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<InternalToken> {
    Ok(InternalToken {
        id: row.get(0)?,
        label: row.get(1)?,
        created_at: row.get(2)?,
        last_used_at: row.get(3)?,
        revoked_at: row.get(4)?,
    })
}

/// Creates a token and returns it with the secret, which is not kept.
pub fn create(c: &Connection, label: &str, now: u64) -> Result<(InternalToken, String)> {
    validate_label(label)?;
    let id = new_id("it");
    let secret = new_secret(PREFIX)?;
    c.execute(
        "INSERT INTO internal_tokens (id, label, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, label, secret_hash(&secret), now],
    )
    .map_err(|e| conflict_on_unique(e, "an active token already has this label"))?;
    let token = by_id(c, &id)?.ok_or_else(|| Error::internal("token vanished"))?;
    Ok((token, secret))
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<InternalToken>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM internal_tokens WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

/// A token by id, or the active token with that label.
pub fn find(c: &Connection, id_or_label: &str) -> Result<Option<InternalToken>> {
    if let Some(token) = by_id(c, id_or_label)? {
        return Ok(Some(token));
    }
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM internal_tokens WHERE label = ?1 AND revoked_at IS NULL"),
        [id_or_label],
        from_row,
    )
    .optional()?)
}

/// Every token, oldest first.
pub fn list(c: &Connection) -> Result<Vec<InternalToken>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} FROM internal_tokens ORDER BY created_at, id"
    ))?;
    let tokens = statement
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(tokens)
}

/// Revokes a token; it stops working at once. False if it already was.
pub fn revoke(c: &Connection, id: &str, now: u64) -> Result<bool> {
    let changed = c.execute(
        "UPDATE internal_tokens SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
        params![id, now],
    )?;
    Ok(changed == 1)
}

/// The active token behind a bearer secret, noting when it was used.
pub fn authenticate(c: &Connection, secret: &str, now: u64) -> Result<Option<InternalToken>> {
    let token = c
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM internal_tokens WHERE token_hash = ?1 AND revoked_at IS NULL"
            ),
            [secret_hash(secret)],
            from_row,
        )
        .optional()?;
    let Some(mut token) = token else {
        return Ok(None);
    };
    if token
        .last_used_at
        .is_none_or(|used| now.saturating_sub(used) >= TOUCH_EVERY_SECS)
    {
        c.execute(
            "UPDATE internal_tokens SET last_used_at = ?2 WHERE id = ?1",
            params![token.id, now],
        )?;
        token.last_used_at = Some(now);
    }
    Ok(Some(token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn tokens_are_hashed_labelled_and_revocable() {
        let store = Store::open_in_memory().unwrap();
        store
            .call_blocking(|c| {
                let (token, secret) = create(c, "palveni-site", 100)?;
                assert!(secret.starts_with("pci_"));
                assert!(token.active() && token.last_used_at.is_none());
                // Only the hash is stored.
                let stored: String = c.query_row(
                    "SELECT token_hash FROM internal_tokens WHERE id = ?1",
                    [&token.id],
                    |row| row.get(0),
                )?;
                assert_ne!(stored, secret);
                assert_eq!(stored, secret_hash(&secret));

                // Use is noted, at most once a minute.
                assert_eq!(authenticate(c, &secret, 200)?.unwrap().id, token.id);
                assert_eq!(by_id(c, &token.id)?.unwrap().last_used_at, Some(200));
                authenticate(c, &secret, 230)?.unwrap();
                assert_eq!(by_id(c, &token.id)?.unwrap().last_used_at, Some(200));
                authenticate(c, &secret, 260)?.unwrap();
                assert_eq!(by_id(c, &token.id)?.unwrap().last_used_at, Some(260));
                assert!(authenticate(c, "pci_wrong", 300)?.is_none());

                // One active token per label; found by id or label.
                assert!(matches!(
                    create(c, "palveni-site", 300),
                    Err(Error::Conflict(_))
                ));
                assert_eq!(find(c, "palveni-site")?.unwrap().id, token.id);
                assert_eq!(find(c, &token.id)?.unwrap().id, token.id);
                for bad in ["", "Site", "has space", &"x".repeat(33)] {
                    assert!(create(c, bad, 300).is_err(), "{bad}");
                }

                // Revoked: refused at once, the label free again, still listed.
                assert!(revoke(c, &token.id, 400)?);
                assert!(!revoke(c, &token.id, 401)?);
                assert!(authenticate(c, &secret, 402)?.is_none());
                assert!(find(c, "palveni-site")?.is_none());
                let (second, _) = create(c, "palveni-site", 500)?;
                let all = list(c)?;
                assert_eq!(all.len(), 2);
                assert_eq!(all[0].revoked_at, Some(400));
                assert!(all[1].active() && all[1].id == second.id);
                Ok(())
            })
            .unwrap();
    }
}
