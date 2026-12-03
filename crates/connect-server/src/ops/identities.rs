//! Signing in with tickets from identity providers, and linking identities.

use palveni_connect_proto::api::{DataRelayMode, LinkedIdentity, Session};
use palveni_connect_proto::ticket::TicketClaims;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::open_session;
use crate::config::IdentityProvider;
use crate::error::{Error, Result};
use crate::store::users::{self, User};
use crate::store::{audit, channels, identities};

/// Accounts created through a provider cannot sign in with a password.
pub const NO_PASSWORD: &str = "!";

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
    let tx = c.transaction()?;
    if !identities::consume_ticket(&tx, &provider.id, &claims.jti, claims.exp)? {
        return Err(Error::Unauthorized);
    }
    let user = match identities::user_for(&tx, &provider.id, &claims.sub)? {
        Some(user_id) => users::by_id(&tx, &user_id)?
            .filter(|user| !user.disabled)
            .ok_or(Error::Unauthorized)?,
        None if provider.allow_signup => {
            let channel_id = match signup_channel(&tx, provider)? {
                Ok(channel_id) => channel_id,
                Err(reason) => {
                    audit(
                        &tx,
                        now,
                        None,
                        "identity.signup.refused",
                        &format!("{} {reason}", provider.id),
                    )?;
                    // Committing keeps the ticket used.
                    tx.commit()?;
                    return Err(Error::forbidden(
                        "new accounts cannot be created through this identity provider right now",
                    ));
                }
            };
            let mut created = None;
            for attempt in 0..10 {
                let name = username_for(&provider.id, &claims.sub, attempt);
                match users::insert_in(&tx, &name, NO_PASSWORD, false, channel_id.as_deref(), now) {
                    Ok(user) => {
                        created = Some(user);
                        break;
                    }
                    Err(Error::Conflict(_)) => continue,
                    Err(error) => return Err(error),
                }
            }
            let user = created.ok_or_else(|| Error::internal("no free username"))?;
            identities::link(&tx, &provider.id, &claims.sub, &user.id, now)?;
            audit(&tx, now, Some(&user.id), "identity.signup", &provider.id)?;
            user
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
    identities::touch(&tx, &provider.id, &claims.sub, now)?;
    let session = open_session(&tx, &user, now)?;
    tx.commit()?;
    Ok(session)
}

/// The channel new accounts from `provider` join: none, or its configured
/// channel while that accepts sign-ups (exists, enabled, taking sign-ups,
/// below its account limit). `Err` names why not.
fn signup_channel(
    c: &Connection,
    provider: &IdentityProvider,
) -> Result<std::result::Result<Option<String>, &'static str>> {
    let Some(name) = &provider.channel else {
        return Ok(Ok(None));
    };
    match channels::by_name(c, name)? {
        None => Ok(Err("channel_missing")),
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
    if !provider.relay_from_ticket || user.data_relay_mode == DataRelayMode::Off {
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
