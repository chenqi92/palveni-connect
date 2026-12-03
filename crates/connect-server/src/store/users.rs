//! Accounts.

use palveni_connect_proto::api::{AdminUserPatch, AdminUserView};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::new_id;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub disabled: bool,
    pub data_relay_allowed: bool,
    pub created_at: u64,
}

impl User {
    pub fn admin_view(&self) -> AdminUserView {
        AdminUserView {
            id: self.id.clone(),
            username: self.username.clone(),
            is_admin: self.is_admin,
            disabled: self.disabled,
            data_relay_allowed: self.data_relay_allowed,
            created_at: self.created_at,
        }
    }
}

const COLUMNS: &str =
    "id, username, password_hash, is_admin, disabled, data_relay_allowed, created_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        password_hash: row.get(2)?,
        is_admin: row.get(3)?,
        disabled: row.get(4)?,
        data_relay_allowed: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// 2–32 characters: ASCII letters, digits, `.`, `_`, `-`.
pub fn validate_username(username: &str) -> Result<()> {
    let ok = (2..=32).contains(&username.len())
        && username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(Error::invalid(
            "usernames have 2-32 characters: letters, digits, '.', '_' or '-'",
        ))
    }
}

pub fn validate_password(password: &str) -> Result<()> {
    let chars = password.chars().count();
    if (8..=256).contains(&chars) {
        Ok(())
    } else {
        Err(Error::invalid("passwords have 8-256 characters"))
    }
}

pub fn insert(
    c: &Connection,
    username: &str,
    password_hash: &str,
    is_admin: bool,
    now: u64,
) -> Result<User> {
    validate_username(username)?;
    let user = User {
        id: new_id("u"),
        username: username.to_owned(),
        password_hash: password_hash.to_owned(),
        is_admin,
        disabled: false,
        data_relay_allowed: false,
        created_at: now,
    };
    c.execute(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            user.id,
            user.username,
            user.password_hash,
            user.is_admin,
            now
        ],
    )
    .map_err(|e| conflict_on_unique(e, "the username is taken"))?;
    Ok(user)
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<User>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM users WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn by_name(c: &Connection, username: &str) -> Result<Option<User>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM users WHERE username = ?1"),
        [username],
        from_row,
    )
    .optional()?)
}

pub fn list(c: &Connection) -> Result<Vec<User>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} FROM users ORDER BY created_at, id"
    ))?;
    let users = statement
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(users)
}

pub fn patch(c: &Connection, id: &str, patch: &AdminUserPatch) -> Result<User> {
    let changed = c.execute(
        "UPDATE users SET
            disabled = COALESCE(?2, disabled),
            is_admin = COALESCE(?3, is_admin),
            data_relay_allowed = COALESCE(?4, data_relay_allowed)
         WHERE id = ?1",
        params![id, patch.disabled, patch.is_admin, patch.data_relay_allowed],
    )?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    by_id(c, id)?.ok_or(Error::NotFound)
}

pub fn set_password_hash(c: &Connection, id: &str, password_hash: &str) -> Result<()> {
    let changed = c.execute(
        "UPDATE users SET password_hash = ?2 WHERE id = ?1",
        params![id, password_hash],
    )?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

pub fn count_admins(c: &Connection) -> Result<u64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM users WHERE is_admin = 1 AND disabled = 0",
        [],
        |row| row.get(0),
    )?)
}
