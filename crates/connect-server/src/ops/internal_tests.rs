//! The internal API's operations: provisioning ahead of the first sign-in,
//! relay modes that tickets leave alone, and the figures it reports.

use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, DataRelayMode, EdgeInvite, RelayTier,
};
use sha2::{Digest, Sha256};

use super::internal::{
    self, IdentityPatch, RelayKind, RelaySwitchPatch, actor_label, sanitize_site_actor,
};
use super::tests::{NOW, World, provider, ticket_claims};
use super::*;
use crate::config::IdentityProvider;
use crate::ops::identities;
use crate::store::internal_tokens;
use crate::store::relay_status::{self, RelayStatus};
use crate::store::{AuditActor, identities as identity_store, recent_audit, users};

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
