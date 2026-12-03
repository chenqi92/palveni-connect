//! Registration channels and their invite codes.
//!
//! A channel groups the accounts that signed up with its invite codes. It
//! decides whether new accounts may join (its sign-up switch, its account
//! limit, whether it is disabled) and whether accounts that inherit their
//! data-relay mode get the data relay. Invite codes are short enough to type
//! on a phone; only their SHA-256 hashes are stored.

use palveni_connect_proto::api::{ChannelView, InviteState, InviteView};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::{new_id, secret_hash};

/// Crockford's base32: no I, L, O or U, so codes survive being read aloud
/// and typed by hand.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Symbols per code: 12 × 5 = 60 random bits.
const CODE_SYMBOLS: usize = 12;
pub const MAX_NOTE_CHARS: usize = 200;
/// Longest validity an invite may be given.
pub const MAX_VALID_DAYS: u32 = 3650;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub note: Option<String>,
    pub data_relay: bool,
    pub signup_enabled: bool,
    pub max_accounts: Option<u64>,
    pub disabled: bool,
    pub created_at: u64,
}

const COLUMNS: &str =
    "id, name, note, data_relay, signup_enabled, max_accounts, disabled, created_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Channel> {
    Ok(Channel {
        id: row.get(0)?,
        name: row.get(1)?,
        note: row.get(2)?,
        data_relay: row.get(3)?,
        signup_enabled: row.get(4)?,
        max_accounts: row.get(5)?,
        disabled: row.get(6)?,
        created_at: row.get(7)?,
    })
}

impl Channel {
    /// Whether accounts set to inherit get the data relay from this channel.
    pub fn grants_data_relay(&self) -> bool {
        self.data_relay && !self.disabled
    }

    pub fn view(&self, accounts: u64, active_invites: u64) -> ChannelView {
        ChannelView {
            id: self.id.clone(),
            name: self.name.clone(),
            note: self.note.clone(),
            data_relay: self.data_relay,
            signup_enabled: self.signup_enabled,
            max_accounts: self.max_accounts,
            disabled: self.disabled,
            created_at: self.created_at,
            accounts,
            active_invites,
        }
    }
}

/// Channel names are slugs: 2-32 lowercase letters, digits and '-', starting
/// with a letter or digit. They never contain '_', so they cannot be
/// mistaken for ids (`ch_…`). Returns the name lowercased.
pub fn normalize_name(name: &str) -> Result<String> {
    let name = name.trim().to_ascii_lowercase();
    let ok = (2..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(name)
    } else {
        Err(Error::invalid(
            "channel names have 2-32 characters: lowercase letters, digits or '-'",
        ))
    }
}

/// Trims a note; empty means none.
pub fn normalize_note(note: Option<&str>) -> Result<Option<String>> {
    let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) else {
        return Ok(None);
    };
    if note.chars().count() > MAX_NOTE_CHARS || note.chars().any(char::is_control) {
        return Err(Error::invalid(format!(
            "notes have at most {MAX_NOTE_CHARS} characters on one line"
        )));
    }
    Ok(Some(note.to_owned()))
}

pub fn insert(
    c: &Connection,
    name: &str,
    note: Option<&str>,
    data_relay: bool,
    max_accounts: Option<u64>,
    now: u64,
) -> Result<Channel> {
    let channel = Channel {
        id: new_id("ch"),
        name: normalize_name(name)?,
        note: normalize_note(note)?,
        data_relay,
        signup_enabled: true,
        max_accounts,
        disabled: false,
        created_at: now,
    };
    c.execute(
        "INSERT INTO channels (id, name, note, data_relay, signup_enabled, max_accounts,
                               disabled, created_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5, 0, ?6)",
        params![
            channel.id,
            channel.name,
            channel.note,
            channel.data_relay,
            channel.max_accounts,
            now
        ],
    )
    .map_err(|e| conflict_on_unique(e, "a channel with this name already exists"))?;
    Ok(channel)
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<Channel>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM channels WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn by_name(c: &Connection, name: &str) -> Result<Option<Channel>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM channels WHERE name = ?1"),
        [name.trim()],
        from_row,
    )
    .optional()?)
}

/// A channel by id or by name.
pub fn find(c: &Connection, id_or_name: &str) -> Result<Option<Channel>> {
    match by_id(c, id_or_name)? {
        Some(channel) => Ok(Some(channel)),
        None => by_name(c, id_or_name),
    }
}

/// Every channel with its account count and the invites usable at `now`,
/// by name.
pub fn list(c: &Connection, now: u64) -> Result<Vec<(Channel, u64, u64)>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS},
            (SELECT COUNT(*) FROM users u WHERE u.channel_id = channels.id),
            (SELECT COUNT(*) FROM channel_invites i WHERE i.channel_id = channels.id
                AND i.revoked = 0
                AND (i.max_uses IS NULL OR i.uses < i.max_uses)
                AND (i.expires_at IS NULL OR i.expires_at > ?1))
         FROM channels ORDER BY name"
    ))?;
    let rows = statement
        .query_map([now], |row| Ok((from_row(row)?, row.get(8)?, row.get(9)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn account_count(c: &Connection, channel_id: &str) -> Result<u64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM users WHERE channel_id = ?1",
        [channel_id],
        |row| row.get(0),
    )?)
}

/// What [`update`] changes; `None` leaves a field as it is.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub note: Option<Option<String>>,
    pub data_relay: Option<bool>,
    pub signup_enabled: Option<bool>,
    pub disabled: Option<bool>,
    pub max_accounts: Option<Option<u64>>,
}

pub fn update(c: &Connection, id: &str, changes: &Changes) -> Result<Channel> {
    let note = changes
        .note
        .as_ref()
        .map(|note| normalize_note(note.as_deref()))
        .transpose()?;
    let changed = c.execute(
        "UPDATE channels SET
            note = CASE WHEN ?2 THEN ?3 ELSE note END,
            data_relay = COALESCE(?4, data_relay),
            signup_enabled = COALESCE(?5, signup_enabled),
            disabled = COALESCE(?6, disabled),
            max_accounts = CASE WHEN ?7 THEN ?8 ELSE max_accounts END
         WHERE id = ?1",
        params![
            id,
            note.is_some(),
            note.flatten(),
            changes.data_relay,
            changes.signup_enabled,
            changes.disabled,
            changes.max_accounts.is_some(),
            changes.max_accounts.flatten(),
        ],
    )?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    by_id(c, id)?.ok_or(Error::NotFound)
}

/// Whether a new account may join `channel` now: enabled, taking sign-ups
/// and below its account limit.
pub fn accepts_signups(c: &Connection, channel: &Channel) -> Result<bool> {
    if channel.disabled || !channel.signup_enabled {
        return Ok(false);
    }
    match channel.max_accounts {
        Some(max) => Ok(account_count(c, &channel.id)? < max),
        None => Ok(true),
    }
}

/// Whether any channel accepts sign-ups (apps then offer an invite field).
pub fn any_accepts_signups(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM channels ch
            WHERE ch.disabled = 0 AND ch.signup_enabled = 1
              AND (ch.max_accounts IS NULL
                   OR (SELECT COUNT(*) FROM users u WHERE u.channel_id = ch.id)
                      < ch.max_accounts))",
        [],
        |row| row.get(0),
    )?)
}

// ---------------------------------------------------------------- invites

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub id: String,
    pub channel_id: String,
    pub uses: u64,
    pub max_uses: Option<u64>,
    pub expires_at: Option<u64>,
    pub revoked: bool,
    pub created_at: u64,
}

impl Invite {
    pub fn state(&self, now: u64) -> InviteState {
        if self.revoked {
            InviteState::Revoked
        } else if self.expires_at.is_some_and(|at| at <= now) {
            InviteState::Expired
        } else if self.max_uses.is_some_and(|max| self.uses >= max) {
            InviteState::UsedUp
        } else {
            InviteState::Active
        }
    }

    pub fn view(&self, now: u64) -> InviteView {
        InviteView {
            id: self.id.clone(),
            channel_id: self.channel_id.clone(),
            uses: self.uses,
            max_uses: self.max_uses,
            expires_at: self.expires_at,
            revoked: self.revoked,
            created_at: self.created_at,
            state: self.state(now),
        }
    }
}

const INVITE_COLUMNS: &str = "id, channel_id, uses, max_uses, expires_at, revoked, created_at";

fn invite_from_row(row: &Row<'_>) -> rusqlite::Result<Invite> {
    Ok(Invite {
        id: row.get(0)?,
        channel_id: row.get(1)?,
        uses: row.get(2)?,
        max_uses: row.get(3)?,
        expires_at: row.get(4)?,
        revoked: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// A fresh code, `XXXX-XXXX-XXXX`.
fn new_code() -> Result<String> {
    let mut bytes = [0u8; CODE_SYMBOLS];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    let mut code = String::with_capacity(CODE_SYMBOLS + 2);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        // 256 is a multiple of 32, so the low five bits are uniform.
        code.push(char::from(CODE_ALPHABET[usize::from(byte & 0x1f)]));
    }
    Ok(code)
}

/// The canonical form of a typed code: case, hyphens and spaces do not
/// matter, and the letters people confuse with digits (O, I, L) count as
/// those digits. `None` when it cannot be a code at all.
pub fn normalize_code(typed: &str) -> Option<String> {
    if typed.len() > 64 {
        return None;
    }
    let mut code = String::with_capacity(CODE_SYMBOLS);
    for ch in typed.chars() {
        let symbol = match ch.to_ascii_uppercase() {
            '-' | ' ' | '\t' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            other if other.is_ascii() && CODE_ALPHABET.contains(&(other as u8)) => other,
            _ => return None,
        };
        code.push(symbol);
    }
    (code.len() == CODE_SYMBOLS).then_some(code)
}

fn code_hash(normalized: &str) -> String {
    secret_hash(&format!("channel-invite:{normalized}"))
}

/// Creates an invite and returns it with its code, which is not kept.
pub fn insert_invite(
    c: &Connection,
    channel_id: &str,
    max_uses: Option<u64>,
    expires_at: Option<u64>,
    now: u64,
) -> Result<(Invite, String)> {
    let invite = Invite {
        id: new_id("ci"),
        channel_id: channel_id.to_owned(),
        uses: 0,
        max_uses,
        expires_at,
        revoked: false,
        created_at: now,
    };
    // A collision of 60-bit codes is not going to happen; retry anyway
    // rather than fail.
    for _ in 0..3 {
        let code = new_code()?;
        let normalized = normalize_code(&code).ok_or_else(|| Error::internal("bad code"))?;
        let inserted = c.execute(
            "INSERT INTO channel_invites (id, channel_id, code_hash, uses, max_uses, expires_at,
                                          revoked, created_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, 0, ?6)",
            params![
                invite.id,
                invite.channel_id,
                code_hash(&normalized),
                invite.max_uses,
                invite.expires_at,
                now
            ],
        );
        match inserted.map_err(|e| conflict_on_unique(e, "duplicate invite code")) {
            Ok(_) => return Ok((invite, code)),
            Err(Error::Conflict(_)) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(Error::internal("could not create a unique invite code"))
}

pub fn invite_by_id(c: &Connection, id: &str) -> Result<Option<Invite>> {
    Ok(c.query_row(
        &format!("SELECT {INVITE_COLUMNS} FROM channel_invites WHERE id = ?1"),
        [id],
        invite_from_row,
    )
    .optional()?)
}

/// The invite a typed code belongs to, whatever its state.
pub fn invite_by_code(c: &Connection, typed: &str) -> Result<Option<Invite>> {
    let Some(normalized) = normalize_code(typed) else {
        return Ok(None);
    };
    Ok(c.query_row(
        &format!("SELECT {INVITE_COLUMNS} FROM channel_invites WHERE code_hash = ?1"),
        [code_hash(&normalized)],
        invite_from_row,
    )
    .optional()?)
}

/// A channel's invites, newest first.
pub fn invites(c: &Connection, channel_id: &str) -> Result<Vec<Invite>> {
    let mut statement = c.prepare(&format!(
        "SELECT {INVITE_COLUMNS} FROM channel_invites WHERE channel_id = ?1
         ORDER BY created_at DESC, id DESC"
    ))?;
    let rows = statement
        .query_map([channel_id], invite_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Counts one use if the invite is still usable at `now`; false otherwise.
/// One statement, so two sign-ups cannot both take the last use.
pub fn use_invite(c: &Connection, id: &str, now: u64) -> Result<bool> {
    let changed = c.execute(
        "UPDATE channel_invites SET uses = uses + 1
         WHERE id = ?1 AND revoked = 0
           AND (max_uses IS NULL OR uses < max_uses)
           AND (expires_at IS NULL OR expires_at > ?2)",
        params![id, now],
    )?;
    Ok(changed == 1)
}

pub fn revoke_invite(c: &Connection, id: &str) -> Result<Invite> {
    let changed = c.execute("UPDATE channel_invites SET revoked = 1 WHERE id = ?1", [id])?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    invite_by_id(c, id)?.ok_or(Error::NotFound)
}
