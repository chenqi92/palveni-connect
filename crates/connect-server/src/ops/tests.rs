//! Multi-tenant isolation and relay entitlement, against an in-memory database.

use palveni_connect_proto::api::{
    AdminUserPatch, DataRelayMode, DeviceKind, DialInfo, EnrollStart, GrantRequest,
    NodeCredentials, NodeSync, RegisterDevice, RelayDirectory, RelayInfo, ServiceInfo,
    SettingsPatch, ShareRequest,
};
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_proto::{SecretIdentity, ServiceScope, verify_grant};
use rusqlite::Connection;

use super::*;
use crate::ops::identities;
use crate::policy::{RelayTier, relay_admission};
use crate::store::{Store, challenges, settings, users};

pub(super) const NOW: u64 = 1_800_000_000;

fn relay_info(url: &str) -> RelayInfo {
    RelayInfo {
        url: url.to_owned(),
        name: "local".to_owned(),
        region: None,
    }
}

pub(super) struct World {
    pub(super) store: Store,
    pub(super) server: SecretIdentity,
    pub(super) relays: RelayDirectory,
}

impl World {
    pub(super) fn new() -> Self {
        Self {
            store: Store::open_in_memory().unwrap(),
            server: SecretIdentity::from_secret_bytes(&[1; 32]),
            relays: RelayDirectory {
                signal: vec![relay_info("http://signal.test")],
                data: vec![relay_info("http://data.test")],
            },
        }
    }

    pub(super) fn with<R>(&self, f: impl FnOnce(&mut Connection) -> R) -> R {
        self.store.call_blocking(|c| Ok(f(c))).unwrap()
    }

    pub(super) fn user(&self, name: &str) -> User {
        self.with(|c| users::insert(c, name, "$argon2id$v=19$unused", false, NOW).unwrap())
    }

    pub(super) fn reload(&self, user: &User) -> User {
        self.with(|c| users::by_id(c, &user.id).unwrap().unwrap())
    }

    pub(super) fn client(&self, user: &User, seed: u8) -> (SecretIdentity, DeviceView) {
        let identity = SecretIdentity::from_secret_bytes(&[seed; 32]);
        let view = self.with(|c| {
            let (challenge, _) =
                challenges::issue(c, ProofPurpose::RegisterDevice, Some(&user.id), NOW).unwrap();
            let request = RegisterDevice {
                endpoint_id: identity.public(),
                name: "phone".into(),
                platform: Some("ios".into()),
                signature: sign_proof(&identity, ProofPurpose::RegisterDevice, &challenge),
                challenge,
            };
            register_device(c, user, &request, NOW).unwrap()
        });
        (identity, view)
    }

    pub(super) fn node(&self, owner: &User, seed: u8) -> (SecretIdentity, NodeCredentials) {
        let identity = SecretIdentity::from_secret_bytes(&[seed; 32]);
        let credentials = self.with(|c| {
            let (key, _) = create_enroll_key(c, owner, NOW).unwrap();
            let (challenge, _) = challenges::issue(c, ProofPurpose::EnrollNode, None, NOW).unwrap();
            let request = EnrollWithKey {
                enroll_key: key,
                endpoint_id: identity.public(),
                name: "home nas".into(),
                platform: Some("linux".into()),
                signature: sign_proof(&identity, ProofPurpose::EnrollNode, &challenge),
                challenge,
            };
            enroll_with_key(c, &self.server, &request, NOW).unwrap()
        });
        let sync = NodeSync {
            relay_usage: None,
            lock_keys: None,
            addr: DialInfo {
                backup_relay_url: None,
                relay_url: Some("http://signal.test".into()),
                direct_addrs: vec!["192.168.1.2:41641".into()],
            },
            services: vec![service("echo"), service("secret")],
            revocation_cursor: 0,
        };
        self.with(|c| {
            let (node, owner) = node_for_token(c, &credentials.token).unwrap().unwrap();
            node_sync(c, &self.relays, &node, &owner, &sync, NOW).unwrap();
        });
        (identity, credentials)
    }

    pub(super) fn grant(
        &self,
        user: &User,
        node_id: &str,
        device_id: &str,
        services: Option<ServiceScope>,
    ) -> Result<GrantReply> {
        self.store.call_blocking(|c| {
            let request = GrantRequest {
                device_id: device_id.to_owned(),
                services,
            };
            issue_grant(c, &self.server, &self.relays, user, node_id, &request, NOW)
        })
    }

    pub(super) fn sync_revocations(&self, token: &str, cursor: u64) -> NodeSyncReply {
        self.with(|c| {
            let (node, owner) = node_for_token(c, token).unwrap().unwrap();
            let sync = NodeSync {
                relay_usage: None,
                lock_keys: None,
                addr: DialInfo {
                    backup_relay_url: None,
                    relay_url: node.relay_url.clone(),
                    direct_addrs: Vec::new(),
                },
                services: node.services.clone(),
                revocation_cursor: cursor,
            };
            node_sync(c, &self.relays, &node, &owner, &sync, NOW).unwrap()
        })
    }

    pub(super) fn admit(&self, tier: RelayTier, identity: &SecretIdentity) -> bool {
        self.with(|c| {
            let settings = settings::load(c).unwrap();
            let current = current_relays(c, &self.relays, &settings, NOW).unwrap();
            relay_admission(c, &settings, &current, tier, &identity.public(), NOW).unwrap()
        })
    }

    pub(super) fn settings(&self, patch: SettingsPatch) {
        let admin = self.user(&format!("admin{}", rand_suffix()));
        self.with(|c| update_settings(c, Some(&admin.id), &patch, NOW).unwrap());
    }
}

fn rand_suffix() -> String {
    uuid::Uuid::now_v7().simple().to_string()[24..].to_owned()
}

fn service(id: &str) -> ServiceInfo {
    ServiceInfo {
        id: id.into(),
        name: id.into(),
        kind: "tcp".into(),
    }
}

#[test]
fn nodes_of_one_account_are_invisible_to_another() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (_, alice_phone) = world.client(&alice, 10);
    let (_, bob_phone) = world.client(&bob, 20);
    let (_, node) = world.node(&alice, 30);

    let alice_nodes = world.with(|c| list_nodes(c, &alice, NOW).unwrap());
    assert_eq!(alice_nodes.len(), 1);
    assert!(alice_nodes[0].online && !alice_nodes[0].shared);
    assert!(world.with(|c| list_nodes(c, &bob, NOW).unwrap()).is_empty());

    // Bob cannot mint a grant for Alice's node, with his device or hers.
    assert!(matches!(
        world.grant(&bob, &node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        world.grant(&bob, &node.device_id, &alice_phone.id, None),
        Err(Error::NotFound)
    ));
    // Nor can Alice use Bob's device as the client of her own grant.
    assert!(matches!(
        world.grant(&alice, &node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
    // Bob cannot manage, share, inspect or delete Alice's node or devices.
    world.with(|c| {
        assert!(matches!(
            list_shares(c, &bob, &node.device_id),
            Err(Error::NotFound)
        ));
        let share = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::all(),
            expires_at: None,
        };
        assert!(matches!(
            share_node(c, &bob, &node.device_id, &share, NOW),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            remove_device(c, &bob, &node.device_id, NOW),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            remove_device(c, &bob, &alice_phone.id, NOW),
            Err(Error::NotFound)
        ));
        assert_eq!(list_devices(c, &bob).unwrap().len(), 1);
    });

    // Alice's own grant names her node and her device.
    let reply = world
        .grant(&alice, &node.device_id, &alice_phone.id, None)
        .unwrap();
    let claims = verify_grant(&reply.grant, &world.server.public()).unwrap();
    assert_eq!(claims.node_device, node.device_id);
    assert_eq!(claims.client_device, alice_phone.id);
    assert_eq!(claims.client, alice_phone.endpoint_id);
    assert!(claims.services.is_all());
    // The node (an older one) reported a direct address: it is neither
    // stored nor handed out; only the home relay is.
    assert!(reply.node.direct_addrs.is_empty());
    assert_eq!(reply.node.relay_url.as_deref(), Some("http://signal.test"));
}

#[test]
fn node_addresses_are_never_stored() {
    let world = World::new();
    let alice = world.user("alice");
    // `world.node` syncs with a home-network address, as older nodes did.
    let (_, node) = world.node(&alice, 30);
    world.with(|c| {
        let columns: Vec<String> = c
            .prepare("SELECT name FROM pragma_table_info('devices')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            !columns.iter().any(|column| column.contains("addr")),
            "{columns:?}"
        );
        // Nothing anywhere in the database holds the address.
        let dump: Vec<String> = c
            .prepare("SELECT quote(d.relay_url) || ' ' || quote(d.services_json) FROM devices d")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            dump.iter().all(|row| !row.contains("192.168.1.2")),
            "{dump:?}"
        );
        let stored = crate::store::devices::by_id(c, &node.device_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.relay_url.as_deref(), Some("http://signal.test"));
    });
    // Malformed or excessive addresses from an old node are ignored, not refused.
    world.with(|c| {
        let (node, owner) = node_for_token(c, &node.token).unwrap().unwrap();
        let sync = NodeSync {
            relay_usage: None,
            lock_keys: None,
            addr: DialInfo {
                backup_relay_url: None,
                relay_url: Some("http://signal.test".into()),
                direct_addrs: vec!["not an address".into(); 100],
            },
            services: vec![],
            revocation_cursor: 0,
        };
        node_sync(c, &world.relays, &node, &owner, &sync, NOW).unwrap();
    });
}

#[test]
fn shares_limit_services_and_withdrawal_revokes_tunnels() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (_, bob_phone) = world.client(&bob, 20);
    let (_, node) = world.node(&alice, 30);

    let share = world.with(|c| {
        let request = ShareRequest {
            username: "BOB".into(),
            services: ServiceScope::only(["echo"]),
            expires_at: None,
        };
        share_node(c, &alice, &node.device_id, &request, NOW).unwrap()
    });
    let bob_nodes = world.with(|c| list_nodes(c, &bob, NOW).unwrap());
    assert_eq!(bob_nodes.len(), 1);
    assert!(bob_nodes[0].shared);
    assert_eq!(bob_nodes[0].owner_name, "alice");
    let visible: Vec<&str> = bob_nodes[0]
        .services
        .iter()
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(visible, ["echo"]);

    let reply = world
        .grant(&bob, &node.device_id, &bob_phone.id, None)
        .unwrap();
    let claims = verify_grant(&reply.grant, &world.server.public()).unwrap();
    assert_eq!(claims.services, ServiceScope::only(["echo"]));
    assert_eq!(claims.owner, alice.id);
    assert_eq!(claims.user, bob.id);
    assert!(matches!(
        world.grant(
            &bob,
            &node.device_id,
            &bob_phone.id,
            Some(ServiceScope::only(["secret"]))
        ),
        Err(Error::Forbidden(_))
    ));

    let first_sync = world.sync_revocations(&node.token, 0);
    assert!(first_sync.revocations.is_empty());

    // Shortening an existing share still forces a reconnect with a new grant.
    world.with(|c| {
        let request = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::only(["echo"]),
            expires_at: Some(NOW + 60),
        };
        share_node(c, &alice, &node.device_id, &request, NOW).unwrap();
    });
    let changed = world.sync_revocations(&node.token, first_sync.revocation_cursor);
    assert_eq!(changed.revocations.len(), 1);
    assert_eq!(changed.revocations[0].client, bob_phone.endpoint_id);

    // Withdrawing the share revokes Bob's device on that node, and only there.
    let cursor = changed.revocation_cursor;
    world.with(|c| remove_share(c, &alice, &share.id, NOW).unwrap());
    let reply = world.sync_revocations(&node.token, cursor);
    let revoked: Vec<_> = reply.revocations.iter().map(|r| r.client).collect();
    assert_eq!(revoked, [bob_phone.endpoint_id]);
    assert!(matches!(
        world.grant(&bob, &node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
    assert!(world.with(|c| list_nodes(c, &bob, NOW).unwrap()).is_empty());
}

#[test]
fn expired_shares_grant_nothing() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (_, bob_phone) = world.client(&bob, 20);
    let (_, node) = world.node(&alice, 30);
    world.with(|c| {
        let request = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::all(),
            expires_at: Some(NOW + 10),
        };
        share_node(c, &alice, &node.device_id, &request, NOW).unwrap();
    });
    world
        .grant(&bob, &node.device_id, &bob_phone.id, None)
        .unwrap();
    let later = world.store.call_blocking(|c| {
        let request = GrantRequest {
            device_id: bob_phone.id.clone(),
            services: None,
        };
        issue_grant(
            c,
            &world.server,
            &world.relays,
            &bob,
            &node.device_id,
            &request,
            NOW + 10,
        )
    });
    assert!(matches!(later, Err(Error::NotFound)));
}

#[test]
fn device_registration_requires_a_fresh_proof_of_the_key() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (alice_key, _) = world.client(&alice, 10);
    let mallory = SecretIdentity::from_secret_bytes(&[66; 32]);

    world.with(|c| {
        // Bob claims Alice's public key but cannot sign for it.
        let (challenge, _) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&bob.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: alice_key.public(),
            name: "stolen".into(),
            platform: None,
            signature: sign_proof(&mallory, ProofPurpose::RegisterDevice, &challenge),
            challenge,
        };
        assert!(matches!(
            register_device(c, &bob, &request, NOW),
            Err(Error::Forbidden(_))
        ));

        // A challenge issued to Alice does not work for Bob.
        let (challenge, _) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&alice.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: mallory.public(),
            name: "x".into(),
            platform: None,
            signature: sign_proof(&mallory, ProofPurpose::RegisterDevice, &challenge),
            challenge: challenge.clone(),
        };
        assert!(matches!(
            register_device(c, &bob, &request, NOW),
            Err(Error::Forbidden(_))
        ));
        // ... and it was consumed by that attempt.
        assert!(matches!(
            register_device(c, &alice, &request, NOW),
            Err(Error::Forbidden(_))
        ));

        // A node-enrollment proof is not a device-registration proof.
        let (challenge, _) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&bob.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: mallory.public(),
            name: "x".into(),
            platform: None,
            signature: sign_proof(&mallory, ProofPurpose::EnrollNode, &challenge),
            challenge,
        };
        assert!(matches!(
            register_device(c, &bob, &request, NOW),
            Err(Error::Forbidden(_))
        ));

        // Expired challenges are refused.
        let (challenge, expires_at) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&bob.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: mallory.public(),
            name: "x".into(),
            platform: None,
            signature: sign_proof(&mallory, ProofPurpose::RegisterDevice, &challenge),
            challenge,
        };
        assert!(matches!(
            register_device(c, &bob, &request, expires_at),
            Err(Error::Forbidden(_))
        ));

        // Alice's genuine key, proven by Alice's own device, under Bob: conflict.
        let (challenge, _) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&bob.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: alice_key.public(),
            name: "x".into(),
            platform: None,
            signature: sign_proof(&alice_key, ProofPurpose::RegisterDevice, &challenge),
            challenge,
        };
        assert!(matches!(
            register_device(c, &bob, &request, NOW),
            Err(Error::Conflict(_))
        ));
    });
}

/// Network tags as the API makes them, under a fixed key.
fn net(address: &str) -> String {
    enroll::NetworkKey::from_bytes([3; 32]).tag(address.parse().unwrap())
}

const HOME: &str = "203.0.113.7";

impl World {
    /// A node with key `seed` starts the code flow from `address`.
    fn start_code(&self, seed: u8, address: &str) -> EnrollStarted {
        let node_key = SecretIdentity::from_secret_bytes(&[seed; 32]);
        self.with(|c| {
            let (challenge, _) = challenges::issue(c, ProofPurpose::EnrollNode, None, NOW).unwrap();
            let request = EnrollStart {
                endpoint_id: node_key.public(),
                name: "nas".into(),
                platform: None,
                signature: sign_proof(&node_key, ProofPurpose::EnrollNode, &challenge),
                challenge,
            };
            enroll_start(c, &request, &net(address), NOW).unwrap()
        })
    }

    fn approve(&self, user: &User, code: &str, address: &str) -> Result<DeviceView> {
        self.with(|c| enroll_approve(c, user, code, &net(address), NOW + 1))
    }

    fn poll_status(&self, started: &EnrollStarted) -> EnrollStatus {
        self.with(|c| {
            enroll_poll(
                c,
                &self.server,
                &started.enroll_id,
                &started.poll_secret,
                NOW + 1,
            )
            .unwrap()
            .status
        })
    }
}

/// The first 8 symbols of a node's code.
fn short(started: &EnrollStarted) -> String {
    started.user_code[..9].to_owned()
}

#[test]
fn code_flow_binds_the_node_to_the_approving_account_once() {
    let world = World::new();
    let alice = world.user("alice");
    let started = world.start_code(30, HOME);
    // 16 symbols in four groups.
    assert_eq!(started.user_code.len(), 19);
    assert_eq!(started.user_code.matches('-').count(), 3);
    world.with(|c| {
        let pending = enroll_poll(
            c,
            &world.server,
            &started.enroll_id,
            &started.poll_secret,
            NOW,
        )
        .unwrap();
        assert_eq!(pending.status, EnrollStatus::Pending);
        assert!(matches!(
            enroll_poll(c, &world.server, &started.enroll_id, "pcp_wrong", NOW),
            Err(Error::NotFound)
        ));
        // The short code, typed carelessly, from the node's network.
        let typed = short(&started).to_lowercase().replace('-', " ");
        let node = enroll_approve(c, &alice, &typed, &net(HOME), NOW).unwrap();
        assert_eq!(node.kind, DeviceKind::Node);
        // Typed again (a retried request): the same node, nothing new.
        let again = enroll_approve(c, &alice, &started.user_code, &net(HOME), NOW).unwrap();
        assert_eq!(again.id, node.id);
        assert_eq!(devices::list_for_user(c, &alice.id).unwrap().len(), 1);
        let approved = enroll_poll(
            c,
            &world.server,
            &started.enroll_id,
            &started.poll_secret,
            NOW,
        )
        .unwrap();
        let credentials = approved.credentials.unwrap();
        assert_eq!(credentials.owner_name, "alice");
        assert_eq!(credentials.device_id, node.id);
        assert_eq!(credentials.server_key, world.server.public());
        assert!(node_for_token(c, &credentials.token).unwrap().is_some());
        let again = enroll_poll(
            c,
            &world.server,
            &started.enroll_id,
            &started.poll_secret,
            NOW,
        )
        .unwrap();
        assert!(again.credentials.is_none());
    });
}

#[test]
fn a_short_code_counts_only_on_the_network_the_node_started_from() {
    let world = World::new();
    let alice = world.user("alice");
    let mallory = world.user("mallory");

    // IPv4: the same address only.
    let started = world.start_code(30, HOME);
    for elsewhere in [
        "203.0.113.8",
        "198.51.100.7",
        "2001:db8::1",
        "::ffff:203.0.113.8",
    ] {
        assert!(
            matches!(
                world.approve(&mallory, &short(&started), elsewhere),
                Err(Error::DifferentNetwork)
            ),
            "{elsewhere}"
        );
    }
    // Refusals leave the code to its owner.
    assert_eq!(world.poll_status(&started), EnrollStatus::Pending);
    let node = world.approve(&alice, &short(&started), HOME).unwrap();
    assert_eq!(node_owner(&world, &node.id), alice.id);

    // IPv6: the same /64, whatever the rest.
    let started = world.start_code(31, "2001:db8:1:2::10");
    assert!(matches!(
        world.approve(&alice, &short(&started), "2001:db8:1:3::10"),
        Err(Error::DifferentNetwork)
    ));
    assert!(matches!(
        world.approve(&alice, &short(&started), "203.0.113.7"),
        Err(Error::DifferentNetwork)
    ));
    world
        .approve(&alice, &short(&started), "2001:db8:1:2:aaaa:bbbb:cccc:dddd")
        .unwrap();

    // IPv4 written as IPv6 (a socket bound to [::]) is that IPv4 address,
    // on either side.
    let started = world.start_code(32, "::ffff:198.51.100.20");
    assert!(matches!(
        world.approve(&alice, &short(&started), "198.51.100.21"),
        Err(Error::DifferentNetwork)
    ));
    world
        .approve(&alice, &short(&started), "198.51.100.20")
        .unwrap();
    let started = world.start_code(33, "198.51.100.30");
    world
        .approve(&alice, &short(&started), "::ffff:198.51.100.30")
        .unwrap();
}

fn node_owner(world: &World, node_id: &str) -> String {
    world.with(|c| devices::by_id(c, node_id).unwrap().unwrap().user_id)
}

#[test]
fn the_full_code_counts_from_anywhere_and_only_when_every_symbol_is_right() {
    let world = World::new();
    let alice = world.user("alice");
    let started = world.start_code(30, HOME);
    let full = started.user_code.clone();
    // One symbol off, anywhere in the second half or the first: not found,
    // like a code that does not exist.
    for position in [0, 10, 18] {
        let mut wrong: Vec<char> = full.chars().collect();
        wrong[position] = if wrong[position] == 'A' { 'B' } else { 'A' };
        let wrong: String = wrong.into_iter().collect();
        assert!(
            matches!(
                world.approve(&alice, &wrong, "198.51.100.7"),
                Err(Error::NotFound)
            ),
            "{wrong}"
        );
        // Not even from the node's own network.
        assert!(matches!(
            world.approve(&alice, &wrong, HOME),
            Err(Error::NotFound)
        ));
    }
    // Neither 8 nor 16 symbols: not found.
    for odd in ["", &full[..4], &full[..14], &format!("{full}X")] {
        assert!(
            matches!(world.approve(&alice, odd, HOME), Err(Error::NotFound)),
            "{odd}"
        );
    }
    assert_eq!(world.poll_status(&started), EnrollStatus::Pending);
    // The right one from another network, in lower case without dashes.
    let typed = full.to_lowercase().replace('-', "");
    let node = world.approve(&alice, &typed, "2001:db8:9::1").unwrap();
    assert_eq!(node_owner(&world, &node.id), alice.id);
    assert_eq!(world.poll_status(&started), EnrollStatus::Approved);
}

#[test]
fn a_used_code_answers_its_account_and_tells_others_it_is_taken() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let started = world.start_code(30, HOME);
    let node = world.approve(&alice, &short(&started), HOME).unwrap();
    // The network is forgotten once the code is approved.
    let origin = world.with(|c| {
        enroll::by_id(c, &started.enroll_id)
            .unwrap()
            .unwrap()
            .origin_network
    });
    assert_eq!(origin, None);

    // Alice again, in any form and from anywhere: the same node.
    for (code, address) in [
        (short(&started), HOME),
        (short(&started), "198.51.100.7"),
        (started.user_code.clone(), "198.51.100.7"),
    ] {
        assert_eq!(world.approve(&alice, &code, address).unwrap().id, node.id);
    }
    // Bob, with either form, even from the node's network: taken.
    for (code, address) in [
        (short(&started), HOME),
        (short(&started), "198.51.100.7"),
        (started.user_code.clone(), "198.51.100.7"),
    ] {
        assert!(
            matches!(world.approve(&bob, &code, address), Err(Error::CodeUsed)),
            "{code} {address}"
        );
    }
    // A wrong full code says nothing about it.
    let mut wrong = started.user_code.clone();
    wrong.replace_range(18.., if wrong.ends_with('A') { "B" } else { "A" });
    assert!(matches!(
        world.approve(&bob, &wrong, HOME),
        Err(Error::NotFound)
    ));
    // Still so after the node collected its credentials.
    let credentials = world.with(|c| {
        enroll_poll(
            c,
            &world.server,
            &started.enroll_id,
            &started.poll_secret,
            NOW + 2,
        )
        .unwrap()
        .credentials
        .unwrap()
    });
    assert_eq!(credentials.owner_name, "alice");
    assert!(matches!(
        world.approve(&bob, &short(&started), HOME),
        Err(Error::CodeUsed)
    ));
    assert_eq!(
        world.approve(&alice, &short(&started), HOME).unwrap().id,
        node.id
    );
    // Once Alice removed the node, the code has nothing left to give her.
    world.with(|c| remove_device(c, &alice, &node.id, NOW + 3).unwrap());
    assert!(matches!(
        world.approve(&alice, &short(&started), HOME),
        Err(Error::NotFound)
    ));
    // After the code expired, it is unknown to everyone. Expired enrollments
    // are kept an hour longer, then deleted.
    let expired = started.expires_at;
    world.with(|c| {
        for user in [&alice, &bob] {
            assert!(matches!(
                enroll_approve(c, user, &short(&started), &net(HOME), expired),
                Err(Error::NotFound)
            ));
        }
        assert_eq!(enroll::prune(c, expired + 3599).unwrap(), 0);
        assert_eq!(enroll::prune(c, expired + 3600).unwrap(), 1);
    });
}

#[test]
fn enrollments_from_before_the_upgrade_need_a_new_code() {
    let world = World::new();
    let alice = world.user("alice");
    let started = world.start_code(30, HOME);
    // As a version 4 server stored it: the hash of 8 symbols, no full code
    // and no network.
    world.with(|c| {
        c.execute(
            "UPDATE enrollments SET full_code_hash = NULL, origin_network = NULL WHERE id = ?1",
            [&started.enroll_id],
        )
        .unwrap();
    });
    // Its short code counts from no network, and it has no full code.
    for address in [HOME, "198.51.100.7"] {
        assert!(matches!(
            world.approve(&alice, &short(&started), address),
            Err(Error::DifferentNetwork)
        ));
        assert!(matches!(
            world.approve(&alice, &started.user_code, address),
            Err(Error::NotFound)
        ));
    }
    assert_eq!(world.poll_status(&started), EnrollStatus::Pending);
}

#[test]
fn relay_admission_follows_the_switches_and_the_owner() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (alice_phone, _) = world.client(&alice, 10);
    let (bob_phone, _) = world.client(&bob, 20);
    let (alice_node, alice_creds) = world.node(&alice, 30);
    let (bob_node, _) = world.node(&bob, 40);
    let stranger = SecretIdentity::from_secret_bytes(&[99; 32]);

    // Signal relay: every registered endpoint, nobody else.
    for registered in [&alice_phone, &bob_phone, &alice_node, &bob_node] {
        assert!(world.admit(RelayTier::Signal, registered));
    }
    assert!(!world.admit(RelayTier::Signal, &stranger));

    // Data relay: off by default for everyone.
    for endpoint in [&alice_phone, &bob_phone, &alice_node, &bob_node] {
        assert!(!world.admit(RelayTier::Data, endpoint));
    }
    let grant = |user: &User, node: &NodeCredentials, device: &str| {
        world.grant(user, &node.device_id, device, None).unwrap()
    };
    let alice_phone_id = world.with(|c| {
        devices::by_endpoint(c, &alice_phone.public())
            .unwrap()
            .unwrap()
            .id
    });
    assert!(!grant(&alice, &alice_creds, &alice_phone_id).relay);

    // Switched on, but Alice has no allowance yet.
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        ..Default::default()
    });
    assert!(!world.admit(RelayTier::Data, &alice_node));
    assert_eq!(
        world.sync_revocations(&alice_creds.token, 0).relays,
        vec!["http://signal.test".to_owned()]
    );

    // An administrator allows Alice.
    let admin = world.user("root");
    world.with(|c| {
        let patch = AdminUserPatch {
            data_relay_allowed: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&admin.id), &alice.id, &patch, NOW).unwrap();
    });
    let alice = world.reload(&alice);
    assert!(world.admit(RelayTier::Data, &alice_node));
    assert!(world.admit(RelayTier::Data, &alice_phone));
    assert!(!world.admit(RelayTier::Data, &bob_phone));
    assert!(!world.admit(RelayTier::Data, &bob_node));
    // Alice's node now lives on the data relay only; her phone keeps the
    // signal relay as its home.
    assert!(!world.admit(RelayTier::Signal, &alice_node));
    assert!(world.admit(RelayTier::Signal, &alice_phone));
    assert!(world.admit(RelayTier::Signal, &bob_node));
    assert!(grant(&alice, &alice_creds, &alice_phone_id).relay);
    assert_eq!(
        world.sync_revocations(&alice_creds.token, 0).relays,
        vec!["http://data.test".to_owned()]
    );

    // Bob's phone may use it to reach Alice's shared node; Bob's node may not.
    world.with(|c| {
        let request = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::all(),
            expires_at: None,
        };
        share_node(c, &alice, &alice_creds.device_id, &request, NOW).unwrap();
    });
    assert!(world.admit(RelayTier::Data, &bob_phone));
    assert!(!world.admit(RelayTier::Data, &bob_node));

    // Open to everyone.
    world.settings(SettingsPatch {
        data_relay_open_to_all: Some(true),
        ..Default::default()
    });
    assert!(world.admit(RelayTier::Data, &bob_node));

    // The operator switch overrides everything.
    world.settings(SettingsPatch {
        data_relay_enabled: Some(false),
        ..Default::default()
    });
    for endpoint in [&alice_phone, &bob_phone, &alice_node, &bob_node] {
        assert!(!world.admit(RelayTier::Data, endpoint));
        assert!(world.admit(RelayTier::Signal, endpoint));
    }
}

#[test]
fn a_server_without_a_data_relay_never_promises_one() {
    let mut world = World::new();
    world.relays.data.clear();
    let alice = world.user("alice");
    let (_, phone) = world.client(&alice, 10);
    let (node_identity, node) = world.node(&alice, 30);
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        data_relay_open_to_all: Some(true),
        ..Default::default()
    });
    assert!(
        !world
            .grant(&alice, &node.device_id, &phone.id, None)
            .unwrap()
            .relay
    );
    assert_eq!(
        world.sync_revocations(&node.token, 0).relays,
        vec!["http://signal.test".to_owned()]
    );
    // With no data relay to move to, the node keeps the signal relay.
    assert!(world.admit(RelayTier::Signal, &node_identity));
}

#[test]
fn disabling_an_account_cuts_both_directions() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let admin = world.user("root");
    world.with(|c| {
        users::update(
            c,
            &admin.id,
            &users::Changes {
                is_admin: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    });
    let (_, bob_phone) = world.client(&bob, 20);
    let (alice_phone_key, _) = world.client(&alice, 10);
    let (_, alice_node) = world.node(&alice, 30);
    let (_, bob_node) = world.node(&bob, 40);
    world.with(|c| {
        let share = |to: &str| ShareRequest {
            username: to.into(),
            services: ServiceScope::all(),
            expires_at: None,
        };
        share_node(c, &alice, &alice_node.device_id, &share("bob"), NOW).unwrap();
        share_node(c, &bob, &bob_node.device_id, &share("alice"), NOW).unwrap();
        sessions::create(c, &alice.id, NOW).unwrap();
    });
    let alice_cursor = world
        .sync_revocations(&alice_node.token, 0)
        .revocation_cursor;
    let bob_cursor = world.sync_revocations(&bob_node.token, 0).revocation_cursor;

    world.with(|c| {
        let patch = AdminUserPatch {
            disabled: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&admin.id), &alice.id, &patch, NOW).unwrap();
        // Alice's node can no longer sync, so it stops serving.
        assert!(node_for_token(c, &alice_node.token).unwrap().is_none());
    });
    // Bob's node is told to drop Alice's phone.
    let revoked: Vec<_> = world
        .sync_revocations(&bob_node.token, bob_cursor)
        .revocations
        .iter()
        .map(|r| r.client)
        .collect();
    assert_eq!(revoked, [alice_phone_key.public()]);
    let _ = alice_cursor;
    // Bob can no longer reach Alice's node.
    assert!(matches!(
        world.grant(&bob, &alice_node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
    assert!(world.with(|c| list_nodes(c, &bob, NOW).unwrap()).len() == 1);
}

#[test]
fn the_last_administrator_stays() {
    let world = World::new();
    let admin = world.user("root");
    world.with(|c| {
        users::update(
            c,
            &admin.id,
            &users::Changes {
                is_admin: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let admin = users::by_id(c, &admin.id).unwrap().unwrap();
        let demote = AdminUserPatch {
            is_admin: Some(false),
            ..Default::default()
        };
        assert!(matches!(
            patch_user(c, Some(&admin.id), &admin.id, &demote, NOW),
            Err(Error::Invalid(_))
        ));
    });
}

#[test]
fn grants_reread_the_caller_and_never_outlive_a_share() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let (_, node) = world.node(&alice, 30);
    let (_, bob_phone) = world.client(&bob, 20);
    world.with(|c| {
        let request = ShareRequest {
            username: "bob".into(),
            services: ServiceScope::all(),
            expires_at: Some(NOW + 60),
        };
        share_node(c, &alice, &node.device_id, &request, NOW).unwrap();
    });
    // A grant through a share ends with the share.
    let reply = world
        .grant(&bob, &node.device_id, &bob_phone.id, None)
        .unwrap();
    assert_eq!(reply.expires_at, NOW + 60);

    // Bob is disabled while a request still carries his old account record.
    let stale_bob = bob.clone();
    let admin = world.user("root");
    world.with(|c| {
        let patch = AdminUserPatch {
            disabled: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&admin.id), &bob.id, &patch, NOW).unwrap();
    });
    assert!(matches!(
        world.grant(&stale_bob, &node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
}

#[test]
fn nodes_cannot_publish_foreign_relay_urls() {
    let world = World::new();
    let alice = world.user("alice");
    let (_, creds) = world.node(&alice, 30);
    let (_, phone) = world.client(&alice, 10);
    world.with(|c| {
        let (node, owner) = node_for_token(c, &creds.token).unwrap().unwrap();
        let sync = NodeSync {
            relay_usage: None,
            lock_keys: None,
            addr: DialInfo {
                backup_relay_url: None,
                relay_url: Some("https://attacker.example/".into()),
                direct_addrs: vec![],
            },
            services: vec![],
            revocation_cursor: 0,
        };
        node_sync(c, &world.relays, &node, &owner, &sync, NOW).unwrap();
    });
    let reply = world
        .grant(&alice, &creds.device_id, &phone.id, None)
        .unwrap();
    assert_eq!(reply.node.relay_url, None);
}

#[test]
fn accounts_have_device_quotas() {
    let world = World::new();
    let alice = world.user("alice");
    for seed in 0..u8::try_from(MAX_CLIENT_DEVICES).unwrap() {
        world.client(&alice, 100 + seed);
    }
    let identity = SecretIdentity::from_secret_bytes(&[250; 32]);
    let result = world.store.call_blocking(|c| {
        let (challenge, _) =
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&alice.id), NOW).unwrap();
        let request = RegisterDevice {
            endpoint_id: identity.public(),
            name: "one too many".into(),
            platform: None,
            signature: sign_proof(&identity, ProofPurpose::RegisterDevice, &challenge),
            challenge,
        };
        register_device(c, &alice, &request, NOW)
    });
    assert!(matches!(result, Err(Error::Conflict(_))));
}

pub(super) fn provider(
    signup: bool,
    relay: bool,
) -> (crate::config::IdentityProvider, SecretIdentity) {
    let key = SecretIdentity::from_secret_bytes(&[77; 32]);
    let provider = crate::config::IdentityProvider {
        id: "primuse-ai".into(),
        public_key: key.public(),
        issuer: None,
        audience: "palveni-connect".into(),
        allow_signup: signup,
        relay_from_ticket: relay,
        channel: None,
        app_channels: Default::default(),
    };
    (provider, key)
}

pub(super) fn ticket_claims(
    sub: &str,
    jti: &str,
    relay: Option<bool>,
) -> palveni_connect_proto::ticket::TicketClaims {
    palveni_connect_proto::ticket::TicketClaims {
        iss: "primuse-ai".into(),
        aud: "palveni-connect".into(),
        sub: sub.into(),
        iat: NOW,
        exp: NOW + 300,
        jti: jti.into(),
        app: Some("primuse".into()),
        plan: Some("plus".into()),
        tier: Some(100),
        relay,
    }
}

#[test]
fn provider_tickets_sign_in_once_each_and_follow_the_ticket() {
    let world = World::new();
    let (with_signup, _) = provider(true, true);
    let exchange = |provider: &crate::config::IdentityProvider, claims| {
        world
            .store
            .call_blocking(|c| identities::exchange(c, provider, &claims, NOW))
    };

    // First sign-in creates an account without a password; the ticket grants relay.
    let first = exchange(&with_signup, ticket_claims("acct-1", "t1", Some(true))).unwrap();
    assert!(first.user.username.starts_with("primuse-ai-"));
    let user = world.with(|c| users::by_id(c, &first.user.id).unwrap().unwrap());
    assert_eq!(user.password_hash, identities::NO_PASSWORD);
    assert_eq!(user.data_relay_mode, DataRelayMode::On);
    assert!(user.channel_id.is_none());

    // The same identity comes back to the same account; a ticket without
    // the grant hands the decision back to the channel.
    let again = exchange(&with_signup, ticket_claims("acct-1", "t2", Some(false))).unwrap();
    assert_eq!(again.user.id, first.user.id);
    assert_eq!(world.reload(&user).data_relay_mode, DataRelayMode::Inherit);

    // A ticket works once.
    assert!(matches!(
        exchange(&with_signup, ticket_claims("acct-1", "t2", Some(false))),
        Err(Error::Unauthorized)
    ));

    // Without sign-up, unknown identities are turned away.
    let (no_signup, _) = provider(false, false);
    assert!(matches!(
        exchange(&no_signup, ticket_claims("acct-2", "t3", None)),
        Err(Error::Forbidden(_))
    ));

    // A disabled account cannot come back through its identity.
    let admin = world.user("root");
    world.with(|c| {
        let patch = AdminUserPatch {
            disabled: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&admin.id), &user.id, &patch, NOW).unwrap();
    });
    assert!(matches!(
        exchange(&with_signup, ticket_claims("acct-1", "t4", None)),
        Err(Error::Unauthorized)
    ));
}

#[test]
fn identities_link_to_one_account_only() {
    let world = World::new();
    let (provider, _) = provider(true, false);
    let alice = world.user("alice");
    let bob = world.user("bob");
    let link = |user: &User, claims| {
        world
            .store
            .call_blocking(|c| identities::link(c, user, &provider, &claims, NOW))
    };
    link(&alice, ticket_claims("acct-9", "l1", None)).unwrap();
    assert!(matches!(
        link(&bob, ticket_claims("acct-9", "l2", None)),
        Err(Error::Conflict(_))
    ));
    // Alice's identity now signs into Alice's account.
    let session = world
        .store
        .call_blocking(|c| {
            identities::exchange(c, &provider, &ticket_claims("acct-9", "l3", None), NOW)
        })
        .unwrap();
    assert_eq!(session.user.id, alice.id);
}

#[test]
fn backup_routes_are_unique_live_and_never_chosen_by_untrusted_nodes() {
    let mut world = World::new();
    let alice = world.user("alice");
    let (_, creds) = world.node(&alice, 30);
    let (_, phone) = world.client(&alice, 10);
    let backup = "http://signal2.test";
    world.relays.signal.push(relay_info(backup));
    for url in [
        "https://unknown.test/",
        "http://signal.test",
        "http://data.test",
        backup,
    ] {
        world.with(|c| {
            let (node, owner) = node_for_token(c, &creds.token).unwrap().unwrap();
            let sync = NodeSync {
                relay_usage: None,
                lock_keys: None,
                addr: DialInfo {
                    relay_url: node.relay_url.clone(),
                    backup_relay_url: Some(url.into()),
                    direct_addrs: vec![],
                },
                services: node.services.clone(),
                revocation_cursor: 0,
            };
            assert!(
                node_sync(c, &world.relays, &node, &owner, &sync, NOW)
                    .unwrap()
                    .allow_backup_relay
            );
        });
        let node = world
            .grant(&alice, &creds.device_id, &phone.id, None)
            .unwrap()
            .node;
        assert_eq!(
            node.backup_relay_url.as_deref(),
            (url == backup).then_some(backup)
        );
    }
    world.relays.signal.remove(0);
    let node = world
        .grant(&alice, &creds.device_id, &phone.id, None)
        .unwrap()
        .node;
    assert_eq!(node.relay_url.as_deref(), Some(backup));
    assert!(node.backup_relay_url.is_none());
}

#[test]
fn relay_quota_aggregates_nodes_ignores_retries_and_resets_by_calendar_month() {
    use crate::quota::{configure, report, summary};
    use palveni_connect_proto::api::{RelayQuota, RelayUsage};

    let world = World::new();
    let owner = world.user("alice");
    let (key, first) = world.node(&owner, 23);
    let (_, second) = world.node(&owner, 24);
    let (_, phone) = world.client(&owner, 20);
    world.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        data_relay_open_to_all: Some(true),
        ..Default::default()
    });

    let configure_limits =
        |limit| world.with(|c| configure(c, &owner.id, Some(limit), None, NOW).unwrap());
    let sync = |node: &str, meter: u64, bytes: u64, now: u64| {
        world.with(|c| report(c, node, &owner.id, Some(&RelayUsage { meter, bytes }), now).unwrap())
    };
    let first = &first.device_id;
    let second = &second.device_id;
    assert_eq!(sync(first, 0, 99, NOW), RelayQuota::default());
    assert!(world.grant(&owner, first, &phone.id, None).unwrap().relay);
    configure_limits(Some(100));
    assert!(!world.grant(&owner, first, &phone.id, None).unwrap().relay);
    assert!(!world.admit(RelayTier::Data, &key));
    assert!(world.admit(RelayTier::Signal, &key));

    let a = sync(first, 0, 0, NOW).meter;
    let b = sync(second, 0, 0, NOW).meter;
    assert_ne!(a, 0);
    assert!(world.grant(&owner, first, &phone.id, None).unwrap().relay);
    assert!(world.admit(RelayTier::Data, &key));
    for bytes in [40, 40, 20, 60] {
        assert!(!sync(first, a, bytes, NOW).blocked);
    }
    let restarted = sync(first, 0, 0, NOW).meter;
    assert_ne!(a, restarted);
    assert!(!sync(first, a, 999, NOW).blocked);
    assert!(!sync(first, restarted, 5, NOW).blocked);
    assert!(sync(second, b, 35, NOW).blocked);
    assert_eq!(
        world.with(|c| summary(c, &owner.id, NOW).unwrap().bytes_used),
        100
    );
    assert!(!world.grant(&owner, first, &phone.id, None).unwrap().relay);
    assert!(!world.admit(RelayTier::Data, &key));
    assert!(world.admit(RelayTier::Signal, &key));

    let later = NOW + 32 * 86400;
    world.with(|c| crate::quota::prune(c, later).unwrap());
    assert!(!sync(first, restarted, 15, later).blocked);
    assert_eq!(
        world.with(|c| summary(c, &owner.id, later).unwrap().bytes_used),
        10
    );
    assert_eq!(configure_limits(None).bytes_used, 0);
    assert_eq!(sync(first, restarted, 999, later), RelayQuota::default());
    world.with(|c| {
        let count: usize = c
            .query_row("SELECT COUNT(*) FROM relay_meters", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    });
}

#[test]
fn relay_quota_deduplicates_renewals_and_frees_expired_authorizations() {
    use crate::quota::{configure, report, reserve, summary};
    use palveni_connect_proto::api::RelayUsage;

    let world = World::new();
    let owner = world.user("owner");
    let (_, home) = world.node(&owner, 30);
    let (_, phone) = world.client(&owner, 31);
    let (_, tv) = world.client(&owner, 32);
    world.with(|c| {
        let id = &owner.id;
        let node = &home.device_id;
        configure(c, id, None, Some(Some(1)), NOW).unwrap();
        assert!(report(c, node, id, None, NOW).unwrap().blocked);
        assert!(!reserve(c, id, node, &phone.id, NOW, NOW + 10).unwrap());
        let usage = RelayUsage {
            meter: 1,
            bytes: 1000,
        };
        let quota = report(c, node, id, Some(&usage), NOW).unwrap();
        assert!(!quota.blocked);
        assert_eq!(quota.meter, 0);
        assert!(reserve(c, id, node, &phone.id, NOW, NOW + 10).unwrap());
        assert!(reserve(c, id, node, &phone.id, NOW + 5, NOW + 15).unwrap());
        assert!(!reserve(c, id, node, &tv.id, NOW + 11, NOW + 21).unwrap());
        assert!(reserve(c, id, node, &tv.id, NOW + 15, NOW + 25).unwrap());
        let view = summary(c, id, NOW + 16).unwrap();
        assert_eq!(view.concurrent_used, 1);
        assert_eq!(view.bytes_used, 0);
        assert_eq!(summary(c, id, NOW + 25).unwrap().concurrent_used, 0);
        crate::quota::prune(c, NOW + 25).unwrap();
        let saved: usize = c
            .query_row("SELECT COUNT(*) FROM relay_leases", [], |r| r.get(0))
            .unwrap();
        assert_eq!(saved, 0);
        assert!(report(c, node, id, None, NOW + 26).unwrap().blocked);
        assert!(!reserve(c, id, node, &phone.id, NOW + 27, NOW + 30).unwrap());
    });
}
