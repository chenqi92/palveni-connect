//! Accounts.

use palveni_connect_proto::api::{AdminUserView, DataRelayMode};
use rusqlite::types::Value;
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
    /// Provisioned for device testing, never a node owner or administrator.
    pub device_test: bool,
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

/// Accounts with their channel's name and relay grant: the columns
/// [`from_row`] reads, from [`FROM`].
const COLUMNS: &str = "u.id, u.username, u.password_hash, u.is_admin, u.disabled,
        u.channel_id, ch.name, COALESCE(ch.data_relay = 1 AND ch.disabled = 0, 0),
        u.data_relay_mode, u.created_at,
        EXISTS(SELECT 1 FROM device_test_accounts t WHERE t.account=u.id)";
const FROM: &str = "FROM users u LEFT JOIN channels ch ON ch.id = u.channel_id";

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
        device_test: row.get(10)?,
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
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} {FROM} WHERE u.id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn by_name(c: &Connection, username: &str) -> Result<Option<User>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} {FROM} WHERE u.username = ?1"),
        [username],
        from_row,
    )
    .optional()?)
}

pub fn list(c: &Connection) -> Result<Vec<User>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} {FROM} ORDER BY u.created_at, u.id"
    ))?;
    let users = statement
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(users)
}

/// An account in a [`page`], with figures about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub user: User,
    /// App installs.
    pub clients: u64,
    /// Home nodes.
    pub nodes: u64,
    /// The account's latest activity: one of its app installs was issued a
    /// grant, one of its nodes synced, or it signed in with an identity.
    pub last_seen_at: Option<u64>,
}

/// Which accounts [`page`] returns.
#[derive(Debug, Clone, Default)]
pub struct PageQuery<'a> {
    /// Only accounts linked to an identity at one of these providers; none
    /// at all when it is empty.
    pub providers: &'a [String],
    /// Only this account.
    pub id: Option<&'a str>,
    /// Only accounts in this channel (by name, case ignored).
    pub channel: Option<&'a str>,
    /// Only accounts whose username contains this text (ASCII case ignored),
    /// whose id is this text, or with an identity at one of `providers`
    /// whose subject is this text.
    pub text: Option<&'a str>,
    /// Only accounts after this one (creation time and id) in the order.
    pub after: Option<(u64, &'a str)>,
    pub limit: usize,
}

/// Accounts newest first: by creation time, then by id, both descending,
/// so a page can continue after its last account even when accounts are
/// added or removed in between.
pub fn page(c: &Connection, query: &PageQuery<'_>) -> Result<Vec<Listed>> {
    if query.providers.is_empty() || query.limit == 0 {
        return Ok(Vec::new());
    }
    // ?1-?7 are the filters below; the providers follow.
    let providers = (0..query.providers.len())
        .map(|index| format!("?{}", index + 8))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {COLUMNS},
            (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id AND d.kind = 'client'),
            (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id AND d.kind = 'node'),
            (SELECT MAX(d.last_seen_at) FROM devices d WHERE d.user_id = u.id),
            (SELECT MAX(e.last_seen_at) FROM external_identities e WHERE e.user_id = u.id)
         {FROM}
         WHERE EXISTS (SELECT 1 FROM external_identities e
                       WHERE e.user_id = u.id AND e.provider IN ({providers}))
           AND (?1 IS NULL OR u.id = ?1)
           AND (?2 IS NULL OR ch.name = ?2)
           AND (?3 IS NULL OR u.username LIKE ?4 ESCAPE '\\' OR u.id = ?3
                OR EXISTS (SELECT 1 FROM external_identities e
                           WHERE e.user_id = u.id AND e.subject = ?3
                             AND e.provider IN ({providers})))
           AND (?5 IS NULL OR u.created_at < ?5 OR (u.created_at = ?5 AND u.id < ?6))
         ORDER BY u.created_at DESC, u.id DESC
         LIMIT ?7"
    );
    let text =
        |value: Option<&str>| value.map_or(Value::Null, |value| Value::Text(value.to_owned()));
    let mut values = vec![
        text(query.id),
        text(query.channel),
        text(query.text),
        text(query.text.map(like_pattern).as_deref()),
        query.after.map_or(Value::Null, |(created_at, _)| {
            Value::Integer(i64::try_from(created_at).unwrap_or(i64::MAX))
        }),
        text(query.after.map(|(_, id)| id)),
        Value::Integer(i64::try_from(query.limit).unwrap_or(i64::MAX)),
    ];
    values.extend(query.providers.iter().cloned().map(Value::Text));
    let mut statement = c.prepare(&sql)?;
    let listed = statement
        .query_map(rusqlite::params_from_iter(values), |row| {
            let devices_seen: Option<u64> = row.get(13)?;
            let signed_in: Option<u64> = row.get(14)?;
            Ok(Listed {
                user: from_row(row)?,
                clients: row.get(11)?,
                nodes: row.get(12)?,
                last_seen_at: devices_seen.max(signed_in),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(listed)
}

/// `%text%` for `LIKE … ESCAPE '\'`, with the text's own wildcards escaped.
fn like_pattern(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len() + 2);
    pattern.push('%');
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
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
    if (changes.is_admin == Some(true)
        || changes
            .data_relay_mode
            .is_some_and(|mode| mode != DataRelayMode::Off)
        || changes.channel_id.is_some())
        && by_id(c, id)?.is_some_and(|user| user.device_test)
    {
        return Err(Error::forbidden("device test accounts cannot be upgraded"));
    }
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
    if by_id(c, id)?.is_some_and(|user| user.device_test) {
        return Err(Error::forbidden(
            "device test accounts cannot use passwords",
        ));
    }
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
