//! Registration channels: managing them and their invite codes, and signing
//! up with a code.
//!
//! While registration is closed, an invite code is the only way to sign up;
//! while it is open, a code is optional and puts the new account in its
//! channel. Every unusable code gets the same answer ([`INVALID_INVITE`]),
//! whatever the reason, so codes cannot be probed for their state.

use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, ChannelView, InviteCreate, InviteCreated, InviteView,
    RegistrationMode, Session,
};
use rusqlite::{Connection, TransactionBehavior};

use super::open_session;
use crate::error::{Error, Result};
use crate::store::channels::{self, Channel, Invite};
use crate::store::{audit, settings, users};

/// The one answer to every code that cannot be used.
pub const INVALID_INVITE: &str = "this invite code is not valid";
/// Upper bound for account and use limits (they are stored as SQLite integers).
const MAX_LIMIT: u64 = 1_000_000_000;

fn check_limit(what: &str, limit: Option<u64>) -> Result<()> {
    if limit.is_some_and(|limit| limit > MAX_LIMIT) {
        return Err(Error::invalid(format!("{what} is at most {MAX_LIMIT}")));
    }
    Ok(())
}

/// Every channel, by name.
pub fn list(c: &Connection, now: u64) -> Result<Vec<ChannelView>> {
    Ok(channels::list(c, now)?
        .into_iter()
        .map(|(channel, accounts, invites)| channel.view(accounts, invites))
        .collect())
}

/// `channel` is an id or a name.
pub fn find(c: &Connection, channel: &str) -> Result<Channel> {
    channels::find(c, channel)?.ok_or(Error::NotFound)
}

pub fn view(c: &Connection, channel_id: &str, now: u64) -> Result<ChannelView> {
    list(c, now)?
        .into_iter()
        .find(|view| view.id == channel_id)
        .ok_or(Error::NotFound)
}

/// `actor_id` is the administrator (or `None` for the command line).
pub fn create(
    c: &Connection,
    actor_id: Option<&str>,
    request: &ChannelCreate,
    now: u64,
) -> Result<ChannelView> {
    check_limit("the account limit", request.max_accounts)?;
    let channel = channels::insert(
        c,
        &request.name,
        request.note.as_deref(),
        request.data_relay,
        request.max_accounts,
        now,
    )?;
    audit(
        c,
        now,
        actor_id,
        "channel.create",
        &format!(
            "{} {} {}",
            channel.id,
            channel.name,
            serde_json::to_string(request).unwrap_or_default()
        ),
    )?;
    view(c, &channel.id, now)
}

/// Changes a channel. Its relay policy reaches running relays the way an
/// account's does: within one revalidation (15 seconds, or at once through
/// the API) and one node sync.
pub fn patch(
    c: &Connection,
    actor_id: Option<&str>,
    channel: &str,
    patch: &ChannelPatch,
    now: u64,
) -> Result<ChannelView> {
    let channel = find(c, channel)?;
    if let Some(limit) = patch.max_accounts {
        check_limit("the account limit", limit)?;
    }
    let changes = channels::Changes {
        note: patch.note.clone(),
        data_relay: patch.data_relay,
        signup_enabled: patch.signup_enabled,
        disabled: patch.disabled,
        max_accounts: patch.max_accounts,
    };
    channels::update(c, &channel.id, &changes)?;
    audit(
        c,
        now,
        actor_id,
        "channel.patch",
        &format!(
            "{} {}",
            channel.id,
            serde_json::to_string(patch).unwrap_or_default()
        ),
    )?;
    view(c, &channel.id, now)
}

/// Creates an invite code for `channel`. The code is in the reply only;
/// the audit record and the database never hold it.
pub fn create_invite(
    c: &Connection,
    actor_id: Option<&str>,
    channel: &str,
    request: &InviteCreate,
    now: u64,
) -> Result<InviteCreated> {
    let channel = find(c, channel)?;
    check_limit("the number of uses", request.max_uses)?;
    if request.max_uses == Some(0) {
        return Err(Error::invalid("an invite allows at least one sign-up"));
    }
    let expires_at = match request.valid_days {
        None => None,
        Some(days @ 1..=channels::MAX_VALID_DAYS) => Some(now + u64::from(days) * 86_400),
        Some(_) => {
            return Err(Error::invalid(format!(
                "invites are valid for 1-{} days",
                channels::MAX_VALID_DAYS
            )));
        }
    };
    let (invite, code) =
        channels::insert_invite(c, &channel.id, request.max_uses, expires_at, now)?;
    audit(
        c,
        now,
        actor_id,
        "channel.invite.create",
        &format!(
            "{} {} {}",
            invite.id,
            channel.id,
            serde_json::to_string(request).unwrap_or_default()
        ),
    )?;
    Ok(InviteCreated {
        code,
        invite: invite.view(now),
    })
}

/// A channel's invites, newest first, without their codes.
pub fn invites(c: &Connection, channel: &str, now: u64) -> Result<Vec<InviteView>> {
    let channel = find(c, channel)?;
    Ok(channels::invites(c, &channel.id)?
        .iter()
        .map(|invite| invite.view(now))
        .collect())
}

/// Revokes an invite; accounts created with it stay.
pub fn revoke_invite(
    c: &Connection,
    actor_id: Option<&str>,
    invite_id: &str,
    now: u64,
) -> Result<InviteView> {
    let invite = channels::revoke_invite(c, invite_id)?;
    audit(
        c,
        now,
        actor_id,
        "channel.invite.revoke",
        &format!("{} {}", invite.id, invite.channel_id),
    )?;
    Ok(invite.view(now))
}

/// Why a code was refused: written to the audit log when the code belongs to
/// a real invite, never told to the caller.
fn refusal(
    invite: &Invite,
    channel: Option<&Channel>,
    c: &Connection,
    now: u64,
) -> Result<Option<&'static str>> {
    let reason = match (invite.state(now), channel) {
        (_, None) => "channel_missing",
        (palveni_connect_proto::api::InviteState::Active, Some(channel)) => {
            if channel.disabled {
                "channel_disabled"
            } else if !channel.signup_enabled {
                "signup_disabled"
            } else if !channels::accepts_signups(c, channel)? {
                "channel_full"
            } else {
                return Ok(None);
            }
        }
        (state, Some(_)) => state.as_str(),
    };
    Ok(Some(reason))
}

/// The invite and channel a code opens an account in, or the uniform
/// refusal. Refusals of real invites are audited.
fn admit(c: &Connection, code: &str, now: u64) -> Result<(Invite, Channel)> {
    let Some(invite) = channels::invite_by_code(c, code)? else {
        return Err(Error::forbidden(INVALID_INVITE));
    };
    let channel = channels::by_id(c, &invite.channel_id)?;
    match refusal(&invite, channel.as_ref(), c, now)? {
        None => Ok((invite, channel.ok_or(Error::NotFound)?)),
        Some(reason) => {
            audit(
                c,
                now,
                None,
                "user.signup.refused",
                &format!("{} {reason}", invite.id),
            )?;
            Err(Error::forbidden(INVALID_INVITE))
        }
    }
}

/// Checks a code without using it, so a bad code is turned away before the
/// password is hashed. [`sign_up`] checks again.
pub fn check_invite(c: &Connection, code: &str, now: u64) -> Result<()> {
    admit(c, code, now).map(drop)
}

/// Creates an account (password already hashed) and signs it in. With a
/// code, the account joins the code's channel and the code loses one use, in
/// the same transaction as the account; a taken username uses nothing.
pub fn sign_up(
    c: &mut Connection,
    username: &str,
    password_hash: &str,
    invite_code: Option<&str>,
    now: u64,
) -> Result<Session> {
    users::validate_username(username)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let joined = match invite_code {
        None if settings::load(&tx)?.registration != RegistrationMode::Open => {
            return Err(Error::forbidden("registration is closed on this server"));
        }
        None => None,
        Some(code) => {
            let admitted = admit(&tx, code, now).and_then(|(invite, channel)| {
                if channels::use_invite(&tx, &invite.id, now)? {
                    Ok((invite, channel))
                } else {
                    Err(Error::forbidden(INVALID_INVITE))
                }
            });
            match admitted {
                Ok(found) => Some(found),
                Err(error) => {
                    // Keeps the audit record of the refusal.
                    tx.commit()?;
                    return Err(error);
                }
            }
        }
    };
    let user = users::insert_in(
        &tx,
        username,
        password_hash,
        false,
        joined.as_ref().map(|(_, channel)| channel.id.as_str()),
        now,
    )?;
    let detail = match &joined {
        Some((invite, channel)) => format!("{} {}", channel.id, invite.id),
        None => "open".to_owned(),
    };
    audit(&tx, now, Some(&user.id), "user.signup", &detail)?;
    let session = open_session(&tx, &user, now)?;
    tx.commit()?;
    Ok(session)
}
