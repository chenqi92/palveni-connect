//! Registration channels: invite codes, sign-up, and the data-relay policy
//! of channels and accounts, against an in-memory database.

use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::api::{
    AdminUserPatch, ChannelCreate, ChannelPatch, ChannelView, DataRelayMode, InviteCreate,
    InviteState, RegistrationMode, SettingsPatch, ShareRequest,
};

use super::channels::{self, INVALID_INVITE};
use super::tests::{NOW, World, provider, ticket_claims};
use super::*;
use crate::ops::identities;
use crate::policy::{RelayTier, data_relay_entitled};
use crate::store::channels as channel_store;
use crate::store::{recent_audit, settings, users};

const HASH: &str = "$argon2id$v=19$unused";

impl World {
    fn channel(&self, name: &str, data_relay: bool, max_accounts: Option<u64>) -> ChannelView {
        self.with(|c| {
            let request = ChannelCreate {
                name: name.into(),
                note: None,
                data_relay,
                max_accounts,
            };
            channels::create(c, None, &request, NOW).unwrap()
        })
    }

    fn invite(&self, channel: &str, max_uses: Option<u64>, valid_days: Option<u32>) -> String {
        self.with(|c| {
            let request = InviteCreate {
                max_uses,
                valid_days,
            };
            channels::create_invite(c, None, channel, &request, NOW)
                .unwrap()
                .code
        })
    }

    fn sign_up_at(&self, username: &str, code: Option<&str>, now: u64) -> Result<Session> {
        self.store
            .call_blocking(|c| channels::sign_up(c, username, HASH, code, now))
    }

    fn sign_up(&self, username: &str, code: Option<&str>) -> Result<Session> {
        self.sign_up_at(username, code, NOW)
    }

    fn patch_channel(&self, channel: &str, patch: ChannelPatch) -> ChannelView {
        self.with(|c| channels::patch(c, None, channel, &patch, NOW).unwrap())
    }

    fn set_user(&self, user: &User, patch: AdminUserPatch) -> User {
        self.with(|c| patch_user(c, None, &user.id, &patch, NOW).unwrap())
    }

    fn uses(&self, channel: &str) -> Vec<(u64, InviteState)> {
        self.with(|c| {
            channels::invites(c, channel, NOW)
                .unwrap()
                .into_iter()
                .map(|invite| (invite.uses, invite.state))
                .collect()
        })
    }
}

/// The message of a 403; fails the test for anything else.
fn refused(result: Result<Session>) -> String {
    let error = result.expect_err("expected a refusal");
    assert!(matches!(error, Error::Forbidden(_)), "{error:?}");
    error.to_string()
}

#[test]
fn codes_are_typeable_and_only_their_hashes_are_kept() {
    let world = World::new();
    world.channel("early", false, None);
    let code = world.invite("early", None, None);
    // XXXX-XXXX-XXXX in Crockford base32.
    assert_eq!(code.len(), 14);
    assert_eq!(code.matches('-').count(), 2);
    assert!(
        code.chars()
            .filter(|c| *c != '-')
            .all(|c| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c))
    );
    assert_ne!(code, world.invite("early", None, None));
    // Not stored anywhere in plain text, the audit log included.
    let stored: Vec<String> = world.with(|c| {
        let mut statement = c.prepare("SELECT code_hash FROM channel_invites").unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    });
    let bare = code.replace('-', "");
    assert!(
        stored
            .iter()
            .all(|hash| hash.len() == 64 && !hash.contains(&bare))
    );
    let audit = world.with(|c| recent_audit(c, 50).unwrap());
    assert!(
        audit
            .iter()
            .any(|entry| entry.action == "channel.invite.create")
    );
    assert!(
        audit
            .iter()
            .all(|entry| !entry.detail.clone().unwrap_or_default().contains(&bare))
    );

    // Case, spaces, hyphens and the look-alike letters do not matter.
    assert_eq!(
        channel_store::normalize_code(" abcd-efgh-jk01 "),
        Some("ABCDEFGHJK01".into())
    );
    assert_eq!(
        channel_store::normalize_code("ABCD EFGH JKOI"),
        Some("ABCDEFGHJK01".into())
    );
    assert_eq!(
        channel_store::normalize_code("abcdefghjkol"),
        Some("ABCDEFGHJK01".into())
    );
    for bad in [
        "",
        "ABCD-EFGH",
        "ABCD-EFGH-JK01-2",
        "ABCD-EFGH-JKU1",
        "ÄBCD-EFGH-JK01",
    ] {
        assert_eq!(channel_store::normalize_code(bad), None, "{bad}");
    }
    let typed = code.to_lowercase().replace('-', " ");
    let session = world.sign_up("alice", Some(&typed)).unwrap();
    let alice = world.with(|c| users::by_id(c, &session.user.id).unwrap().unwrap());
    assert_eq!(alice.channel_name.as_deref(), Some("early"));
}

#[test]
fn closed_registration_needs_a_code_and_open_registration_takes_one() {
    let world = World::new();
    assert_eq!(
        refused(world.sign_up("alice", None)),
        "registration is closed on this server"
    );
    world.channel("early", false, None);
    let code = world.invite("early", None, None);
    let alice = world.sign_up("alice", Some(&code)).unwrap();
    assert!(world.with(|c| {
        users::by_id(c, &alice.user.id)
            .unwrap()
            .unwrap()
            .channel_id
            .is_some()
    }));

    world.settings(SettingsPatch {
        registration: Some(RegistrationMode::Open),
        ..Default::default()
    });
    let bob = world.sign_up("bob", None).unwrap();
    let bob = world.with(|c| users::by_id(c, &bob.user.id).unwrap().unwrap());
    assert!(bob.channel_id.is_none());
    assert_eq!(bob.data_relay_mode, DataRelayMode::Inherit);
    let carol = world.sign_up("carol", Some(&code)).unwrap();
    let carol = world.with(|c| users::by_id(c, &carol.user.id).unwrap().unwrap());
    assert_eq!(carol.channel_name.as_deref(), Some("early"));
    // A code that is given must be valid, even while registration is open.
    assert_eq!(
        refused(world.sign_up("dave", Some("0000-0000-0000"))),
        INVALID_INVITE
    );
    let audit = world.with(|c| recent_audit(c, 50).unwrap());
    assert_eq!(
        audit
            .iter()
            .filter(|entry| entry.action == "user.signup")
            .count(),
        3
    );
}

#[test]
fn uses_are_counted_once_per_account() {
    let world = World::new();
    world.channel("early", false, None);
    let code = world.invite("early", Some(2), None);
    world.sign_up("alice", Some(&code)).unwrap();
    assert_eq!(world.uses("early"), vec![(1, InviteState::Active)]);
    // A taken username uses nothing.
    assert!(matches!(
        world.sign_up("alice", Some(&code)),
        Err(Error::Conflict(_))
    ));
    assert_eq!(world.uses("early"), vec![(1, InviteState::Active)]);
    world.sign_up("bob", Some(&code)).unwrap();
    assert_eq!(world.uses("early"), vec![(2, InviteState::UsedUp)]);
    assert_eq!(refused(world.sign_up("carol", Some(&code))), INVALID_INVITE);
    assert_eq!(world.uses("early"), vec![(2, InviteState::UsedUp)]);
    let view = world.with(|c| channels::view(c, &channels::find(c, "early").unwrap().id, NOW));
    let view = view.unwrap();
    assert_eq!((view.accounts, view.active_invites), (2, 0));
}

#[test]
fn every_unusable_code_gets_the_same_answer() {
    let world = World::new();
    world.channel("early", false, None);
    world.channel("closed", false, None);
    world.channel("off", false, None);
    world.channel("full", false, Some(1));

    let revoked = world.invite("early", None, None);
    let invite_id = world.with(|c| {
        channel_store::invite_by_code(c, &revoked)
            .unwrap()
            .unwrap()
            .id
    });
    world.with(|c| channels::revoke_invite(c, None, &invite_id, NOW).unwrap());
    let expiring = world.invite("early", None, Some(1));
    let used_up = world.invite("early", Some(1), None);
    world.sign_up("first", Some(&used_up)).unwrap();
    let in_disabled = world.invite("closed", None, None);
    world.patch_channel(
        "closed",
        ChannelPatch {
            disabled: Some(true),
            ..Default::default()
        },
    );
    let signup_off = world.invite("off", None, None);
    world.patch_channel(
        "off",
        ChannelPatch {
            signup_enabled: Some(false),
            ..Default::default()
        },
    );
    let full = world.invite("full", None, None);
    world.sign_up("only", Some(&full)).unwrap();

    let day_later = NOW + 86_400;
    let cases = [
        ("unknown", "ZZZZ-ZZZZ-ZZZZ".to_owned(), NOW),
        ("malformed", "not a code".to_owned(), NOW),
        ("revoked", revoked, NOW),
        ("expired", expiring.clone(), day_later),
        ("used up", used_up, NOW),
        ("channel disabled", in_disabled.clone(), NOW),
        ("sign-up off", signup_off, NOW),
        ("channel full", full.clone(), NOW),
    ];
    for (case, code, at) in &cases {
        let check = world.with(|c| channels::check_invite(c, code, *at));
        assert!(
            matches!(&check, Err(Error::Forbidden(message)) if message == INVALID_INVITE),
            "{case}: {check:?}"
        );
        assert_eq!(
            refused(world.sign_up_at(&format!("x{}", case.len()), Some(code), *at)),
            INVALID_INVITE,
            "{case}"
        );
    }
    // The expiring code still worked the moment before.
    world
        .sign_up_at("in-time", Some(&expiring), day_later - 1)
        .unwrap();
    // Refusals of real invites are audited with their reason; the caller
    // never learns it.
    let audit = world.with(|c| recent_audit(c, 200).unwrap());
    let reasons: Vec<String> = audit
        .iter()
        .filter(|entry| entry.action == "user.signup.refused")
        .filter_map(|entry| entry.detail.clone())
        .collect();
    for reason in [
        "revoked",
        "expired",
        "used_up",
        "channel_disabled",
        "signup_disabled",
        "channel_full",
    ] {
        assert!(
            reasons.iter().any(|detail| detail.ends_with(reason)),
            "{reason}: {reasons:?}"
        );
    }
    // Enabling the channel and raising the limit open them again.
    world.patch_channel(
        "closed",
        ChannelPatch {
            disabled: Some(false),
            ..Default::default()
        },
    );
    world.sign_up("later", Some(&in_disabled)).unwrap();
    world.patch_channel(
        "full",
        ChannelPatch {
            max_accounts: Some(Some(2)),
            ..Default::default()
        },
    );
    world.sign_up("second", Some(&full)).unwrap();
    assert_eq!(refused(world.sign_up("third", Some(&full))), INVALID_INVITE);
    world.patch_channel(
        "full",
        ChannelPatch {
            max_accounts: Some(None),
            ..Default::default()
        },
    );
    world.sign_up("third", Some(&full)).unwrap();
}

#[test]
fn max_accounts_counts_every_account_in_the_channel() {
    let world = World::new();
    world.channel("small", false, Some(2));
    let code = world.invite("small", None, None);
    // Accounts moved in by an administrator count too.
    let bob = world.user("bob");
    let bob = world.set_user(
        &bob,
        AdminUserPatch {
            channel: Some(Some("small".into())),
            ..Default::default()
        },
    );
    assert_eq!(bob.channel_name.as_deref(), Some("small"));
    world.sign_up("alice", Some(&code)).unwrap();
    assert_eq!(refused(world.sign_up("carol", Some(&code))), INVALID_INVITE);
    assert!(!world.with(|c| channel_store::any_accepts_signups(c).unwrap()));
    // `none` takes an account out again, which frees a place.
    world.set_user(
        &bob,
        AdminUserPatch {
            channel: Some(None),
            ..Default::default()
        },
    );
    assert!(world.with(|c| channel_store::any_accepts_signups(c).unwrap()));
    world.sign_up("carol", Some(&code)).unwrap();
    // Unknown channels are an error, not a silent no-op.
    let result = world.with(|c| {
        let patch = AdminUserPatch {
            channel: Some(Some("nope".into())),
            ..Default::default()
        };
        patch_user(c, None, &bob.id, &patch, NOW)
    });
    assert!(matches!(result, Err(Error::Invalid(_))));
}

#[test]
fn channel_names_are_case_insensitive_slugs() {
    let world = World::new();
    let channel = world.channel("Early-Access", false, None);
    assert_eq!(channel.name, "early-access");
    let again = world.with(|c| {
        let request = ChannelCreate {
            name: "EARLY-access".into(),
            note: None,
            data_relay: false,
            max_accounts: None,
        };
        channels::create(c, None, &request, NOW)
    });
    assert!(matches!(again, Err(Error::Conflict(_))));
    for bad in [
        "x",
        "-lead",
        "has space",
        "under_score",
        "ch_123",
        &"a".repeat(33),
    ] {
        let result = world.with(|c| {
            let request = ChannelCreate {
                name: bad.into(),
                note: None,
                data_relay: false,
                max_accounts: None,
            };
            channels::create(c, None, &request, NOW)
        });
        assert!(matches!(result, Err(Error::Invalid(_))), "{bad}");
    }
    // Found by name in any case, or by id.
    let found = world.with(|c| channels::find(c, "EARLY-ACCESS").unwrap());
    assert_eq!(found.id, channel.id);
    let by_id = world.with(|c| channels::find(c, &channel.id).unwrap());
    assert_eq!(by_id.name, "early-access");
    // Notes are trimmed; an empty one clears it.
    let noted = world.patch_channel(
        "early-access",
        ChannelPatch {
            note: Some(Some("  first testers ".into())),
            ..Default::default()
        },
    );
    assert_eq!(noted.note.as_deref(), Some("first testers"));
    let cleared = world.patch_channel(
        "early-access",
        ChannelPatch {
            note: Some(Some(String::new())),
            ..Default::default()
        },
    );
    assert_eq!(cleared.note, None);
}

/// Every combination of the operator switch, "open to every account", the
/// account's channel and the account's own mode.
#[test]
fn the_data_relay_matrix() {
    #[derive(Debug, Clone, Copy)]
    enum Membership {
        None,
        RelayOff,
        RelayOn,
        RelayOnButDisabled,
    }
    let world = World::new();
    world.channel("relay-off", false, None);
    world.channel("relay-on", true, None);
    world.channel("relay-disabled", true, None);
    world.patch_channel(
        "relay-disabled",
        ChannelPatch {
            disabled: Some(true),
            ..Default::default()
        },
    );
    let mut checked = 0;
    for switch in [false, true] {
        for open_to_all in [false, true] {
            world.settings(SettingsPatch {
                data_relay_enabled: Some(switch),
                data_relay_open_to_all: Some(open_to_all),
                ..Default::default()
            });
            let settings = world.with(|c| settings::load(c).unwrap());
            for membership in [
                Membership::None,
                Membership::RelayOff,
                Membership::RelayOn,
                Membership::RelayOnButDisabled,
            ] {
                for mode in [
                    DataRelayMode::Inherit,
                    DataRelayMode::On,
                    DataRelayMode::Off,
                ] {
                    let user = world.user(&format!("u{checked}"));
                    let channel = match membership {
                        Membership::None => None,
                        Membership::RelayOff => Some("relay-off"),
                        Membership::RelayOn => Some("relay-on"),
                        Membership::RelayOnButDisabled => Some("relay-disabled"),
                    };
                    let user = world.set_user(
                        &user,
                        AdminUserPatch {
                            data_relay_mode: Some(mode),
                            channel: Some(channel.map(str::to_owned)),
                            ..Default::default()
                        },
                    );
                    let expected = switch
                        && match mode {
                            DataRelayMode::Off => false,
                            DataRelayMode::On => true,
                            DataRelayMode::Inherit => {
                                open_to_all || matches!(membership, Membership::RelayOn)
                            }
                        };
                    assert_eq!(
                        data_relay_entitled(&settings, &user),
                        expected,
                        "switch={switch} open={open_to_all} {membership:?} {mode:?}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 2 * 2 * 4 * 3);
}

#[test]
fn channel_changes_reach_nodes_grants_and_shares() {
    let world = World::new();
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        ..Default::default()
    });
    world.channel("early", false, None);
    let code = world.invite("early", None, None);
    let session = world.sign_up("alice", Some(&code)).unwrap();
    let alice = world.with(|c| users::by_id(c, &session.user.id).unwrap().unwrap());
    let bob = world.user("bob");
    let (alice_phone, alice_phone_view) = world.client(&alice, 10);
    let (bob_phone, _) = world.client(&bob, 20);
    let (alice_node, node) = world.node(&alice, 30);
    world.with(|c| {
        let request = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::all(),
            expires_at: None,
        };
        share_node(c, &alice, &node.device_id, &request, NOW).unwrap();
    });
    let homes = |world: &World| world.sync_revocations(&node.token, 0).relays;
    let relay_flag = |world: &World| {
        world
            .grant(&alice, &node.device_id, &alice_phone_view.id, None)
            .unwrap()
            .relay
    };

    // The channel does not grant it yet.
    assert_eq!(homes(&world), vec!["http://signal.test".to_owned()]);
    assert!(!relay_flag(&world));
    assert!(!world.admit(RelayTier::Data, &alice_node));
    assert!(!world.admit(RelayTier::Data, &bob_phone));

    // The channel grants it: the node moves, grants carry it, and Bob's
    // phone may reach Alice's node through it (her allowance).
    world.patch_channel(
        "early",
        ChannelPatch {
            data_relay: Some(true),
            ..Default::default()
        },
    );
    assert_eq!(homes(&world), vec!["http://data.test".to_owned()]);
    assert!(relay_flag(&world));
    assert!(world.admit(RelayTier::Data, &alice_node));
    assert!(world.admit(RelayTier::Data, &alice_phone));
    assert!(!world.admit(RelayTier::Signal, &alice_node));
    assert!(world.admit(RelayTier::Data, &bob_phone));
    let alice_now = world.reload(&alice);
    let alice_view = world.with(|c| user_view(&settings::load(c).unwrap(), &alice_now));
    assert!(alice_view.data_relay);

    // An account set to off stays off whatever the channel says.
    world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_mode: Some(DataRelayMode::Off),
            ..Default::default()
        },
    );
    assert_eq!(homes(&world), vec!["http://signal.test".to_owned()]);
    assert!(!relay_flag(&world));
    assert!(!world.admit(RelayTier::Data, &bob_phone));

    // Back to inherit; disabling the channel withdraws its grant.
    world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_mode: Some(DataRelayMode::Inherit),
            ..Default::default()
        },
    );
    assert!(relay_flag(&world));
    world.patch_channel(
        "early",
        ChannelPatch {
            disabled: Some(true),
            ..Default::default()
        },
    );
    assert!(!relay_flag(&world));
    assert!(!world.admit(RelayTier::Data, &alice_node));
    assert!(world.admit(RelayTier::Signal, &alice_node));
    // Disabling the channel leaves the account itself working.
    assert!(world.admit(RelayTier::Signal, &alice_phone));

    // The account's own `on` wins over a channel that grants nothing.
    world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_mode: Some(DataRelayMode::On),
            ..Default::default()
        },
    );
    assert!(relay_flag(&world));
    // And the operator switch still overrides everything.
    world.settings(SettingsPatch {
        data_relay_enabled: Some(false),
        ..Default::default()
    });
    assert!(!relay_flag(&world));
    assert!(!world.admit(RelayTier::Data, &alice_phone));
}

#[test]
fn the_old_allowance_flag_still_works() {
    let world = World::new();
    let alice = world.user("alice");
    let on = world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_allowed: Some(true),
            ..Default::default()
        },
    );
    assert_eq!(on.data_relay_mode, DataRelayMode::On);
    assert!(on.admin_view().data_relay_allowed);
    let back = world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_allowed: Some(false),
            ..Default::default()
        },
    );
    assert_eq!(back.data_relay_mode, DataRelayMode::Inherit);
    // The explicit mode wins when both are sent.
    let off = world.set_user(
        &alice,
        AdminUserPatch {
            data_relay_allowed: Some(true),
            data_relay_mode: Some(DataRelayMode::Off),
            ..Default::default()
        },
    );
    assert_eq!(off.data_relay_mode, DataRelayMode::Off);
}

#[test]
fn provider_accounts_join_the_providers_channel() {
    let world = World::new();
    let (mut provider, _) = provider(true, true);
    provider.channel = Some("primuse".into());
    let exchange = |claims| {
        world
            .store
            .call_blocking(|c| identities::exchange(c, &provider, &claims, NOW))
    };

    // The channel does not exist yet: no account, and the ticket is spent.
    assert!(matches!(
        exchange(ticket_claims("acct-1", "t1", None)),
        Err(Error::Forbidden(_))
    ));
    assert!(matches!(
        exchange(ticket_claims("acct-1", "t1", None)),
        Err(Error::Unauthorized)
    ));

    world.channel("primuse", true, None);
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        ..Default::default()
    });
    // No grant in the ticket: the account inherits, so the channel decides.
    let first = exchange(ticket_claims("acct-1", "t2", None)).unwrap();
    let user = world.with(|c| users::by_id(c, &first.user.id).unwrap().unwrap());
    assert_eq!(user.channel_name.as_deref(), Some("primuse"));
    assert_eq!(user.data_relay_mode, DataRelayMode::Inherit);
    assert!(first.user.data_relay);
    // A grant sets it to on; a later ticket without one hands it back.
    exchange(ticket_claims("acct-1", "t3", Some(true))).unwrap();
    assert_eq!(world.reload(&user).data_relay_mode, DataRelayMode::On);
    exchange(ticket_claims("acct-1", "t4", Some(false))).unwrap();
    assert_eq!(world.reload(&user).data_relay_mode, DataRelayMode::Inherit);
    // An administrator's `off` is not lifted by a ticket.
    world.set_user(
        &user,
        AdminUserPatch {
            data_relay_mode: Some(DataRelayMode::Off),
            ..Default::default()
        },
    );
    let blocked = exchange(ticket_claims("acct-1", "t5", Some(true))).unwrap();
    assert_eq!(world.reload(&user).data_relay_mode, DataRelayMode::Off);
    assert!(!blocked.user.data_relay);

    // Sign-up closed in the channel: new identities are turned away,
    // existing ones still sign in.
    world.patch_channel(
        "primuse",
        ChannelPatch {
            signup_enabled: Some(false),
            ..Default::default()
        },
    );
    assert!(matches!(
        exchange(ticket_claims("acct-2", "t6", None)),
        Err(Error::Forbidden(_))
    ));
    assert_eq!(
        exchange(ticket_claims("acct-1", "t7", None))
            .unwrap()
            .user
            .id,
        user.id
    );
    let audit = world.with(|c| recent_audit(c, 100).unwrap());
    assert!(
        audit
            .iter()
            .any(|entry| entry.action == "identity.signup.refused")
    );
}

#[test]
fn provider_accounts_join_their_apps_channel() {
    let world = World::new();
    let (mut provider, _) = provider(true, false);
    provider.channel = Some("primuse".into());
    provider.app_channels = [("viozi", "viozi"), ("lineby", "lineby")]
        .into_iter()
        .map(|(app, channel)| (app.to_owned(), channel.to_owned()))
        .collect();
    world.channel("primuse", false, None);
    world.channel("viozi", false, None);
    let exchange = |subject: &str, jti: &str, app: Option<&str>| {
        let mut claims = ticket_claims(subject, jti, None);
        claims.app = app.map(str::to_owned);
        world
            .store
            .call_blocking(|c| identities::exchange(c, &provider, &claims, NOW))
    };
    let channel_of = |session: &Session| {
        world.with(|c| {
            users::by_id(c, &session.user.id)
                .unwrap()
                .unwrap()
                .channel_name
        })
    };

    // Each app's new accounts join its channel; tickets for apps that are
    // not listed, or for no app, join the provider's channel.
    let viozi = exchange("acct-v", "t1", Some("viozi")).unwrap();
    assert_eq!(channel_of(&viozi).as_deref(), Some("viozi"));
    let primuse = exchange("acct-p", "t2", Some("primuse")).unwrap();
    assert_eq!(channel_of(&primuse).as_deref(), Some("primuse"));
    let unlisted = exchange("acct-u", "t3", Some("elsewhere")).unwrap();
    assert_eq!(channel_of(&unlisted).as_deref(), Some("primuse"));
    let no_app = exchange("acct-n", "t4", None).unwrap();
    assert_eq!(channel_of(&no_app).as_deref(), Some("primuse"));

    // Existing accounts stay where they are, whichever app signs in next.
    let again = exchange("acct-p", "t5", Some("viozi")).unwrap();
    assert_eq!(again.user.id, primuse.user.id);
    assert_eq!(channel_of(&again).as_deref(), Some("primuse"));

    // The app's channel decides about sign-up: `lineby` does not exist yet,
    // so its new accounts are refused while the others still sign up.
    assert!(matches!(
        exchange("acct-l", "t6", Some("lineby")),
        Err(Error::Forbidden(_))
    ));
    let refusal = world.with(|c| recent_audit(c, 1).unwrap().remove(0));
    assert_eq!(refusal.action, "identity.signup.refused");
    assert_eq!(
        refusal.detail.as_deref(),
        Some("primuse-ai channel_missing lineby")
    );
    world.channel("lineby", false, None);
    let lineby = exchange("acct-l", "t7", Some("lineby")).unwrap();
    assert_eq!(channel_of(&lineby).as_deref(), Some("lineby"));
    world.patch_channel(
        "viozi",
        ChannelPatch {
            signup_enabled: Some(false),
            ..Default::default()
        },
    );
    assert!(matches!(
        exchange("acct-v2", "t8", Some("viozi")),
        Err(Error::Forbidden(_))
    ));
    assert_eq!(
        exchange("acct-v", "t9", Some("viozi")).unwrap().user.id,
        viozi.user.id
    );
    assert!(exchange("acct-p2", "t10", Some("primuse")).is_ok());

    // The data relay follows each account's own channel.
    world.patch_channel(
        "viozi",
        ChannelPatch {
            data_relay: Some(true),
            ..Default::default()
        },
    );
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        ..Default::default()
    });
    let entitled = |session: &Session| {
        world.with(|c| {
            let user = users::by_id(c, &session.user.id).unwrap().unwrap();
            data_relay_entitled(&settings::load(c).unwrap(), &user)
        })
    };
    assert!(entitled(&viozi));
    assert!(!entitled(&primuse));
    assert!(!entitled(&lineby));
}

#[test]
fn invites_validate_their_limits() {
    let world = World::new();
    world.channel("early", false, None);
    let create = |max_uses, valid_days| {
        world.with(|c| {
            let request = InviteCreate {
                max_uses,
                valid_days,
            };
            channels::create_invite(c, None, "early", &request, NOW)
        })
    };
    assert!(matches!(create(Some(0), None), Err(Error::Invalid(_))));
    assert!(matches!(create(None, Some(0)), Err(Error::Invalid(_))));
    assert!(matches!(create(None, Some(5000)), Err(Error::Invalid(_))));
    let created = create(Some(3), Some(30)).unwrap();
    assert_eq!(created.invite.expires_at, Some(NOW + 30 * 86_400));
    assert_eq!(created.invite.state, InviteState::Active);
    assert!(matches!(
        world.with(|c| {
            channels::create_invite(c, None, "missing", &InviteCreate::default(), NOW)
        }),
        Err(Error::NotFound)
    ));
    // Revoking is recorded and kept in the list.
    let revoked =
        world.with(|c| channels::revoke_invite(c, None, &created.invite.id, NOW).unwrap());
    assert_eq!(revoked.state, InviteState::Revoked);
    assert_eq!(world.uses("early"), vec![(0, InviteState::Revoked)]);
}
