//! The app is established by the ticket issuer. A public client id,
//! invitation, device name or channel must never grant a paid entitlement.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::store::{AuditActor, audit_by, devices, identities, secret_hash, users};
use palveni_connect_proto::api::DeviceKind;

pub const TEST_PROVIDER: &str = "primuse-ai";
pub const TEST_LIFETIME: u64 = 30 * 24 * 3600;

/// Reserved subjects are usable only by explicitly provisioned test accounts.
pub fn test_app<'a>(provider: &str, subject: &'a str) -> Result<Option<&'a str>> {
    if provider != TEST_PROVIDER || !subject.starts_with("device-test:") {
        return Ok(None);
    }
    if let Some((app, id)) = subject["device-test:".len()..].split_once(':')
        && matches!(app, "primuse" | "viozi" | "lineby")
        && id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Ok(Some(app));
    }
    Err(Error::invalid("invalid device test subject"))
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS session_products (
            session TEXT PRIMARY KEY REFERENCES sessions(token_hash) ON DELETE CASCADE,
            provider TEXT NOT NULL, subject TEXT NOT NULL, app TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS device_products (
            device TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
            app TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS product_accounts (
            account TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS device_test_accounts (
            account TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS product_access (
            account TEXT NOT NULL REFERENCES product_accounts(account) ON DELETE CASCADE,
            provider TEXT NOT NULL, subject TEXT NOT NULL, app TEXT NOT NULL,
            enabled INTEGER NOT NULL, expires INTEGER,
            FOREIGN KEY(provider,subject) REFERENCES external_identities(provider,subject) ON DELETE CASCADE,
            PRIMARY KEY (account,provider,subject,app)
        );
        CREATE INDEX IF NOT EXISTS session_product_identity ON session_products(provider,subject);
        CREATE TRIGGER IF NOT EXISTS forget_product_sessions BEFORE DELETE ON external_identities
        BEGIN
            DELETE FROM sessions WHERE token_hash IN (
                SELECT session FROM session_products WHERE provider=OLD.provider AND subject=OLD.subject
            );
        END;
    ",
    )?;
    Ok(())
}

pub fn mark_device_test(c: &Connection, account: &str) -> Result<()> {
    c.execute(
        "INSERT INTO device_test_accounts(account) VALUES(?)",
        [account],
    )?;
    Ok(())
}

/// Check the exact app and sign-in identity, even if an operator removes an
/// entitlement after the ticket has been exchanged.
pub fn test_deadline(
    c: &Connection,
    account: &str,
    session_hash: &str,
    now: u64,
) -> Result<Option<u64>> {
    Ok(c.query_row(
        "SELECT a.expires FROM product_access a
         JOIN session_products p ON p.provider=a.provider AND p.subject=a.subject AND p.app=a.app
         JOIN external_identities i ON i.provider=p.provider AND i.subject=p.subject AND i.user_id=a.account
         WHERE a.account=? AND p.session=? AND a.enabled=1 AND a.expires>? AND a.expires<=?",
        params![account, session_hash, now, now.saturating_add(TEST_LIFETIME)],
        |row| row.get(0),
    ).optional()?)
}

pub fn remember(
    c: &Connection,
    token: &str,
    provider: &str,
    subject: &str,
    app: Option<&str>,
) -> Result<()> {
    if let Some(app) =
        app.filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|v| v.is_ascii_graphic()))
    {
        c.execute(
            "INSERT INTO session_products(session,provider,subject,app) VALUES(?,?,?,?)",
            params![secret_hash(token), provider, subject, app],
        )?;
    }
    Ok(())
}

pub fn bind_device(c: &Connection, token: &str, device: &str) -> Result<()> {
    c.execute(
        "INSERT INTO device_products(device,app) SELECT ?,app FROM session_products WHERE session=?
        ON CONFLICT(device) DO NOTHING",
        params![device, secret_hash(token)],
    )?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Access {
    pub enabled: bool,
    pub expires_at: Option<u64>,
}

/// An operator that opts a user into product checks supplies the complete
/// allowlist. Even unlinking its last identity must not turn off the policy.
pub fn set(
    c: &mut Connection,
    actor: AuditActor<'_>,
    provider: &str,
    subject: &str,
    app: &str,
    access: &Access,
    now: u64,
) -> Result<()> {
    if app.is_empty()
        || app.len() > 128
        || !app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || access.expires_at.is_some_and(|t| t > i64::MAX as u64)
    {
        return Err(Error::invalid("invalid product or expiration"));
    }
    let tx = c.transaction()?;
    let account = identities::user_for(&tx, provider, subject)?.ok_or(Error::NotFound)?;
    let user = users::by_id(&tx, &account)?.ok_or(Error::NotFound)?;
    if user.is_admin {
        return Err(Error::forbidden(
            "administrator accounts are managed on the server",
        ));
    }
    let reserved = test_app(provider, subject)?;
    if user.device_test || reserved.is_some() {
        if !user.device_test
            || reserved != Some(app)
            || (access.enabled
                && !access
                    .expires_at
                    .is_some_and(|end| now < end && end <= now.saturating_add(TEST_LIFETIME)))
        {
            return Err(Error::invalid(
                "device tests require the provisioned app and at most 30 days of access",
            ));
        }
        if !access.enabled {
            super::sessions::delete_for_user(&tx, &account)?;
        } else {
            tx.execute(
                "UPDATE sessions SET expires_at=min(expires_at,?) WHERE user_id=?",
                params![access.expires_at, account],
            )?;
        }
    }
    let first = tx.execute(
        "INSERT OR IGNORE INTO product_accounts(account) VALUES(?)",
        [&account],
    )? > 0;
    let was_enabled: Option<Option<u64>> = tx.query_row(
        "SELECT expires FROM product_access WHERE account=? AND provider=? AND subject=? AND app=? AND enabled=1",
        params![account,provider,subject,app], |r|r.get(0),
    ).optional()?;
    tx.execute(
        "INSERT INTO product_access(account,provider,subject,app,enabled,expires) VALUES(?,?,?,?,?,?)
         ON CONFLICT(account,provider,subject,app) DO UPDATE SET enabled=excluded.enabled,expires=excluded.expires",
        params![account,provider,subject,app,access.enabled,access.expires_at],
    )?;
    // Existing grants may have a later deadline. Revoke on the next node
    // sync; an idempotent entitlement refresh must not interrupt playback.
    if first {
        crate::policy::revoke_user_everywhere(&tx, &account, now)?;
    } else if was_enabled.is_some_and(|end| {
        !access.enabled
            || access
                .expires_at
                .is_some_and(|new| end.is_none_or(|old| new < old))
    }) {
        for client in devices::list_by_kind(&tx, &account, DeviceKind::Client)? {
            let affected: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM device_products WHERE device=? AND app=?)",
                params![client.id, app],
                |r| r.get(0),
            )?;
            if affected {
                crate::policy::revoke_device_everywhere(&tx, &client, now)?;
            }
        }
    }
    audit_by(
        &tx,
        now,
        actor,
        "product.access",
        &format!("{account} {app} {}", access.enabled),
    )?;
    tx.commit()?;
    Ok(())
}

/// The relay authenticates a device, not an HTTP session. Grant issuance
/// additionally checks the exact login identity that holds the entitlement.
pub fn allows_relay(c: &Connection, account: &str, device: &str, now: u64) -> Result<bool> {
    Ok(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM product_accounts WHERE account=?1)
         OR EXISTS(SELECT 1 FROM product_access a JOIN device_products d ON d.app=a.app
            WHERE d.device=?2 AND a.account=?1 AND a.enabled=1 AND (a.expires IS NULL OR a.expires>?3))",
        params![account, device, now], |r|r.get(0),
    )?)
}

/// Old installations and self-hosted password accounts remain usable unless
/// the operator explicitly sets a per-product policy for this account.
pub fn authorize(
    c: &Connection,
    account: &str,
    token: &str,
    device: &str,
    now: u64,
) -> Result<Option<u64>> {
    let hash = secret_hash(token);
    let scoped: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM product_accounts WHERE account=?)",
        [account],
        |row| row.get(0),
    )?;
    let mismatch: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM device_products d JOIN session_products p
            ON p.session=? WHERE d.device=? AND p.app<>d.app)",
        params![hash, device],
        |row| row.get(0),
    )?;
    if mismatch {
        return Err(Error::forbidden("this device belongs to a different app"));
    }
    if !scoped {
        return Ok(None);
    }
    c.query_row("SELECT a.expires FROM product_access a JOIN session_products p
        ON p.app=a.app AND p.provider=a.provider AND p.subject=a.subject
        JOIN external_identities i ON i.provider=p.provider AND i.subject=p.subject AND i.user_id=a.account
        JOIN device_products d ON d.app=p.app
        WHERE p.session=? AND d.device=? AND a.account=? AND a.enabled=1 AND (a.expires IS NULL OR a.expires>?)",
        params![hash,device,account,now+1], |row|row.get(0)).optional()?.ok_or_else(||Error::forbidden("this app has no active access"))
}
