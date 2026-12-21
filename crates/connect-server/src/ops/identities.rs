//! Signing in with tickets from identity providers, and linking identities.

use palveni_connect_proto::api::{DataRelayMode, LinkedIdentity, Session};
use palveni_connect_proto::ticket::{TicketClaims, TicketError, TicketRules, verify_ticket};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::open_session;
use crate::config::IdentityProvider;
use crate::error::{Error, Result};
use crate::store::users::{self, User};
use crate::store::{AuditActor, audit, audit_by, channels, identities, products, secret_hash};

/// Accounts created through a provider cannot sign in with a password.
pub const NO_PASSWORD: &str = "!";

/// Both audiences require the same trusted key, issuer and ticket lifetime.
/// A server that only accepts the normal audience cannot redeem test tickets.
pub(crate) fn verify(provider: &IdentityProvider, ticket: &str, now: u64) -> Result<TicketClaims> {
    let rules = TicketRules {
        key: &provider.public_key,
        issuer: provider.issuer(),
        audience: &provider.audience,
        max_lifetime_secs: 900,
    };
    let verified = match verify_ticket(ticket, &rules, now) {
        Err(TicketError::WrongAudience) if provider.id == products::TEST_PROVIDER => {
            let test = TicketRules {
                audience: &format!("{}:device-test", provider.audience),
                ..rules
            };
            verify_ticket(ticket, &test, now)
        }
        result => result,
    };
    verified.map_err(|error| {
        tracing::debug!(provider = %provider.id, %error, "ticket refused");
        Error::Unauthorized
    })
}

fn device_test(provider: &IdentityProvider, claims: &TicketClaims) -> Result<bool> {
    let app = products::test_app(&provider.id, &claims.sub).map_err(|_| Error::Unauthorized)?;
    let test_plan = claims.plan.as_deref() == Some("device-test");
    if claims.aud == provider.audience {
        if app.is_some() || (provider.id == products::TEST_PROVIDER && test_plan) {
            return Err(Error::Unauthorized);
        }
        return Ok(false);
    }
    if app.is_some()
        && app == claims.app.as_deref()
        && claims.aud == format!("{}:device-test", provider.audience)
        && test_plan
        && claims.tier == Some(0)
        && claims.relay != Some(true)
    {
        return Ok(true);
    }
    Err(Error::Unauthorized)
}

/// Subjects as the internal API takes them: what tickets carry in `sub`
/// (1-256 bytes), without control characters.
pub fn validate_subject(subject: &str) -> Result<()> {
    if subject.is_empty() || subject.len() > 256 || subject.chars().any(char::is_control) {
        return Err(Error::invalid(
            "the subject is the provider's id for the person: 1-256 bytes, no control characters",
        ));
    }
    Ok(())
}

/// A readable, stable username for an identity: `<provider>-<10 hex>`.
fn username_for(provider: &str, subject: &str, attempt: u32) -> String {
    let digest = hex::encode(Sha256::digest(subject.as_bytes()));
    let prefix: String = provider.chars().take(18).collect();
    match attempt {
        0 => format!("{prefix}-{}", &digest[..10]),
        n => format!("{prefix}-{}-{n}", &digest[..10]),
    }
}

/// Signs in with a verified ticket: the linked account, or a new one when
/// the provider allows sign-up. The ticket is accepted once.
pub fn exchange(
    c: &mut Connection,
    provider: &IdentityProvider,
    claims: &TicketClaims,
    now: u64,
) -> Result<Session> {
    let test = device_test(provider, claims)?;
    let tx = c.transaction()?;
    if !identities::consume_ticket(&tx, &provider.id, &claims.jti, claims.exp)? {
        return Err(Error::Unauthorized);
    }
    // An account provisioned ahead of time (see [`provision`]) is found
    // here like any other.
    let user = match identities::user_for(&tx, &provider.id, &claims.sub)? {
        Some(user_id) => users::by_id(&tx, &user_id)?
            .filter(|user| !user.disabled && user.device_test == test && !(test && user.is_admin))
            .ok_or(Error::Unauthorized)?,
        None if test => {
            tx.commit()?;
            return Err(Error::Unauthorized);
        }
        None if provider.allow_signup => {
            let app = claims.app.as_deref();
            match create_account(&tx, provider, app, &claims.sub, now, true)? {
                Ok(user) => {
                    audit(&tx, now, Some(&user.id), "identity.signup", &provider.id)?;
                    user
                }
                Err(reason) => {
                    // Names the channel too: with `app_channels` it depends
                    // on the app.
                    let channel = provider.channel_for(app).unwrap_or_default();
                    audit(
                        &tx,
                        now,
                        None,
                        "identity.signup.refused",
                        &format!("{} {reason} {channel}", provider.id),
                    )?;
                    // Committing keeps the ticket used.
                    tx.commit()?;
                    return Err(Error::forbidden(
                        "new accounts cannot be created through this identity provider right now",
                    ));
                }
            }
        }
        None => {
            // Committing keeps the ticket used.
            tx.commit()?;
            return Err(Error::forbidden(
                "no account is linked to this identity yet: sign in and link it first",
            ));
        }
    };
    let user = apply_relay(&tx, provider, claims, user, now)?;
    let mut session = open_session(&tx, &user, now)?;
    products::remember(
        &tx,
        &session.token,
        &provider.id,
        &claims.sub,
        claims.app.as_deref(),
    )?;
    if test {
        let hash = secret_hash(&session.token);
        let Some(deadline) = products::test_deadline(&tx, &user.id, &hash, now)? else {
            crate::store::sessions::delete(&tx, &session.token)?;
            tx.commit()?;
            return Err(Error::Unauthorized);
        };
        session.expires_at = session.expires_at.min(deadline);
        tx.execute(
            "UPDATE sessions SET expires_at=? WHERE token_hash=?",
            rusqlite::params![session.expires_at, hash],
        )?;
    }
    identities::touch(&tx, &provider.id, &claims.sub, now)?;
    tx.commit()?;
    Ok(session)
}

/// Creates the account of an identity as its first sign-in does: named
/// `<provider>-<first 10 hex digits of SHA-256(subject)>` (with `-1`, `-2`…
/// appended while that name is taken), without a password, in the
/// provider's channel for `app` (see [`IdentityProvider::channel_for`])
/// while that accepts sign-ups. `Ok(Err(reason))` when the channel turns it
/// away. `signing_in` records the link as used now; otherwise it waits for
/// the first sign-in.
fn create_account(
    c: &Connection,
    provider: &IdentityProvider,
    app: Option<&str>,
    subject: &str,
    now: u64,
    signing_in: bool,
) -> Result<std::result::Result<User, &'static str>> {
    let channel_id = match signup_channel(c, provider, app)? {
        Ok(channel_id) => channel_id,
        Err(reason) => return Ok(Err(reason)),
    };
    let mut created = None;
    for attempt in 0..10 {
        let name = username_for(&provider.id, subject, attempt);
        match users::insert_in(c, &name, NO_PASSWORD, false, channel_id.as_deref(), now) {
            Ok(user) => {
                created = Some(user);
                break;
            }
            Err(Error::Conflict(_)) => continue,
            Err(error) => return Err(error),
        }
    }
    let user = created.ok_or_else(|| Error::internal("no free username"))?;
    if signing_in {
        identities::link(c, &provider.id, subject, &user.id, now)?;
    } else {
        identities::link_unseen(c, &provider.id, subject, &user.id, now)?;
    }
    Ok(Ok(user))
}

/// Creates the account of an identity before the person first signs in, so
/// the operator can set it up ahead of time (for example grant the data
/// relay). It is created exactly as that first sign-in would create it
/// (same name, same channel, same channel limits), whether or not the
/// provider allows sign-up through tickets, and that sign-in then finds it.
/// Provisioning names no app, so the account joins the provider's
/// `channel`, never one of its `app_channels`. An identity that already has
/// an account keeps it. Returns the account and whether it was created now.
pub fn provision(
    c: &mut Connection,
    actor: AuditActor<'_>,
    provider: &IdentityProvider,
    subject: &str,
    now: u64,
) -> Result<(User, bool)> {
    validate_subject(subject)?;
    let test = products::test_app(&provider.id, subject)?.is_some();
    let tx = c.transaction()?;
    if let Some(user_id) = identities::user_for(&tx, &provider.id, subject)? {
        let user = users::by_id(&tx, &user_id)?.ok_or(Error::NotFound)?;
        if user.device_test != test {
            return Err(Error::forbidden(
                "identity is not provisioned for this account type",
            ));
        }
        return Ok((user, false));
    }
    match create_account(&tx, provider, None, subject, now, false)? {
        Ok(user) => {
            let user = if test {
                products::mark_device_test(&tx, &user.id)?;
                users::update(
                    &tx,
                    &user.id,
                    &users::Changes {
                        data_relay_mode: Some(DataRelayMode::Off),
                        ..Default::default()
                    },
                )?
            } else {
                user
            };
            audit_by(
                &tx,
                now,
                actor,
                "identity.provision",
                &format!("{} {}", user.id, provider.id),
            )?;
            tx.commit()?;
            Ok((user, true))
        }
        Err(reason) => {
            audit_by(
                &tx,
                now,
                actor,
                "identity.provision.refused",
                &format!("{} {reason}", provider.id),
            )?;
            tx.commit()?;
            let channel = provider.channel.as_deref().unwrap_or_default();
            Err(Error::Conflict(if reason == CHANNEL_MISSING {
                format!("the channel `{channel}` of this identity provider does not exist")
            } else {
                format!(
                    "the channel `{channel}` of this identity provider takes no new accounts \
                     (disabled, sign-up off or full)"
                )
            }))
        }
    }
}

const CHANNEL_MISSING: &str = "channel_missing";

/// The channel new accounts from `provider` for `app` join: none, or the
/// configured one (see [`IdentityProvider::channel_for`]) while that accepts
/// sign-ups (exists, enabled, taking sign-ups, below its account limit).
/// `Err` names why not.
fn signup_channel(
    c: &Connection,
    provider: &IdentityProvider,
    app: Option<&str>,
) -> Result<std::result::Result<Option<String>, &'static str>> {
    let Some(name) = provider.channel_for(app) else {
        return Ok(Ok(None));
    };
    match channels::by_name(c, name)? {
        None => Ok(Err(CHANNEL_MISSING)),
        Some(channel) if channels::accepts_signups(c, &channel)? => Ok(Ok(Some(channel.id))),
        Some(_) => Ok(Err("channel_closed")),
    }
}

/// With `relay_from_ticket`, the ticket sets the account's data-relay mode:
/// a relay grant means `on`, anything else `inherit` (the channel decides).
/// An account an administrator set to `off` stays off: tickets never lift
/// that block.
fn apply_relay(
    c: &Connection,
    provider: &IdentityProvider,
    claims: &TicketClaims,
    user: User,
    now: u64,
) -> Result<User> {
    if user.device_test || !provider.relay_from_ticket || user.data_relay_mode == DataRelayMode::Off
    {
        return Ok(user);
    }
    let wanted = if claims.relay == Some(true) {
        DataRelayMode::On
    } else {
        DataRelayMode::Inherit
    };
    if user.data_relay_mode == wanted {
        return Ok(user);
    }
    let changes = users::Changes {
        data_relay_mode: Some(wanted),
        ..users::Changes::default()
    };
    let updated = users::update(c, &user.id, &changes)?;
    audit(
        c,
        now,
        None,
        "user.relay.from_ticket",
        &format!("{} {} {}", user.id, provider.id, wanted.as_str()),
    )?;
    Ok(updated)
}

/// Links a verified identity to the signed-in account.
pub fn link(
    c: &mut Connection,
    user: &User,
    provider: &IdentityProvider,
    claims: &TicketClaims,
    now: u64,
) -> Result<LinkedIdentity> {
    if user.device_test || device_test(provider, claims)? {
        return Err(Error::forbidden("device test identities cannot be linked"));
    }
    let tx = c.transaction()?;
    if !identities::consume_ticket(&tx, &provider.id, &claims.jti, claims.exp)? {
        return Err(Error::Unauthorized);
    }
    if let Some(existing) = identities::user_for(&tx, &provider.id, &claims.sub)? {
        if existing == user.id {
            tx.commit()?;
            return identities::list_for_user(c, &user.id)?
                .into_iter()
                .find(|identity| identity.provider == provider.id)
                .ok_or(Error::NotFound);
        }
        return Err(Error::Conflict(
            "this identity already signs into another account".into(),
        ));
    }
    identities::link(&tx, &provider.id, &claims.sub, &user.id, now)?;
    let user = apply_relay(&tx, provider, claims, user.clone(), now)?;
    audit(&tx, now, Some(&user.id), "identity.link", &provider.id)?;
    tx.commit()?;
    Ok(LinkedIdentity {
        provider: provider.id.clone(),
        subject: claims.sub.clone(),
        created_at: now,
        last_seen_at: Some(now),
    })
}
