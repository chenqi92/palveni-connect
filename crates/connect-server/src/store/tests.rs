//! Opening databases written by earlier versions.

use palveni_connect_proto::api::DataRelayMode;
use rusqlite::{Connection, params};

use super::*;
use crate::store::users;

/// The schema of version 1 as released (before sign-in tickets were added),
/// frozen here: migrations must keep working on databases written with it.
const V1_SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS users (
    id                 TEXT PRIMARY KEY,
    username           TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash      TEXT NOT NULL,
    is_admin           INTEGER NOT NULL DEFAULT 0,
    disabled           INTEGER NOT NULL DEFAULT 0,
    data_relay_allowed INTEGER NOT NULL DEFAULT 0,
    created_at         INTEGER NOT NULL
);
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
    addr_json     TEXT,
    services_json TEXT
);
CREATE INDEX IF NOT EXISTS devices_user ON devices(user_id, kind);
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
    expires_at       INTEGER NOT NULL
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
CREATE TABLE IF NOT EXISTS audit (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    user_id TEXT,
    action  TEXT NOT NULL,
    detail  TEXT
);
";

/// A version 1 database file with two accounts, a session and an audit entry.
fn version_1_database(dir: &tempfile::TempDir, user_version: i64) -> std::path::PathBuf {
    let path = dir.path().join("connect.sqlite3");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(V1_SCHEMA).unwrap();
    c.pragma_update(None, "user_version", user_version).unwrap();
    for (id, name, relay) in [("u_alice", "alice", true), ("u_bob", "bob", false)] {
        c.execute(
            "INSERT INTO users (id, username, password_hash, is_admin, disabled,
                                data_relay_allowed, created_at)
             VALUES (?1, ?2, 'hash', 0, 0, ?3, 1700000000)",
            params![id, name, relay],
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, created_at, expires_at)
         VALUES ('t', 'u_alice', 1, 4000000000)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO audit (at, user_id, action, detail) VALUES (1, 'u_alice', 'user.create', '')",
        [],
    )
    .unwrap();
    path
}

fn columns(store: &Store, table: &str) -> Vec<String> {
    store
        .call_blocking(|c| {
            let mut statement = c.prepare(&format!("PRAGMA table_info({table})"))?;
            let names = statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(names)
        })
        .unwrap()
}

fn user_version(store: &Store) -> i64 {
    store
        .call_blocking(|c| Ok(c.query_row("PRAGMA user_version", [], |row| row.get(0))?))
        .unwrap()
}

fn check_migrated(store: &Store) {
    assert_eq!(user_version(store), SCHEMA_VERSION);
    let user_columns = columns(store, "users");
    assert!(user_columns.contains(&"channel_id".to_owned()));
    assert!(user_columns.contains(&"data_relay_mode".to_owned()));
    assert!(!user_columns.contains(&"data_relay_allowed".to_owned()));
    // Tables that version 1 lacked are there now.
    for table in [
        "channels",
        "channel_invites",
        "external_identities",
        "ticket_uses",
    ] {
        assert!(!columns(store, table).is_empty(), "{table}");
    }
    let (alice, bob) = store
        .call_blocking(|c| {
            Ok((
                users::by_name(c, "alice")?.unwrap(),
                users::by_name(c, "bob")?.unwrap(),
            ))
        })
        .unwrap();
    // The old allowance became `on`; no allowance became `inherit`.
    assert_eq!(alice.data_relay_mode, DataRelayMode::On);
    assert_eq!(bob.data_relay_mode, DataRelayMode::Inherit);
    assert!(alice.channel_id.is_none() && bob.channel_id.is_none());
    assert!(alice.data_relay_allowed() && !bob.data_relay_allowed());
    // Rows that point at accounts survived.
    let (sessions, audit): (i64, i64) = store
        .call_blocking(|c| {
            Ok((
                c.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?,
                c.query_row("SELECT COUNT(*) FROM audit", [], |row| row.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!((sessions, audit), (1, 1));
    // The new tables work with the migrated accounts.
    store
        .call_blocking(|c| {
            let channel = channels::insert(c, "early", None, true, None, 1)?;
            let changes = users::Changes {
                channel_id: Some(Some(channel.id)),
                ..users::Changes::default()
            };
            let bob = users::update(c, "u_bob", &changes)?;
            assert!(bob.channel_data_relay);
            assert_eq!(bob.channel_name.as_deref(), Some("early"));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_version_1_database_is_migrated_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1_database(&dir, 1);
    let store = Store::open(&path).unwrap();
    check_migrated(&store);
    drop(store);
    // Opening it again changes nothing.
    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    let alice = store
        .call_blocking(|c| users::by_name(c, "alice"))
        .unwrap()
        .unwrap();
    assert_eq!(alice.data_relay_mode, DataRelayMode::On);
}

#[test]
fn a_database_from_before_versioning_counts_as_version_1() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1_database(&dir, 0);
    check_migrated(&Store::open(&path).unwrap());
}

#[test]
fn a_fresh_database_has_the_current_schema() {
    let fresh = Store::open_in_memory().unwrap();
    assert_eq!(user_version(&fresh), SCHEMA_VERSION);
    assert!(columns(&fresh, "users").contains(&"data_relay_mode".to_owned()));
    assert!(!columns(&fresh, "users").contains(&"data_relay_allowed".to_owned()));
    // The same columns as a migrated database, in the same order.
    let dir = tempfile::tempdir().unwrap();
    let migrated = Store::open(&version_1_database(&dir, 1)).unwrap();
    for table in ["users", "channels", "channel_invites"] {
        assert_eq!(columns(&fresh, table), columns(&migrated, table), "{table}");
    }
}

#[test]
fn a_newer_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let c = Connection::open(&path).unwrap();
    c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(c);
    assert!(Store::open(&path).is_err());
}

#[test]
fn a_failed_migration_leaves_the_database_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1_database(&dir, 1);
    // Make the last step fail: a table already holds the name of an index
    // the schema creates.
    let c = Connection::open(&path).unwrap();
    c.execute_batch("CREATE TABLE users_channel (x INTEGER);")
        .unwrap();
    drop(c);
    assert!(Store::open(&path).is_err());
    let c = Connection::open(&path).unwrap();
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let allowed: i64 = c
        .query_row(
            "SELECT data_relay_allowed FROM users WHERE id = 'u_alice'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(allowed, 1);
}
