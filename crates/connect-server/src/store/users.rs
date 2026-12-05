//! Accounts.

use palveni_connect_proto::api::{AdminUserView, DataRelayMode};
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
    /// The registration channel the account belongs to.
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    /// Read with the account: its channel exists, is enabled and grants the
    /// data relay. Accounts set to inherit follow it.
    pub channel_data_relay: bool,
    pub data_relay_mode: DataRelayMode,
    pub created_at: u64,
}

impl User {
    /// The account's own allowance, resolved through its channel; the
    /// operator switch and "open to every account" are not counted.
    pub fn data_relay_allowed(&self) -> bool {
        match self.data_relay_mode {
            DataRelayMode::On => true,
            DataRelayMode::Off => false,
            DataRelayMode::Inherit => self.channel_data_relay,
        }
    }

    pub fn admin_view(&self) -> AdminUserView {
        AdminUserView {
            id: self.id.clone(),
            username: self.username.clone(),
            is_admin: self.is_admin,
            disabled: self.disabled,
            data_relay_allowed: self.data_relay_allowed(),
            created_at: self.created_at,
            data_relay_mode: self.data_relay_mode,
            channel_id: self.channel_id.clone(),
            channel: self.channel_name.clone(),
        }
    }
}

/// Accounts with their channel's name and relay grant.
const SELECT: &str = "SELECT u.id, u.username, u.password_hash, u.is_admin, u.disabled,
        u.channel_id, ch.name, COALESCE(ch.data_relay = 1 AND ch.disabled = 0, 0),
        u.data_relay_mode, u.created_at
    FROM users u LEFT JOIN channels ch ON ch.id = u.channel_id";

fn mode_from_sql(index: usize, text: &str) -> rusqlite::Result<DataRelayMode> {
    DataRelayMode::parse(text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            format!("unknown data relay mode {text}").into(),
        )
    })
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        password_hash: row.get(2)?,
        is_admin: row.get(3)?,
        disabled: row.get(4)?,
        channel_id: row.get(5)?,
        channel_name: row.get(6)?,
        channel_data_relay: row.get(7)?,
        data_relay_mode: mode_from_sql(8, &row.get::<_, String>(8)?)?,
        created_at: row.get(9)?,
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
    insert_in(c, username, password_hash, is_admin, None, now)
}

/// Creates an account in a channel (`channel_id`), or in none.
pub fn insert_in(
    c: &Connection,
    username: &str,
    password_hash: &str,
    is_admin: bool,
    channel_id: Option<&str>,
    now: u64,
) -> Result<User> {
    validate_username(username)?;
    let id = new_id("u");
    c.execute(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at, channel_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, username, password_hash, is_admin, now, channel_id],
    )
    .map_err(|e| conflict_on_unique(e, "the username is taken"))?;
    by_id(c, &id)?.ok_or_else(|| Error::internal("account vanished"))
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<User>> {
    Ok(
        c.query_row(&format!("{SELECT} WHERE u.id = ?1"), [id], from_row)
            .optional()?,
    )
}

pub fn by_name(c: &Connection, username: &str) -> Result<Option<User>> {
    Ok(c.query_row(
        &format!("{SELECT} WHERE u.username = ?1"),
        [username],
        from_row,
    )
    .optional()?)
}

pub fn list(c: &Connection) -> Result<Vec<User>> {
    let mut statement = c.prepare(&format!("{SELECT} ORDER BY u.created_at, u.id"))?;
    let users = statement
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(users)
}

/// What [`update`] changes; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub disabled: Option<bool>,
    pub is_admin: Option<bool>,
    pub data_relay_mode: Option<DataRelayMode>,
    /// `Some(None)` takes the account out of its channel.
    pub channel_id: Option<Option<String>>,
}

pub fn update(c: &Connection, id: &str, changes: &Changes) -> Result<User> {
    let changed = c.execute(
        "UPDATE users SET
            disabled = COALESCE(?2, disabled),
            is_admin = COALESCE(?3, is_admin),
            data_relay_mode = COALESCE(?4, data_relay_mode),
            channel_id = CASE WHEN ?5 THEN ?6 ELSE channel_id END
         WHERE id = ?1",
        params![
            id,
            changes.disabled,
            changes.is_admin,
            changes.data_relay_mode.map(DataRelayMode::as_str),
            changes.channel_id.is_some(),
            changes.channel_id.clone().flatten(),
        ],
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

/// Deletes an account. Its sessions, devices (and with its nodes their
/// shares), enrollments, enrollment keys, the shares it holds and its
/// identity links go with it through `ON DELETE CASCADE`; challenges have no
/// foreign key (see [`crate::store::challenges::delete_for_user`]). Audit
/// records keep its id until they age out.
pub fn delete(c: &Connection, id: &str) -> Result<()> {
    let removed = c.execute("DELETE FROM users WHERE id = ?1", [id])?;
    if removed == 0 {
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
