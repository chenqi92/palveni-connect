//! The internal API's operations: provisioning ahead of the first sign-in,
//! relay modes that tickets leave alone, removing identities, and the
//! figures it reports.

use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, DataRelayMode, EdgeInvite, RelayTier,
};
use sha2::{Digest, Sha256};

use super::internal::{
    self, IdentityPatch, RelayKind, RelaySwitchPatch, Removed, actor_label, sanitize_site_actor,
};
use super::tests::{NOW, World, provider, ticket_claims};
use super::*;
use crate::config::IdentityProvider;
use crate::ops::identities;
use crate::store::internal_tokens;
use crate::store::relay_status::{self, RelayStatus};
use crate::store::{AuditActor, identities as identity_store, recent_audit, sessions, users};

const SITE: AuditActor<'static> = AuditActor::Service("internal:palveni-site/admin-7");

fn site_provider(relay_from_ticket: bool, channel: Option<&str>) -> IdentityProvider {
    let (mut provider, _) = provider(true, relay_from_ticket);
    provider.channel = channel.map(str::to_owned);
    provider
}

fn create_channel(world: &World, name: &str, data_relay: bool) {
    world.with(|c| {
        let request = ChannelCreate {
            name: name.into(),
            note: None,
            data_relay,
            max_accounts: None,
        };
        channels::create(c, None, &request, NOW).unwrap();
    });
}

fn provision(world: &World, provider: &IdentityProvider, subject: &str) -> Result<(User, bool)> {
    world
        .store
        .call_blocking(|c| identities::provision(c, SITE, provider, subject, NOW))
}

fn exchange(
    world: &World,
    provider: &IdentityProvider,
    subject: &str,
    jti: &str,
    relay: Option<bool>,
) -> Result<Session> {
    world.store.call_blocking(|c| {
        identities::exchange(c, provider, &ticket_claims(subject, jti, relay), NOW + 10)
    })
}

fn patch(
    world: &World,
    provider: &IdentityProvider,
    subject: &str,
    patch: IdentityPatch,
) -> Result<internal::IdentityAccount> {
    world.store.call_blocking(|c| {
        internal::patch_identity(c, SITE, &provider.id, subject, &patch, NOW + 5)
    })
}

fn remove(
    world: &World,
    provider: &IdentityProvider,
    subject: &str,
) -> Result<internal::IdentityRemoval> {
    world
        .store
        .call_blocking(|c| internal::remove_identity(c, SITE, &provider.id, subject, NOW + 30))
}

fn account(world: &World, provider: &IdentityProvider, subject: &str) -> internal::IdentityAccount {
    world.with(|c| internal::identity_account(c, &provider.id, subject, NOW + 20).unwrap())
}

fn switch_data_relay(world: &World, on: bool) {
    world.with(|c| {
        let patch = RelaySwitchPatch {
            data_relay_enabled: Some(on),
        };
        internal::set_relay_switch(c, SITE, &patch, NOW).unwrap()
    });
}

#[test]
fn provisioned_accounts_are_the_ones_the_first_sign_in_finds() {
    let world = World::new();
    create_channel(&world, "site", false);
    let provider = site_provider(false, Some("site"));

    let (user, created) = provision(&world, &provider, "42").unwrap();
    assert!(created);
    // Named and placed exactly as a first sign-in names and places it.
    let digest = hex::encode(Sha256::digest(b"42"));
    assert_eq!(user.username, format!("primuse-ai-{}", &digest[..10]));
    assert_eq!(user.channel_name.as_deref(), Some("site"));
    assert_eq!(user.password_hash, identities::NO_PASSWORD);
    assert_eq!(user.data_relay_mode, DataRelayMode::Inherit);
    let view = account(&world, &provider, "42");
    assert_eq!(view.user_id, user.id);
    assert_eq!(view.last_sign_in_at, None);
    assert!(view.devices.is_empty() && view.nodes.is_empty());

    // Idempotent: the same account, nothing new.
    let (again, created) = provision(&world, &provider, "42").unwrap();
    assert!(!created);
    assert_eq!(again.id, user.id);
    assert_eq!(world.with(|c| users::list(c).unwrap().len()), 1);

    // The operator grants the data relay before the person ever signs in.
    let granted = patch(
        &world,
        &provider,
        "42",
        IdentityPatch {
            data_relay_mode: Some(DataRelayMode::On),
            ..IdentityPatch::default()
        },
    )
    .unwrap();
    assert_eq!(granted.data_relay_mode, DataRelayMode::On);
    assert!(!granted.data_relay_effective, "the operator switch is off");
    switch_data_relay(&world, true);
    assert!(account(&world, &provider, "42").data_relay_effective);

    // The first sign-in lands in it, and a ticket without a relay grant
    // leaves the mode alone (relay_from_ticket = false).
    let session = exchange(&world, &provider, "42", "t1", Some(false)).unwrap();
    assert_eq!(session.user.id, user.id);
    assert!(session.user.data_relay);
    let view = account(&world, &provider, "42");
    assert_eq!(view.data_relay_mode, DataRelayMode::On);
    assert_eq!(view.last_sign_in_at, Some(NOW + 10));
    exchange(&world, &provider, "42", "t2", None).unwrap();
    assert_eq!(
        account(&world, &provider, "42").data_relay_mode,
        DataRelayMode::On
    );

    // Nor does a ticket that grants it lift an `off` set from the site.
    patch(
        &world,
        &provider,
        "42",
        IdentityPatch {
            data_relay_mode: Some(DataRelayMode::Off),
            ..IdentityPatch::default()
        },
    )
    .unwrap();
    let session = exchange(&world, &provider, "42", "t3", Some(true)).unwrap();
    assert!(!session.user.data_relay);
    assert_eq!(
        account(&world, &provider, "42").data_relay_mode,
        DataRelayMode::Off
    );

    // Every change names the token and the site's user.
    let audit = world.with(|c| recent_audit(c, 50).unwrap());
    for action in ["identity.provision", "user.patch", "settings.update"] {
        let entry = audit.iter().find(|entry| entry.action == action).unwrap();
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-7"),
            "{action}"
        );
        assert_eq!(entry.user_id, None, "{action}");
    }
}

#[test]
fn provisioning_matches_a_first_sign_in_in_another_server() {
    // The same identity provisioned on one server and signing in on another
    // gets the same name and channel.
    let (provisioned, signed_in) = (World::new(), World::new());
    for world in [&provisioned, &signed_in] {
        create_channel(world, "site", true);
        // A taken name moves both to the same next candidate.
        let digest = hex::encode(Sha256::digest(b"acct-9"));
        world.with(|c| {
            users::insert(c, &format!("primuse-ai-{}", &digest[..10]), "x", false, NOW).unwrap()
        });
    }
    let provider = site_provider(true, Some("site"));
    let (by_site, _) = provision(&provisioned, &provider, "acct-9").unwrap();
    let session = exchange(&signed_in, &provider, "acct-9", "t1", None).unwrap();
    let by_ticket = signed_in.with(|c| users::by_id(c, &session.user.id).unwrap().unwrap());
    assert_eq!(by_site.username, by_ticket.username);
    assert!(by_site.username.ends_with("-1"));
    assert_eq!(by_site.channel_name, by_ticket.channel_name);
    assert_eq!(by_site.data_relay_mode, by_ticket.data_relay_mode);
}

#[test]
fn provisioning_follows_the_channel_and_checks_subjects() {
    let world = World::new();
    let provider = site_provider(false, Some("site"));
    // No such channel: refused, nothing created, the refusal recorded.
    assert!(matches!(
        provision(&world, &provider, "1"),
        Err(Error::Conflict(_))
    ));
    assert!(world.with(|c| users::list(c).unwrap().is_empty()));
    let audit = world.with(|c| recent_audit(c, 10).unwrap());
    assert_eq!(audit[0].action, "identity.provision.refused");
    assert_eq!(
        audit[0].actor.as_deref(),
        Some("internal:palveni-site/admin-7")
    );

    create_channel(&world, "site", false);
    world.with(|c| {
        let patch = ChannelPatch {
            signup_enabled: Some(false),
            ..ChannelPatch::default()
        };
        channels::patch(c, None, "site", &patch, NOW).unwrap()
    });
    assert!(matches!(
        provision(&world, &provider, "1"),
        Err(Error::Conflict(_))
    ));

    // A provider without ticket sign-up can still be provisioned for.
    let mut closed = site_provider(false, None);
    closed.allow_signup = false;
    let (user, created) = provision(&world, &closed, "1").unwrap();
    assert!(created && user.channel_id.is_none());
    // And that person's ticket then signs into it.
    assert_eq!(
        exchange(&world, &closed, "1", "t1", None).unwrap().user.id,
        user.id
    );

    for bad in [String::new(), "x".repeat(257), "line\nbreak".to_owned()] {
        assert!(
            matches!(provision(&world, &closed, &bad), Err(Error::Invalid(_))),
            "{bad:?}"
        );
    }
    assert!(provision(&world, &closed, &"x".repeat(256)).is_ok());
    assert!(provision(&world, &closed, "user@example.com/7 é").is_ok());
}

#[test]
fn site_changes_reach_accounts_but_not_administrators() {
    let world = World::new();
    let provider = site_provider(false, None);
    let (user, _) = provision(&world, &provider, "7").unwrap();
    let session = exchange(&world, &provider, "7", "t1", None).unwrap();
    assert!(
        world
            .with(|c| crate::store::sessions::user_for(c, &session.token, NOW + 11).unwrap())
            .is_some()
    );

    // Disabling ends the sessions and keeps tickets out.
    let disabled = patch(
        &world,
        &provider,
        "7",
        IdentityPatch {
            disabled: Some(true),
            ..IdentityPatch::default()
        },
    )
    .unwrap();
    assert!(disabled.disabled);
    assert!(
        world
            .with(|c| crate::store::sessions::user_for(c, &session.token, NOW + 11).unwrap())
            .is_none()
    );
    assert!(matches!(
        exchange(&world, &provider, "7", "t2", None),
        Err(Error::Unauthorized)
    ));
    // Provisioning again does not bring it back.
    let (again, created) = provision(&world, &provider, "7").unwrap();
    assert!(!created && again.disabled && again.id == user.id);
    patch(
        &world,
        &provider,
        "7",
        IdentityPatch {
            disabled: Some(false),
            ..IdentityPatch::default()
        },
    )
    .unwrap();
    exchange(&world, &provider, "7", "t3", None).unwrap();

    // An empty patch changes nothing and records nothing.
    let before = world.with(|c| recent_audit(c, 100).unwrap().len());
    patch(&world, &provider, "7", IdentityPatch::default()).unwrap();
    assert_eq!(world.with(|c| recent_audit(c, 100).unwrap().len()), before);

    // Unknown identities are 404; administrators are not changed from here.
    assert!(matches!(
        patch(&world, &provider, "8", IdentityPatch::default()),
        Err(Error::NotFound)
    ));
    let admin = world.with(|c| users::insert(c, "root", "x", true, NOW).unwrap());
    world.with(|c| identity_store::link(c, &provider.id, "root-at-site", &admin.id, NOW).unwrap());
    assert!(matches!(
        patch(
            &world,
            &provider,
            "root-at-site",
            IdentityPatch {
                disabled: Some(true),
                ..IdentityPatch::default()
            }
        ),
        Err(Error::Forbidden(_))
    ));
    assert!(!world.reload(&admin).disabled);
}

#[test]
fn removing_the_only_way_in_deletes_the_account() {
    let world = World::new();
    let provider = site_provider(false, None);
    let (user, _) = provision(&world, &provider, "11").unwrap();
    let session = exchange(&world, &provider, "11", "t1", None).unwrap();
    let (phone_key, _) = world.client(&user, 51);
    let (node_key, node) = world.node(&user, 52);
    // Another person from the same site is left alone.
    let (other, _) = provision(&world, &provider, "12").unwrap();
    let (other_phone_key, _) = world.client(&other, 53);

    let removal = remove(&world, &provider, "11").unwrap();
    assert_eq!(removal.removed, Removed::Account);
    assert_eq!(removal.user_id, user.id);
    assert_eq!(removal.provider, provider.id);
    assert_eq!(removal.subject, "11");
    world.with(|c| {
        assert!(users::by_id(c, &user.id).unwrap().is_none());
        assert!(
            identity_store::get(c, &provider.id, "11")
                .unwrap()
                .is_none()
        );
        assert!(
            sessions::user_for(c, &session.token, NOW + 31)
                .unwrap()
                .is_none()
        );
        assert!(node_for_token(c, &node.token).unwrap().is_none());
        // Recorded as the site's deletion, naming the account by id only.
        let entry = recent_audit(c, 1).unwrap().remove(0);
        assert_eq!(entry.action, "user.delete");
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-7")
        );
        assert_eq!(entry.user_id, None);
        assert_eq!(entry.detail.as_deref(), Some(user.id.as_str()));
    });
    // Its phone and node lose the relays at once; the other person keeps them.
    assert!(!world.admit(RelayTier::Signal, &phone_key));
    assert!(!world.admit(RelayTier::Signal, &node_key));
    assert!(world.admit(RelayTier::Signal, &other_phone_key));
    assert_eq!(account(&world, &provider, "12").user_id, other.id);

    // Nothing is left to remove, and the identity's next sign-in starts a
    // new, empty account.
    assert!(matches!(
        remove(&world, &provider, "11"),
        Err(Error::NotFound)
    ));
    let fresh = exchange(&world, &provider, "11", "t2", None).unwrap();
    assert_ne!(fresh.user.id, user.id);

    // A disabled account goes too.
    let (disabled, _) = provision(&world, &provider, "13").unwrap();
    patch(
        &world,
        &provider,
        "13",
        IdentityPatch {
            disabled: Some(true),
            ..IdentityPatch::default()
        },
    )
    .unwrap();
    assert_eq!(
        remove(&world, &provider, "13").unwrap().removed,
        Removed::Account
    );
    assert!(
        world
            .with(|c| users::by_id(c, &disabled.id).unwrap())
            .is_none()
    );
}

#[test]
fn removing_an_identity_leaves_accounts_with_other_ways_in() {
    let world = World::new();
    let provider = site_provider(false, None);
    let mut elsewhere = site_provider(false, None);
    elsewhere.id = "elsewhere".into();

    // Registered here with a password, and linked to the site later.
    let alice = world.user("alice");
    world.with(|c| identity_store::link(c, &provider.id, "21", &alice.id, NOW).unwrap());
    let (alice_phone_key, _) = world.client(&alice, 61);
    let (alice_session, _) = world.with(|c| sessions::create(c, &alice.id, NOW).unwrap());
    let removal = remove(&world, &provider, "21").unwrap();
    assert_eq!(removal.removed, Removed::Link);
    assert_eq!(removal.user_id, alice.id);
    // Only the link went: the account, its devices and sessions stay.
    world.with(|c| {
        assert!(users::by_id(c, &alice.id).unwrap().is_some());
        assert!(
            identity_store::list_for_user(c, &alice.id)
                .unwrap()
                .is_empty()
        );
        assert!(
            sessions::user_for(c, &alice_session, NOW + 31)
                .unwrap()
                .is_some()
        );
        assert_eq!(list_devices(c, &alice).unwrap().len(), 1);
        let entry = recent_audit(c, 1).unwrap().remove(0);
        assert_eq!(entry.action, "identity.unlink");
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-7")
        );
        assert_eq!(entry.detail, Some(format!("{} {}", alice.id, provider.id)));
    });
    assert!(world.admit(RelayTier::Signal, &alice_phone_key));

    // Made through the site, then linked to another provider: it keeps that.
    let (bob, _) = provision(&world, &provider, "22").unwrap();
    world.with(|c| identity_store::link(c, &elsewhere.id, "b-1", &bob.id, NOW).unwrap());
    assert_eq!(
        remove(&world, &provider, "22").unwrap().removed,
        Removed::Link
    );
    assert_eq!(account(&world, &elsewhere, "b-1").user_id, bob.id);
    assert!(matches!(
        remove(&world, &provider, "22"),
        Err(Error::NotFound)
    ));
    // Now that one is its only way in.
    assert_eq!(
        remove(&world, &elsewhere, "b-1").unwrap().removed,
        Removed::Account
    );

    // Administrators are not removed from here.
    let admin =
        world.with(|c| users::insert(c, "root", identities::NO_PASSWORD, true, NOW).unwrap());
    world.with(|c| identity_store::link(c, &provider.id, "root-at-site", &admin.id, NOW).unwrap());
    assert!(matches!(
        remove(&world, &provider, "root-at-site"),
        Err(Error::Forbidden(_))
    ));
    world.with(|c| {
        assert!(users::by_id(c, &admin.id).unwrap().is_some());
        assert!(
            identity_store::get(c, &provider.id, "root-at-site")
                .unwrap()
                .is_some()
        );
    });
}

#[test]
fn account_views_list_devices_and_nodes_without_addresses() {
    let world = World::new();
    let provider = site_provider(false, None);
    let (user, _) = provision(&world, &provider, "5").unwrap();
    world.client(&user, 31);
    world.node(&user, 32);
    let view = account(&world, &provider, "5");
    assert_eq!(view.devices.len(), 1);
    assert_eq!(view.devices[0].name, "phone");
    assert_eq!(view.devices[0].platform.as_deref(), Some("ios"));
    assert_eq!(view.nodes.len(), 1);
    assert_eq!(view.nodes[0].name, "home nas");
    assert!(view.nodes[0].online);
    let ids: Vec<&str> = view.nodes[0]
        .services
        .iter()
        .map(|service| service.id.as_str())
        .collect();
    assert_eq!(ids, ["echo", "secret"]);
    // No keys, relay URLs or addresses anywhere in it.
    let json = serde_json::to_string(&view).unwrap();
    for leak in ["endpoint", ".test", "192.168", "token", "Key"] {
        assert!(!json.contains(leak), "{leak} in {json}");
    }
}

#[test]
fn stats_cover_every_relay_and_the_switch() {
    let world = World::new();
    let provider = site_provider(false, None);
    let (user, _) = provision(&world, &provider, "9").unwrap();
    world.client(&user, 41);
    world.with(|c| {
        let mut status = RelayStatus {
            source: relay_status::LOCAL.to_owned(),
            version: Some("0.1.0".into()),
            started_at: Some(NOW - 3600),
            reported_at: NOW - 5,
            ..RelayStatus::default()
        };
        status.set_clients(&[
            palveni_connect_proto::api::TierClients {
                tier: RelayTier::Signal,
                clients: 4,
            },
            palveni_connect_proto::api::TierClients {
                tier: RelayTier::Data,
                clients: 1,
            },
        ]);
        relay_status::record(c, &status).unwrap();
        let invite = EdgeInvite {
            name: "east-1".into(),
            region: Some("east".into()),
        };
        edges::invite(c, None, &invite, NOW).unwrap();
    });
    switch_data_relay(&world, true);
    let stats = world.with(|c| internal::stats(c, &world.relays, NOW).unwrap());
    assert!(stats.data_relay_enabled && !stats.data_relay_open_to_all);
    assert_eq!(stats.accounts.total, 1);
    assert_eq!(stats.devices.total, 1);
    assert_eq!(stats.relays.len(), 2);
    let local = &stats.relays[0];
    assert_eq!(local.kind, RelayKind::Local);
    assert!(local.online);
    assert_eq!(local.uptime_secs, Some(3600));
    assert_eq!(local.heartbeat_age_secs, Some(5));
    let clients: Vec<(RelayTier, Option<u64>)> = local
        .tiers
        .iter()
        .map(|tier| (tier.tier, tier.clients))
        .collect();
    assert_eq!(
        clients,
        [(RelayTier::Signal, Some(4)), (RelayTier::Data, Some(1))]
    );
    let edge = &stats.relays[1];
    assert_eq!(edge.kind, RelayKind::Edge);
    assert_eq!(edge.name, "east-1");
    assert!(!edge.joined && !edge.online && edge.tiers.is_empty());

    // Figures older than 45 seconds mean the relays are not running.
    let later = world.with(|c| internal::stats(c, &world.relays, NOW + 120).unwrap());
    assert!(!later.relays[0].online);
    assert_eq!(later.relays[0].tiers[0].clients, None);
    assert_eq!(later.relays[0].uptime_secs, None);
}

#[test]
fn site_actors_are_sanitized_and_tokens_audited() {
    assert_eq!(
        sanitize_site_actor(" admin-42 ").as_deref(),
        Some("admin-42")
    );
    assert_eq!(
        sanitize_site_actor("ops@example.com").as_deref(),
        Some("ops@example.com")
    );
    assert_eq!(
        sanitize_site_actor("a b\u{1b}[31m;drop").as_deref(),
        Some("a_b__31m_drop")
    );
    assert_eq!(sanitize_site_actor("   "), None);
    assert_eq!(
        sanitize_site_actor(&"x".repeat(500)).map(|actor| actor.len()),
        Some(internal::MAX_SITE_ACTOR_CHARS)
    );

    let world = World::new();
    let (token, secret) = world.with(|c| internal::create_token(c, "palveni-site", NOW).unwrap());
    assert_eq!(actor_label(&token, None), "internal:palveni-site");
    assert_eq!(
        actor_label(&token, Some("admin-42")),
        "internal:palveni-site/admin-42"
    );
    let revoked = world.with(|c| internal::revoke_token(c, "palveni-site", NOW + 1).unwrap());
    assert_eq!(revoked.revoked_at, Some(NOW + 1));
    assert!(
        world
            .with(|c| internal_tokens::authenticate(c, &secret, NOW + 2).unwrap())
            .is_none()
    );
    assert!(matches!(
        world
            .store
            .call_blocking(|c| internal::revoke_token(c, &token.id, NOW + 3)),
        Err(Error::Invalid(_))
    ));
    let actions: Vec<String> = world.with(|c| {
        recent_audit(c, 10)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect()
    });
    assert_eq!(actions, ["internal_token.revoke", "internal_token.create"]);
}

// ------------------------------------------------------------- by account

fn providers() -> Vec<String> {
    vec!["primuse-ai".to_owned()]
}

fn provision_at(world: &World, provider: &IdentityProvider, subject: &str, at: u64) -> User {
    world
        .store
        .call_blocking(|c| identities::provision(c, SITE, provider, subject, at))
        .unwrap()
        .0
}

fn list(world: &World, query: internal::AccountQuery) -> Result<internal::AccountPage> {
    world
        .store
        .call_blocking(|c| internal::list_accounts(c, &providers(), &query))
}

fn query(limit: Option<u32>, cursor: Option<&str>) -> internal::AccountQuery {
    internal::AccountQuery {
        limit,
        cursor: cursor.map(str::to_owned),
        ..internal::AccountQuery::default()
    }
}

fn names(page: &internal::AccountPage) -> Vec<&str> {
    page.items.iter().map(|item| item.id.as_str()).collect()
}

fn patch_by_id(
    world: &World,
    id: &str,
    patch: internal::AccountPatch,
) -> Result<internal::AccountSummary> {
    world
        .store
        .call_blocking(|c| internal::patch_account(c, SITE, &providers(), id, &patch, NOW + 50))
}

fn remove_by_id(world: &World, id: &str) -> Result<internal::AccountRemoval> {
    world
        .store
        .call_blocking(|c| internal::remove_account(c, SITE, &providers(), id, NOW + 60))
}

#[test]
fn accounts_are_listed_newest_first_a_page_at_a_time() {
    let world = World::new();
    create_channel(&world, "site", true);
    let provider = site_provider(false, Some("site"));
    // Five accounts of the provider, two of them created in the same second.
    let first = provision_at(&world, &provider, "s1", NOW);
    let second = provision_at(&world, &provider, "s2", NOW + 1);
    let third = provision_at(&world, &provider, "s3", NOW + 2);
    let fourth = provision_at(&world, &provider, "s4", NOW + 2);
    let fifth = provision_at(&world, &provider, "s5", NOW + 3);
    // Not listed: a password account, and one linked only to a provider that
    // is not configured here.
    world.user("alice");
    let elsewhere = world.with(|c| users::insert(c, "bob", "x", false, NOW + 4).unwrap());
    world.with(|c| identity_store::link(c, "elsewhere", "b-1", &elsewhere.id, NOW).unwrap());

    let (later, earlier) = if third.id > fourth.id {
        (&third, &fourth)
    } else {
        (&fourth, &third)
    };
    let everything = list(&world, query(None, None)).unwrap();
    assert_eq!(
        names(&everything),
        [
            fifth.id.as_str(),
            later.id.as_str(),
            earlier.id.as_str(),
            second.id.as_str(),
            first.id.as_str()
        ]
    );
    assert_eq!(everything.next_cursor, None);

    // Two at a time, through the same-second pair and to the end.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = list(&world, query(Some(2), cursor.as_deref())).unwrap();
        pages += 1;
        assert!(page.items.len() <= 2);
        seen.extend(page.items.iter().map(|item| item.id.clone()));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, names(&everything));
    // A page that ends exactly at the last account says so.
    let exact = list(&world, query(Some(5), None)).unwrap();
    assert_eq!(exact.items.len(), 5);
    assert_eq!(exact.next_cursor, None);

    // A cursor keeps working when its account is gone in the meantime.
    let page = list(&world, query(Some(2), None)).unwrap();
    remove_by_id(&world, later.id.as_str()).unwrap();
    let rest = list(&world, query(Some(10), page.next_cursor.as_deref())).unwrap();
    assert_eq!(
        names(&rest),
        [earlier.id.as_str(), second.id.as_str(), first.id.as_str()]
    );

    // What an entry says.
    exchange(&world, &provider, "s1", "t1", None).unwrap();
    world.client(&first, 71);
    world.node(&first, 72);
    switch_data_relay(&world, true);
    let item = list(&world, query(None, None))
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == first.id)
        .unwrap();
    assert_eq!(item.username, first.username);
    assert_eq!(item.channel.as_deref(), Some("site"));
    assert_eq!(item.created_at, NOW);
    // The sign-in (NOW + 10) is later than the node's sync (NOW).
    assert_eq!(item.last_seen_at, Some(NOW + 10));
    assert_eq!((item.devices, item.nodes), (1, 1));
    assert_eq!(item.data_relay_mode, DataRelayMode::Inherit);
    assert!(item.data_relay_effective, "the channel grants it");
    assert!(!item.disabled && !item.is_admin);
    assert_eq!(
        item.identities,
        [internal::AccountIdentity {
            provider: "primuse-ai".into(),
            subject: "s1".into(),
        }]
    );
    let never = list(&world, query(None, None))
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == second.id)
        .unwrap();
    assert_eq!(never.last_seen_at, None);
    assert_eq!((never.devices, never.nodes), (0, 0));
    // Identities at other providers stay out of it; administrators are in.
    world.with(|c| identity_store::link(c, "elsewhere", "f-1", &fifth.id, NOW).unwrap());
    world.with(|c| {
        users::update(
            c,
            &fifth.id,
            &users::Changes {
                is_admin: Some(true),
                ..users::Changes::default()
            },
        )
        .unwrap()
    });
    let admin = world
        .with(|c| internal::account(c, &providers(), &fifth.id))
        .unwrap();
    assert!(admin.is_admin);
    assert_eq!(admin.identities.len(), 1);
    // No keys, relay URLs or addresses anywhere in it.
    let json = serde_json::to_string(&item).unwrap();
    for leak in ["endpoint", ".test", "192.168", "token", "Key", "password"] {
        assert!(!json.contains(leak), "{leak} in {json}");
    }
    // Without configured providers, there is nothing to list.
    let none = world
        .with(|c| internal::list_accounts(c, &[], &query(None, None)))
        .unwrap();
    assert!(none.items.is_empty() && none.next_cursor.is_none());
}

#[test]
fn accounts_are_found_by_channel_and_text() {
    let world = World::new();
    create_channel(&world, "site", false);
    create_channel(&world, "viozi", false);
    let mut provider = site_provider(false, Some("site"));
    provider.app_channels = [("viozi".to_owned(), "viozi".to_owned())].into();
    let in_site = provision_at(&world, &provider, "user-1", NOW);
    let in_viozi = world
        .store
        .call_blocking(|c| {
            let mut claims = ticket_claims("user-2", "t1", None);
            claims.app = Some("viozi".into());
            let mut signup = provider.clone();
            signup.allow_signup = true;
            identities::exchange(c, &signup, &claims, NOW + 1)
        })
        .unwrap()
        .user;
    let search = |channel: Option<&str>, q: Option<&str>| {
        let page = list(
            &world,
            internal::AccountQuery {
                channel: channel.map(str::to_owned),
                q: q.map(str::to_owned),
                ..internal::AccountQuery::default()
            },
        )
        .unwrap();
        page.items
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(search(Some("viozi"), None), [in_viozi.id.as_str()]);
    assert_eq!(search(Some("Site"), None), [in_site.id.as_str()]);
    assert!(search(Some("nowhere"), None).is_empty());
    // Empty values count as absent.
    assert_eq!(search(Some(" "), Some("")).len(), 2);
    // Part of the username (of its hash), any case; the whole id; the
    // whole subject.
    let hash = in_site.username.rsplit('-').next().unwrap();
    let part = &hash[2..8].to_ascii_uppercase();
    assert_eq!(search(None, Some(part)), [in_site.id.as_str()]);
    assert_eq!(search(None, Some(&in_viozi.id)), [in_viozi.id.as_str()]);
    assert_eq!(search(None, Some("user-2")), [in_viozi.id.as_str()]);
    assert!(search(None, Some("user-")).is_empty());
    // Wildcards are taken literally.
    assert!(search(None, Some("%")).is_empty());
    assert!(search(None, Some("_")).is_empty());
    assert_eq!(
        search(Some("viozi"), Some("user-2")),
        [in_viozi.id.as_str()]
    );
    assert!(search(Some("site"), Some("user-2")).is_empty());

    // Requests that make no sense are refused.
    for bad in [
        query(Some(0), None),
        query(Some(internal::MAX_PAGE_SIZE + 1), None),
        query(None, Some("not a cursor")),
        query(None, Some("bm90LWEtY3Vyc29y")),
        internal::AccountQuery {
            q: Some("x".repeat(internal::MAX_SEARCH_CHARS + 1)),
            ..internal::AccountQuery::default()
        },
    ] {
        assert!(
            matches!(list(&world, bad.clone()), Err(Error::Invalid(_))),
            "{bad:?}"
        );
    }
    assert!(list(&world, query(Some(internal::MAX_PAGE_SIZE), None)).is_ok());
}

#[test]
fn accounts_change_and_go_by_id() {
    let world = World::new();
    create_channel(&world, "site", false);
    let provider = site_provider(false, Some("site"));
    let user = provision_at(&world, &provider, "21", NOW);
    let session = exchange(&world, &provider, "21", "t1", None).unwrap();
    let (phone_key, _) = world.client(&user, 81);
    let (node_key, node) = world.node(&user, 82);
    let other = provision_at(&world, &provider, "22", NOW);
    let (other_phone_key, _) = world.client(&other, 83);

    // The same changes as through the identity, audited the same way.
    let granted = patch_by_id(
        &world,
        &user.id,
        internal::AccountPatch {
            data_relay_mode: Some(DataRelayMode::On),
            ..internal::AccountPatch::default()
        },
    )
    .unwrap();
    assert_eq!(granted.data_relay_mode, DataRelayMode::On);
    assert!(!granted.data_relay_effective, "the operator switch is off");
    assert_eq!(
        account(&world, &provider, "21").data_relay_mode,
        DataRelayMode::On
    );
    let entry = world.with(|c| recent_audit(c, 1).unwrap().remove(0));
    assert_eq!(entry.action, "user.patch");
    assert_eq!(
        entry.actor.as_deref(),
        Some("internal:palveni-site/admin-7")
    );
    let disabled = patch_by_id(
        &world,
        &user.id,
        internal::AccountPatch {
            disabled: Some(true),
            ..internal::AccountPatch::default()
        },
    )
    .unwrap();
    assert!(disabled.disabled);
    assert!(
        world
            .with(|c| sessions::user_for(c, &session.token, NOW + 51).unwrap())
            .is_none()
    );
    // An empty patch changes nothing and records nothing.
    let before = world.with(|c| recent_audit(c, 100).unwrap().len());
    patch_by_id(&world, &user.id, internal::AccountPatch::default()).unwrap();
    assert_eq!(world.with(|c| recent_audit(c, 100).unwrap().len()), before);

    // Out of reach: unknown ids, accounts without an identity at a
    // configured provider, and (refused) administrators.
    let alice = world.user("alice");
    let root = world.with(|c| users::insert(c, "root", "x", true, NOW).unwrap());
    world.with(|c| identity_store::link(c, &provider.id, "root-at-site", &root.id, NOW).unwrap());
    for id in ["u_nobody", alice.id.as_str()] {
        assert!(matches!(
            world.with(|c| internal::account(c, &providers(), id)),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            patch_by_id(&world, id, internal::AccountPatch::default()),
            Err(Error::NotFound)
        ));
        assert!(matches!(remove_by_id(&world, id), Err(Error::NotFound)));
    }
    let disable = internal::AccountPatch {
        disabled: Some(true),
        ..internal::AccountPatch::default()
    };
    assert!(matches!(
        patch_by_id(&world, &root.id, disable),
        Err(Error::Forbidden(_))
    ));
    assert!(matches!(
        remove_by_id(&world, &root.id),
        Err(Error::Forbidden(_))
    ));
    assert!(!world.reload(&root).disabled);

    // Deleting takes the whole account, disabled or not, and its devices
    // and nodes lose the relays at once; the other account keeps them.
    let removal = remove_by_id(&world, &user.id).unwrap();
    assert_eq!(removal.id, user.id);
    assert_eq!(removal.username, user.username);
    assert_eq!(removal.removed, Removed::Account);
    world.with(|c| {
        assert!(users::by_id(c, &user.id).unwrap().is_none());
        assert!(
            identity_store::get(c, &provider.id, "21")
                .unwrap()
                .is_none()
        );
        assert!(node_for_token(c, &node.token).unwrap().is_none());
        let entry = recent_audit(c, 1).unwrap().remove(0);
        assert_eq!(entry.action, "user.delete");
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-7")
        );
        assert_eq!(entry.detail.as_deref(), Some(user.id.as_str()));
    });
    assert!(!world.admit(RelayTier::Signal, &phone_key));
    assert!(!world.admit(RelayTier::Signal, &node_key));
    assert!(world.admit(RelayTier::Signal, &other_phone_key));
    assert!(matches!(
        remove_by_id(&world, &user.id),
        Err(Error::NotFound)
    ));

    // An account with a password and a linked identity goes as a whole too
    // (removing the identity would only unlink it).
    world.with(|c| identity_store::link(c, &provider.id, "23", &alice.id, NOW).unwrap());
    assert_eq!(
        remove_by_id(&world, &alice.id).unwrap().removed,
        Removed::Account
    );
    assert!(
        world
            .with(|c| users::by_id(c, &alice.id).unwrap())
            .is_none()
    );
}
