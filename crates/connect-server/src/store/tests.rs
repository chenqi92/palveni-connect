//! Opening databases written by earlier versions.

use palveni_connect_proto::api::DataRelayMode;
use rusqlite::{Connection, params};

use super::*;
use crate::store::{devices, identities, internal_tokens, users, views};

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

/// The schema of version 2 as released, frozen like [`V1_SCHEMA`]: nodes'
/// addresses lived in `devices.addr_json`.
const V2_SCHEMA: &str = r"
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
CREATE TABLE IF NOT EXISTS audit (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    user_id TEXT,
    action  TEXT NOT NULL,
    detail  TEXT
);
";

/// The schema of version 3 as released, frozen like [`V1_SCHEMA`]: no
/// internal API tokens, and audit records name accounts only.
const V3_SCHEMA: &str = r"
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
    detail  TEXT
);
";

/// The schema of version 4 as released, frozen like [`V1_SCHEMA`]: an
/// enrollment's code had 8 symbols, and nothing recorded the network the
/// node started from.
const V4_SCHEMA: &str = r"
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

/// What version 1 and 2 servers stored for a node: its home relay, and the
/// public and home-network addresses it reported.
const OLD_ADDR_JSON: &str = r#"{"relayUrl":"https://east1.relay.example.com/","directAddrs":["203.0.113.77:41641","192.168.77.20:41641","[2001:db8::77]:41641"]}"#;
const OLD_ADDRESSES: [&str; 3] = ["203.0.113.77", "192.168.77.20", "2001:db8::77"];

fn insert_node_with_addresses(c: &Connection, user_id: &str) {
    c.execute(
        "INSERT INTO devices (id, user_id, kind, endpoint_id, name, created_at, last_seen_at,
                              addr_json, services_json)
         VALUES ('d_node', ?1, 'node',
                 '7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2',
                 'home-nas', 1700000000, 1700000100, ?2, '[]')",
        params![user_id, OLD_ADDR_JSON],
    )
    .unwrap();
}

/// The database file and its write-ahead log hold none of the old addresses.
fn assert_no_addresses_on_disk(path: &std::path::Path) {
    for file in [path.to_owned(), path.with_extension("sqlite3-wal")] {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for address in OLD_ADDRESSES {
            assert!(
                !text.contains(address),
                "{address} still in {}",
                file.display()
            );
        }
        assert!(!text.contains("directAddrs"), "{}", file.display());
    }
}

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
    insert_node_with_addresses(&c, "u_alice");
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

/// Nodes keep their home relay and nothing else about where they are.
fn check_addresses_wiped(store: &Store) {
    let device_columns = columns(store, "devices");
    assert!(device_columns.contains(&"relay_url".to_owned()));
    assert!(!device_columns.contains(&"addr_json".to_owned()));
    let node = store
        .call_blocking(|c| devices::by_id(c, "d_node"))
        .unwrap()
        .unwrap();
    assert_eq!(
        node.relay_url.as_deref(),
        Some("https://east1.relay.example.com/")
    );
    assert_eq!(node.last_seen_at, Some(1_700_000_100));
}

fn check_migrated(store: &Store) {
    assert_eq!(user_version(store), SCHEMA_VERSION);
    check_addresses_wiped(store);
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
        "internal_tokens",
        "family_invites",
        "family_devices",
        "product_access",
        "relay_quotas",
    ] {
        assert!(!columns(store, table).is_empty(), "{table}");
    }
    assert!(columns(store, "audit").contains(&"actor".to_owned()));
    let enrollment_columns = columns(store, "enrollments");
    assert!(enrollment_columns.contains(&"full_code_hash".to_owned()));
    assert!(enrollment_columns.contains(&"origin_network".to_owned()));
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
    assert_no_addresses_on_disk(&path);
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
fn a_version_2_database_loses_the_node_addresses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let c = Connection::open(&path).unwrap();
    // As a version 2 server ran it: write-ahead log on.
    c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .unwrap();
    c.execute_batch(V2_SCHEMA).unwrap();
    c.pragma_update(None, "user_version", 2).unwrap();
    c.execute(
        "INSERT INTO users (id, username, password_hash, created_at)
         VALUES ('u_alice', 'alice', 'hash', 1700000000)",
        [],
    )
    .unwrap();
    insert_node_with_addresses(&c, "u_alice");
    // An update, as every sync did: older copies of the row in the file.
    c.execute(
        "UPDATE devices SET last_seen_at = 1700000100, addr_json = ?1",
        [OLD_ADDR_JSON],
    )
    .unwrap();
    drop(c);
    // The check below would see them.
    let before = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
    assert!(OLD_ADDRESSES.iter().all(|address| before.contains(address)));

    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    check_addresses_wiped(&store);
    drop(store);
    assert_no_addresses_on_disk(&path);
    // Opening it again changes nothing.
    let store = Store::open(&path).unwrap();
    check_addresses_wiped(&store);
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
    for table in [
        "users",
        "channels",
        "channel_invites",
        "devices",
        "audit",
        "internal_tokens",
        "enrollments",
    ] {
        assert_eq!(columns(&fresh, table), columns(&migrated, table), "{table}");
    }
}

#[test]
fn a_version_3_database_gains_internal_tokens_and_audit_actors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(V3_SCHEMA).unwrap();
    c.pragma_update(None, "user_version", 3).unwrap();
    c.execute(
        "INSERT INTO users (id, username, password_hash, created_at, data_relay_mode)
         VALUES ('u_alice', 'alice', '!', 1700000000, 'on')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO external_identities (provider, subject, user_id, created_at, last_seen_at)
         VALUES ('palveni-site', '42', 'u_alice', 1700000000, 1700000001)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO audit (at, user_id, action, detail)
         VALUES (1700000000, 'u_alice', 'identity.signup', 'palveni-site')",
        [],
    )
    .unwrap();
    assert!(!{
        let mut statement = c.prepare("PRAGMA table_info(audit)").unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .any(|name| name == "actor")
    });
    drop(c);

    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    assert!(columns(&store, "audit").contains(&"actor".to_owned()));
    assert!(!columns(&store, "internal_tokens").is_empty());
    store
        .call_blocking(|c| {
            // Everything that was there is still there.
            let alice = users::by_name(c, "alice")?.unwrap();
            assert_eq!(alice.data_relay_mode, DataRelayMode::On);
            let link = identities::get(c, "palveni-site", "42")?.unwrap();
            assert_eq!(link.user_id, "u_alice");
            assert_eq!(link.last_seen_at, Some(1_700_000_001));
            // Old records have no service actor; new ones may.
            let (token, secret) = internal_tokens::create(c, "palveni-site", 1_700_000_100)?;
            assert!(internal_tokens::authenticate(c, &secret, 1_700_000_101)?.is_some());
            audit_by(
                c,
                1_700_000_102,
                AuditActor::Service("internal:palveni-site/admin-7"),
                "user.patch",
                "u_alice",
            )?;
            let rows = views::audit(c, 10)?;
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[0].actor_label.as_deref(),
                Some("internal:palveni-site/admin-7")
            );
            assert_eq!(rows[0].actor_id, None);
            assert_eq!(rows[1].actor_label, None);
            assert_eq!(rows[1].actor_name.as_deref(), Some("alice"));
            assert!(token.active());
            Ok(())
        })
        .unwrap();
    drop(store);
    // Opening it again changes nothing.
    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    assert_eq!(
        store
            .call_blocking(|c| internal_tokens::list(c))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn upgrading_version_5_keeps_legacy_shares_account_wide_and_limits_opt_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(V4_SCHEMA).unwrap();
    db.execute_batch(TO_VERSION_5).unwrap();
    db.pragma_update(None, "user_version", 5).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO users (id, username, password_hash, created_at) VALUES
            ('owner','owner','!',1), ('guest','guest','!',1);
        INSERT INTO devices (id,user_id,kind,endpoint_id,name,created_at)
            VALUES ('node','owner','node','old-endpoint','NAS',1);
        INSERT INTO shares (id,node_id,grantee_user_id,services_json,created_at)
            VALUES ('legacy','node','guest','["music"]',1);
    "#,
    )
    .unwrap();
    drop(db);
    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    store
        .call_blocking(|c| {
            let old = shares::active_for(c, "node", "guest", 3)?.unwrap();
            assert_eq!(
                family::visible(c, old.clone(), Some("new-phone"), 3)?,
                Some(old)
            );
            assert_eq!(crate::quota::summary(c, "owner", 3)?.byte_limit, None);
            assert_eq!(
                products::authorize(c, "guest", "old", "new-phone", 3)?,
                None
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_version_4_database_keeps_its_enrollments_and_gains_full_codes() {
    const NOW: u64 = 1_800_000_100;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(V4_SCHEMA).unwrap();
    c.pragma_update(None, "user_version", 4).unwrap();
    for (id, name) in [("u_alice", "alice"), ("u_bob", "bob")] {
        c.execute(
            "INSERT INTO users (id, username, password_hash, created_at)
             VALUES (?1, ?2, '!', 1800000000)",
            params![id, name],
        )
        .unwrap();
    }
    let key = |seed: u8| {
        palveni_connect_proto::SecretIdentity::from_secret_bytes(&[seed; 32])
            .public()
            .to_string()
    };
    c.execute(
        "INSERT INTO devices (id, user_id, kind, endpoint_id, name, created_at)
         VALUES ('d_node', 'u_alice', 'node', ?1, 'nas', 1800000000)",
        [key(1)],
    )
    .unwrap();
    // As version 4 stored them: the hash of an 8-symbol code. One node
    // waits for approval, Alice approved the other.
    for (id, code, seed, status, user, device) in [
        ("e_waiting", "ABCD-EFGH", 2, "pending", None, None),
        (
            "e_done",
            "JKMN-PQRS",
            1,
            "approved",
            Some("u_alice"),
            Some("d_node"),
        ),
    ] {
        c.execute(
            "INSERT INTO enrollments (id, user_code, poll_secret_hash, endpoint_id, name,
                                      status, user_id, device_id, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, 'nas', ?5, ?6, ?7, 1800000000, 1800000600)",
            params![
                id,
                secret_hash(code),
                secret_hash("pcp_secret"),
                key(seed),
                status,
                user,
                device
            ],
        )
        .unwrap();
    }
    drop(c);

    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    let network = enroll::NetworkKey::from_bytes([1; 32]).tag("203.0.113.7".parse().unwrap());
    store
        .call_blocking(|c| {
            let alice = users::by_name(c, "alice")?.unwrap();
            let bob = users::by_name(c, "bob")?.unwrap();
            let waiting = enroll::by_id(c, "e_waiting")?.unwrap();
            assert_eq!(waiting.full_code_hash, None);
            assert_eq!(waiting.origin_network, None);
            // A short code that recorded no network counts from none; and
            // there is no full code to type instead.
            assert!(matches!(
                crate::ops::enroll_approve(c, &alice, "abcd efgh", &network, NOW),
                Err(Error::DifferentNetwork)
            ));
            assert!(matches!(
                crate::ops::enroll_approve(c, &alice, "ABCD-EFGH-ABCD-EFGH", &network, NOW),
                Err(Error::NotFound)
            ));
            // The approved code answers Alice and tells Bob it is taken.
            let node = crate::ops::enroll_approve(c, &alice, "JKMN-PQRS", &network, NOW)?;
            assert_eq!(node.id, "d_node");
            assert!(matches!(
                crate::ops::enroll_approve(c, &bob, "jkmn pqrs", &network, NOW),
                Err(Error::CodeUsed)
            ));
            // New enrollments work beside the old ones.
            let endpoint =
                palveni_connect_proto::SecretIdentity::from_secret_bytes(&[3; 32]).public();
            let started = enroll::insert(c, &endpoint, "attic", None, &network, NOW)?;
            let attic = crate::ops::enroll_approve(c, &bob, &started.code, "elsewhere", NOW)?;
            assert_eq!(attic.name, "attic");
            Ok(())
        })
        .unwrap();
    drop(store);
    // Opening it again changes nothing.
    let store = Store::open(&path).unwrap();
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    let left: i64 = store
        .call_blocking(|c| {
            Ok(c.query_row("SELECT COUNT(*) FROM enrollments", [], |row| row.get(0))?)
        })
        .unwrap();
    assert_eq!(left, 3);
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

#[test]
fn accounts_in_a_migrated_database_go_with_what_they_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&version_1_database(&dir, 1)).unwrap();
    let count =
        |c: &Connection, sql: &str| -> i64 { c.query_row(sql, [], |row| row.get(0)).unwrap() };
    store
        .call_blocking(|c| {
            // Rows in tables of version 1 and of later versions: a share of
            // Alice's node with Bob, her enrollment key and identity link,
            // and a session of Bob's.
            crate::store::shares::upsert(
                c,
                "d_node",
                "u_bob",
                &palveni_connect_proto::ServiceScope::all(),
                None,
                1,
            )?;
            crate::store::enroll::insert_key(c, "u_alice", 1)?;
            identities::link(c, "palveni-site", "42", "u_alice", 1)?;
            c.execute(
                "INSERT INTO sessions (token_hash, user_id, created_at, expires_at)
                 VALUES ('t_bob', 'u_bob', 1, 4000000000)",
                [],
            )?;
            users::delete(c, "u_alice")?;
            Ok(())
        })
        .unwrap();
    store
        .call_blocking(|c| {
            for table in ["sessions", "devices", "enroll_keys", "external_identities"] {
                let left = count(
                    c,
                    &format!("SELECT COUNT(*) FROM {table} WHERE user_id = 'u_alice'"),
                );
                assert_eq!(left, 0, "{table}");
            }
            // The share of her node went with the node.
            assert_eq!(count(c, "SELECT COUNT(*) FROM shares"), 0);
            // Bob stays, and the audit log keeps its record of Alice.
            assert!(users::by_name(c, "bob")?.is_some());
            assert_eq!(
                count(c, "SELECT COUNT(*) FROM sessions WHERE user_id = 'u_bob'"),
                1
            );
            assert_eq!(
                count(c, "SELECT COUNT(*) FROM audit WHERE user_id = 'u_alice'"),
                1
            );
            assert!(matches!(users::delete(c, "u_alice"), Err(Error::NotFound)));
            Ok(())
        })
        .unwrap();
}
