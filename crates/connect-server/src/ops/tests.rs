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
            addr: DialInfo {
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
                addr: DialInfo {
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
            addr: DialInfo {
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

    // Withdrawing the share revokes Bob's device on that node, and only there.
    let cursor = world.sync_revocations(&node.token, 0).revocation_cursor;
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

#[test]
fn code_flow_binds_the_node_to_the_approving_account_once() {
    let world = World::new();
    let alice = world.user("alice");
    let node_key = SecretIdentity::from_secret_bytes(&[30; 32]);
    let started = world.with(|c| {
        let (challenge, _) = challenges::issue(c, ProofPurpose::EnrollNode, None, NOW).unwrap();
        let request = EnrollStart {
            endpoint_id: node_key.public(),
            name: "nas".into(),
            platform: None,
            signature: sign_proof(&node_key, ProofPurpose::EnrollNode, &challenge),
            challenge,
        };
        enroll_start(c, &request, NOW).unwrap()
    });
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
        let typed = started.user_code.to_lowercase().replace('-', " ");
        let node = enroll_approve(c, &alice, &typed, NOW).unwrap();
        assert_eq!(node.kind, DeviceKind::Node);
        // The code is spent.
        assert!(matches!(
            enroll_approve(c, &alice, &started.user_code, NOW),
            Err(Error::NotFound)
        ));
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
            addr: DialInfo {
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
