//! The accounts of the configured identity providers, by account rather than
//! by identity: the operator's website lists them (newest first, a page at a
//! time), changes their data-relay mode or disables them, and deletes them.
//!
//! The internal API reaches only accounts linked to an identity at one of
//! the identity providers configured here: any other account answers
//! [`Error::NotFound`], as an unknown id does. Administrator accounts are
//! listed but changed on the server only ([`Error::Forbidden`]).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use palveni_connect_proto::api::{AdminUserPatch, DataRelayMode};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{ADMINISTRATORS_ON_SERVER_ONLY, IdentityPatch, Removed};
use crate::error::{Error, Result};
use crate::policy;
use crate::store::users::{self, Listed, PageQuery};
use crate::store::{AuditActor, identities, settings};

/// Accounts per page unless the request asks for another number.
pub const DEFAULT_PAGE_SIZE: u32 = 50;
/// The most accounts one page holds.
pub const MAX_PAGE_SIZE: u32 = 200;
/// The longest search text `q` taken.
pub const MAX_SEARCH_CHARS: usize = 256;

/// `GET /internal/v1/accounts`: the query string. Empty values count as
/// absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountQuery {
    /// Only accounts in this registration channel (by name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Only accounts whose username contains this text (ASCII case
    /// ignored), whose id is this text, or with an identity at a configured
    /// provider whose subject is this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// `nextCursor` of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// 1-200; 50 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One page of accounts, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPage {
    pub items: Vec<AccountSummary>,
    /// Pass it as `cursor` for the next page; `null` on the last page.
    pub next_cursor: Option<String>,
}

/// An account in a listing, and the answer to `GET`, `PATCH` there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub username: String,
    /// The registration channel's name.
    pub channel: Option<String>,
    pub created_at: u64,
    /// The latest activity: an app install opened or renewed a tunnel, a
    /// home node synced, or the account signed in with an identity. `null`
    /// when none of that ever happened.
    pub last_seen_at: Option<u64>,
    /// App installs.
    pub devices: u64,
    /// Home nodes.
    pub nodes: u64,
    pub data_relay_mode: DataRelayMode,
    /// Whether the account may use the data relay right now (see
    /// [`super::IdentityAccount::data_relay_effective`]).
    pub data_relay_effective: bool,
    pub disabled: bool,
    /// Administrators are listed, but changed on the server only.
    pub is_admin: bool,
    /// Its identities at the identity providers configured here.
    pub identities: Vec<AccountIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountIdentity {
    pub provider: String,
    pub subject: String,
}

/// The answer to `DELETE /internal/v1/accounts/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRemoval {
    pub id: String,
    pub username: String,
    /// Always [`Removed::Account`].
    pub removed: Removed,
}

/// `PATCH /internal/v1/accounts/{id}` takes what the identity `PATCH` takes.
pub type AccountPatch = IdentityPatch;

fn non_empty(value: Option<&String>) -> Option<&str> {
    value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

fn encode_cursor(listed: &Listed) -> String {
    URL_SAFE_NO_PAD.encode(format!("{}.{}", listed.user.created_at, listed.user.id))
}

fn decode_cursor(cursor: &str) -> Result<(u64, String)> {
    let invalid = || Error::invalid("the cursor is not one this server handed out");
    let bytes = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| invalid())?;
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let (created_at, id) = text.split_once('.').ok_or_else(invalid)?;
    let created_at = created_at.parse::<u64>().map_err(|_| invalid())?;
    if id.is_empty() || id.len() > 64 || id.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok((created_at, id.to_owned()))
}

fn summary(
    c: &Connection,
    current: &palveni_connect_proto::api::Settings,
    providers: &[String],
    listed: Listed,
) -> Result<AccountSummary> {
    let identities = identities::list_for_user(c, &listed.user.id)?
        .into_iter()
        .filter(|identity| providers.contains(&identity.provider))
        .map(|identity| AccountIdentity {
            provider: identity.provider,
            subject: identity.subject,
        })
        .collect();
    let user = listed.user;
    Ok(AccountSummary {
        data_relay_effective: policy::data_relay_entitled(current, &user),
        id: user.id,
        username: user.username,
        channel: user.channel_name,
        created_at: user.created_at,
        last_seen_at: listed.last_seen_at,
        devices: listed.clients,
        nodes: listed.nodes,
        data_relay_mode: user.data_relay_mode,
        disabled: user.disabled,
        is_admin: user.is_admin,
        identities,
    })
}

/// One page of the accounts linked to an identity at one of `providers`
/// (the configured identity providers), newest first.
pub fn list_accounts(
    c: &Connection,
    providers: &[String],
    query: &AccountQuery,
) -> Result<AccountPage> {
    let limit = query.limit.unwrap_or(DEFAULT_PAGE_SIZE);
    if !(1..=MAX_PAGE_SIZE).contains(&limit) {
        return Err(Error::invalid(format!(
            "limit is the number of accounts per page: 1-{MAX_PAGE_SIZE}"
        )));
    }
    let text = non_empty(query.q.as_ref());
    if text.is_some_and(|text| text.chars().count() > MAX_SEARCH_CHARS) {
        return Err(Error::invalid(format!(
            "q is at most {MAX_SEARCH_CHARS} characters"
        )));
    }
    let after = non_empty(query.cursor.as_ref())
        .map(decode_cursor)
        .transpose()?;
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    // One more than asked tells whether another page follows.
    let mut listed = users::page(
        c,
        &PageQuery {
            providers,
            id: None,
            channel: non_empty(query.channel.as_ref()),
            text,
            after: after
                .as_ref()
                .map(|(created_at, id)| (*created_at, id.as_str())),
            limit: limit + 1,
        },
    )?;
    let more = listed.len() > limit;
    listed.truncate(limit);
    let next_cursor = listed.last().filter(|_| more).map(encode_cursor);
    let current = settings::load(c)?;
    let items = listed
        .into_iter()
        .map(|listed| summary(c, &current, providers, listed))
        .collect::<Result<Vec<_>>>()?;
    Ok(AccountPage { items, next_cursor })
}

/// The account `id` as the internal API may reach it: linked to an identity
/// at one of `providers`, otherwise [`Error::NotFound`].
fn reachable(c: &Connection, providers: &[String], id: &str) -> Result<Listed> {
    users::page(
        c,
        &PageQuery {
            providers,
            id: Some(id),
            limit: 1,
            ..PageQuery::default()
        },
    )?
    .pop()
    .ok_or(Error::NotFound)
}

/// `GET /internal/v1/accounts/{id}`.
pub fn account(c: &Connection, providers: &[String], id: &str) -> Result<AccountSummary> {
    let listed = reachable(c, providers, id)?;
    summary(c, &settings::load(c)?, providers, listed)
}

/// Changes the data-relay mode or the disabled flag of an account, exactly
/// as [`super::patch_identity`] does for the account an identity signs into
/// (disabling ends its sessions and tunnels; the change is audited under
/// `actor`). Administrator accounts are changed on the server only.
pub fn patch_account(
    c: &mut Connection,
    actor: AuditActor<'_>,
    providers: &[String],
    id: &str,
    patch: &AccountPatch,
    now: u64,
) -> Result<AccountSummary> {
    let listed = reachable(c, providers, id)?;
    if listed.user.is_admin {
        return Err(Error::forbidden(ADMINISTRATORS_ON_SERVER_ONLY));
    }
    if *patch != AccountPatch::default() {
        let changes = AdminUserPatch {
            disabled: patch.disabled,
            data_relay_mode: patch.data_relay_mode,
            ..AdminUserPatch::default()
        };
        crate::ops::patch_user_by(c, actor, id, &changes, now)?;
    }
    account(c, providers, id)
}

/// Deletes an account with everything in it, as `DELETE /v1/me` does (see
/// [`crate::ops::delete_account_by`]): whatever other ways in it has,
/// disabled or not; its devices and nodes lose access at once. Administrator
/// accounts are changed on the server only.
pub fn remove_account(
    c: &mut Connection,
    actor: AuditActor<'_>,
    providers: &[String],
    id: &str,
    now: u64,
) -> Result<AccountRemoval> {
    let tx = c.transaction()?;
    let listed = reachable(&tx, providers, id)?;
    if listed.user.is_admin {
        return Err(Error::forbidden(ADMINISTRATORS_ON_SERVER_ONLY));
    }
    crate::ops::delete_account_by(&tx, actor, &listed.user, now)?;
    tx.commit()?;
    Ok(AccountRemoval {
        id: listed.user.id,
        username: listed.user.username,
        removed: Removed::Account,
    })
}
