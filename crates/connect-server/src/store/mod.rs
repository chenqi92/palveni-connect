//! SQLite storage.
//!
//! All SQL lives under this module. Functions take a `&Connection` (or a
//! transaction, which derefs to one) and the current time, so the policy
//! layer can be tested synchronously against an in-memory database.

pub mod challenges;
pub mod channels;
pub mod devices;
pub mod edges;
pub mod enroll;
pub mod family;
pub mod identities;
pub mod internal_tokens;
pub mod products;
pub mod relay_status;
pub mod revocations;
pub mod sessions;
pub mod settings;
pub mod shares;
pub mod users;
pub mod views;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// Version 2 added registration channels and the per-account data-relay
/// mode (see [`TO_VERSION_2`]). Version 3 keeps only the home relay of each
/// node and wipes the network addresses earlier versions stored (see
/// [`TO_VERSION_3`]). Version 4 added the internal API's service tokens and
/// records who made a change without an account here (see [`TO_VERSION_4`]).
/// Version 5 gave enrollments a full code next to the short one, and the
/// network the node started from (see [`TO_VERSION_5`]). Version 6 adds
/// device-restricted shares, product policies and owner relay allowances.
/// Older servers must refuse this database: they cannot enforce these limits.
pub const SCHEMA_VERSION: i64 = 6;

/// The current schema. Every statement is idempotent: it creates what an
/// existing database lacks once its tables were brought up to date by the
/// steps below.
const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS channels (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL UNIQUE COLLATE NOCASE,
    note           TEXT,
    data_relay     INTEGER NOT NULL DEFAULT 0,
    signup_enabled INTEGER NOT NULL DEFAULT 1,
    max_accounts   INTEGER,
    disabled       INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS channel_invites (
    id         TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    code_hash  TEXT NOT NULL UNIQUE,
    uses       INTEGER NOT NULL DEFAULT 0,
    max_uses   INTEGER,
    expires_at INTEGER,
    revoked    INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS channel_invites_channel ON channel_invites(channel_id);
CREATE TABLE IF NOT EXISTS users (
    id              TEXT PRIMARY KEY,
    username        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash   TEXT NOT NULL,
    is_admin        INTEGER NOT NULL DEFAULT 0,
    disabled        INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    channel_id      TEXT REFERENCES channels(id) ON DELETE SET NULL,
    data_relay_mode TEXT NOT NULL DEFAULT 'inherit'
                    CHECK (data_relay_mode IN ('inherit', 'on', 'off'))
);
CREATE INDEX IF NOT EXISTS users_channel ON users(channel_id);
CREATE INDEX IF NOT EXISTS users_created ON users(created_at, id);
CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user_id);
CREATE TABLE IF NOT EXISTS devices (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('client', 'node')),
    endpoint_id   TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    platform      TEXT,
    token_hash    TEXT UNIQUE,
    created_at    INTEGER NOT NULL,
    last_seen_at  INTEGER,
    services_json TEXT,
    relay_url     TEXT
);
CREATE INDEX IF NOT EXISTS devices_user ON devices(user_id, kind);
CREATE TABLE IF NOT EXISTS session_devices (
    session TEXT PRIMARY KEY REFERENCES sessions(token_hash) ON DELETE CASCADE,
    device TEXT REFERENCES devices(id) ON DELETE SET NULL
);
CREATE TABLE IF NOT EXISTS node_backup_relays (
    node_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    url TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS challenges (
    challenge  TEXT PRIMARY KEY,
    purpose    TEXT NOT NULL,
    user_id    TEXT,
    expires_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS enrollments (
    id               TEXT PRIMARY KEY,
    user_code        TEXT NOT NULL UNIQUE,
    poll_secret_hash TEXT NOT NULL,
    endpoint_id      TEXT NOT NULL,
    name             TEXT NOT NULL,
    platform         TEXT,
    status           TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'claimed')),
    user_id          TEXT REFERENCES users(id) ON DELETE CASCADE,
    device_id        TEXT,
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER NOT NULL,
    full_code_hash   TEXT,
    origin_network   TEXT
);
CREATE TABLE IF NOT EXISTS enroll_keys (
    key_hash   TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS shares (
    id              TEXT PRIMARY KEY,
    node_id         TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    grantee_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    services_json   TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    expires_at      INTEGER,
    UNIQUE (node_id, grantee_user_id)
);
CREATE INDEX IF NOT EXISTS shares_grantee ON shares(grantee_user_id);
CREATE TABLE IF NOT EXISTS revocations (
    seq                INTEGER PRIMARY KEY AUTOINCREMENT,
    node_id            TEXT NOT NULL,
    client_endpoint_id TEXT NOT NULL,
    created_at         INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS revocations_node ON revocations(node_id, seq);
CREATE TABLE IF NOT EXISTS edges (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL UNIQUE COLLATE NOCASE,
    region            TEXT,
    relays_json       TEXT NOT NULL,
    enabled           INTEGER NOT NULL DEFAULT 1,
    status            TEXT NOT NULL CHECK (status IN ('invited', 'joined')),
    invite_hash       TEXT UNIQUE,
    invite_expires_at INTEGER,
    token_hash        TEXT UNIQUE,
    created_at        INTEGER NOT NULL,
    last_seen_at      INTEGER,
    version           TEXT
);
CREATE TABLE IF NOT EXISTS external_identities (
    provider     TEXT NOT NULL,
    subject      TEXT NOT NULL,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER,
    PRIMARY KEY (provider, subject)
);
CREATE INDEX IF NOT EXISTS external_identities_user ON external_identities(user_id);
CREATE TABLE IF NOT EXISTS ticket_uses (
    provider   TEXT NOT NULL,
    jti        TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (provider, jti)
);
CREATE TABLE IF NOT EXISTS relay_status (
    source         TEXT PRIMARY KEY,
    version        TEXT,
    started_at     INTEGER,
    reported_at    INTEGER NOT NULL,
    signal_clients INTEGER,
    data_clients   INTEGER,
    control_rtt_ms INTEGER
);
CREATE TABLE IF NOT EXISTS audit (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    user_id TEXT,
    action  TEXT NOT NULL,
    detail  TEXT,
    actor   TEXT
);
CREATE TABLE IF NOT EXISTS internal_tokens (
    id           TEXT PRIMARY KEY,
    label        TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    revoked_at   INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS internal_tokens_label ON internal_tokens(label)
    WHERE revoked_at IS NULL;
";

/// Shared handle to the database.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(Error::internal)?;
        }
        restrict_permissions(path)?;
        let conn = Connection::open(path)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // Cascading deletes can spill a statement journal to /tmp even in
        // WAL mode. A read-only container may only have a writable data volume.
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        // Deleted rows (sessions, tokens, wiped addresses) are overwritten
        // with zeros instead of lingering in free space of the file.
        conn.pragma_update(None, "secure_delete", true)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Runs `f` on a blocking thread with exclusive access to the connection.
    pub async fn call<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut Connection) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut guard)
        })
        .await
        .map_err(Error::internal)?
    }

    /// Synchronous access, for the command line and for tests.
    pub fn call_blocking<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut Connection) -> Result<R>,
    {
        let mut guard = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }
}

/// Version 1 to 2: accounts gain a channel and a three-way data-relay mode
/// that replaces the old yes/no allowance (yes becomes `on`, no becomes
/// `inherit`). The channel tables themselves come from [`SCHEMA`].
const TO_VERSION_2: &str = r"
ALTER TABLE users ADD COLUMN channel_id TEXT REFERENCES channels(id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN data_relay_mode TEXT NOT NULL DEFAULT 'inherit'
    CHECK (data_relay_mode IN ('inherit', 'on', 'off'));
UPDATE users SET data_relay_mode = 'on' WHERE data_relay_allowed = 1;
ALTER TABLE users DROP COLUMN data_relay_allowed;
";

/// Version 2 to 3: a node's home relay gets a column of its own, and the
/// `addr_json` column, which also held the direct addresses older nodes
/// reported (their public and home-network IP addresses), is emptied and
/// dropped. With `secure_delete` on, the old values are overwritten in the
/// file; [`migrate`] then empties the write-ahead log, which may still hold
/// earlier copies of those pages.
const TO_VERSION_3: &str = r"
ALTER TABLE devices ADD COLUMN relay_url TEXT;
UPDATE devices SET relay_url = json_extract(addr_json, '$.relayUrl')
    WHERE addr_json IS NOT NULL AND json_valid(addr_json);
UPDATE devices SET addr_json = NULL;
ALTER TABLE devices DROP COLUMN addr_json;
";

/// Version 3 to 4: audit records name who made a change when that was not
/// an account here (an internal API token and the person at the operator's
/// site who used it). The `internal_tokens` table comes from [`SCHEMA`].
const TO_VERSION_4: &str = r"
ALTER TABLE audit ADD COLUMN actor TEXT;
";

/// Version 4 to 5: the code a node shows grew from 8 to 16 symbols.
/// `user_code` keeps the hash of the first 8, the short code, which finds the
/// enrollment (and which is all that earlier enrollments have);
/// `full_code_hash` holds the hash of all 16. `origin_network` is a keyed
/// hash of the network the node started from, against which a short code is
/// checked (see `enroll::NetworkKey`). Earlier enrollments have neither, so
/// their short code counts from no network; they expire within minutes.
const TO_VERSION_5: &str = r"
ALTER TABLE enrollments ADD COLUMN full_code_hash TEXT;
ALTER TABLE enrollments ADD COLUMN origin_network TEXT;
";

/// Brings the schema up to [`SCHEMA_VERSION`] in one transaction, so a
/// failed step leaves the database as it was. `PRAGMA user_version` says
/// which steps an existing database still needs; a database that has tables
/// but no version predates versioning and counts as version 1.
fn migrate(conn: &mut Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(Error::Internal(format!(
            "database schema {version} is newer than this server ({SCHEMA_VERSION})"
        )));
    }
    if version == SCHEMA_VERSION {
        // Tables and indexes added without a version bump (the index of
        // accounts by creation time) still appear.
        conn.execute_batch(SCHEMA)?;
        family::init(conn)?;
        products::init(conn)?;
        crate::quota::init(conn)?;
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let has_users: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'users')",
        [],
        |row| row.get(0),
    )?;
    let version = if version == 0 && has_users {
        1
    } else {
        version
    };
    if version == 1 {
        tx.execute_batch(TO_VERSION_2)?;
    }
    let wipes_addresses = (1..=2).contains(&version);
    if wipes_addresses {
        tx.execute_batch(TO_VERSION_3)?;
    }
    if (1..=3).contains(&version) {
        tx.execute_batch(TO_VERSION_4)?;
    }
    if (1..=4).contains(&version) {
        tx.execute_batch(TO_VERSION_5)?;
    }
    tx.execute_batch(SCHEMA)?;
    family::init(&tx)?;
    products::init(&tx)?;
    crate::quota::init(&tx)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    if wipes_addresses {
        // The write-ahead log may still hold page images with the old
        // addresses; fold it into the database and truncate it. Another
        // process holding the database open (a console) can prevent the
        // truncation; the log is then reused and overwritten over time.
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
    Ok(())
}

/// Creates the database file readable only by its owner (SQLite gives the
/// WAL and shared-memory files the same mode). It holds password hashes and
/// pending enrollments (and no network addresses of nodes: of the network a
/// pending enrollment started from, only a hash under a key that never leaves
/// the server's memory).
fn restrict_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if !path.exists() {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .map_err(Error::internal)?;
        }
        let mode = std::fs::metadata(path)
            .map_err(Error::internal)?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(Error::internal)?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Audit records are kept this long.
pub const AUDIT_RETENTION_SECS: u64 = 180 * 24 * 3600;

pub fn prune_audit(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute(
        "DELETE FROM audit WHERE at < ?1",
        [now.saturating_sub(AUDIT_RETENTION_SECS)],
    )?)
}

/// Who made a change, as the audit log records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditActor<'a> {
    /// An account here (an administrator, or the account itself), or
    /// `None` for the terminal console and the command line.
    Account(Option<&'a str>),
    /// A caller without an account here, by label: an internal API token,
    /// with the operator site's own user when it named one
    /// (`internal:<token label>[/<site user>]`).
    Service(&'a str),
}

/// Appends an audit record made by an account (`None`: the terminal
/// console or the command line).
pub fn audit(
    c: &Connection,
    now: u64,
    user_id: Option<&str>,
    action: &str,
    detail: &str,
) -> Result<()> {
    audit_by(c, now, AuditActor::Account(user_id), action, detail)
}

/// Appends an audit record.
pub fn audit_by(
    c: &Connection,
    now: u64,
    actor: AuditActor<'_>,
    action: &str,
    detail: &str,
) -> Result<()> {
    let (user_id, label) = match actor {
        AuditActor::Account(user_id) => (user_id, None),
        AuditActor::Service(label) => (None, Some(label)),
    };
    c.execute(
        "INSERT INTO audit (at, user_id, action, detail, actor) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![now, user_id, action, detail, label],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub at: u64,
    pub user_id: Option<String>,
    pub action: String,
    pub detail: Option<String>,
    /// Who made it, when that was not an account (see [`AuditActor::Service`]).
    pub actor: Option<String>,
}

/// The most recent audit records, newest first.
pub fn recent_audit(c: &Connection, limit: usize) -> Result<Vec<AuditEntry>> {
    let mut statement = c.prepare(
        "SELECT at, user_id, action, detail, actor FROM audit ORDER BY seq DESC LIMIT ?1",
    )?;
    let entries = statement
        .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(AuditEntry {
                at: row.get(0)?,
                user_id: row.get(1)?,
                action: row.get(2)?,
                detail: row.get(3)?,
                actor: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(entries)
}

/// A fresh, time-ordered row id with a type prefix (`u_`, `d_`, `s_`…).
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::now_v7().simple())
}

/// A random bearer secret: `prefix_` followed by 32 random bytes in base64url.
pub fn new_secret(prefix: &str) -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    Ok(format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(bytes)))
}

#[cfg(test)]
mod tests;

/// Secrets are stored only as SHA-256 hashes.
pub fn secret_hash(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}
