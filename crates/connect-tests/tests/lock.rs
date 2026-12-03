//! The node lock without the command line: locked from the enrollment
//! configuration, or by the owner's app over the tunnel, then changed only
//! with a signature by a current lock key.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::fmt::Debug;

use common::*;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{EndpointAddr, EndpointId};
use palveni_connect_client::lock::{
    FIRST_LOCK_WINDOW_SECS, certify_device, generate_lock_key, sign_lock_change,
};
use palveni_connect_client::{ClientError, ConnectorOptions};
use palveni_connect_node::NodeOptions;
use palveni_connect_node::lock::LockState;
use palveni_connect_proto::api::{GrantRequest, NodeDial, ShareRequest};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{self, ClientFrame, NodeFrame, RefusalCode};
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope, verify_grant};

fn refused(result: Result<impl Debug, ClientError>) -> RefusalCode {
    match result {
        Err(ClientError::Refused { code, .. }) => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A certificate from `lock` for `device`, every service, no expiry.
fn certificate(lock: &SecretIdentity, device: &SecretIdentity) -> String {
    certify_device(
        lock,
        device.public(),
        "test device",
        ServiceScope::all(),
        Vec::new(),
        unix_now(),
        None,
    )
    .unwrap()
}

fn options(first_lock: bool, lock_keys: Vec<EndpointKey>) -> NodeOptions {
    NodeOptions {
        initial_lock_keys: lock_keys,
        // As for a node that just enrolled with the code it showed.
        first_lock_until: first_lock.then(|| unix_now() + FIRST_LOCK_WINDOW_SECS),
        ..fast_node_options()
    }
}

/// A tunnel opened by hand; the node keeps it while its control stream lives.
struct RawTunnel {
    connection: Connection,
    answer: NodeFrame,
    _control: (SendStream, RecvStream),
}

/// Dials a node by hand with `grant` and `certificates`.
async fn raw_tunnel(
    endpoint: &iroh::Endpoint,
    node: &NodeDial,
    grant: &str,
    certificates: Vec<String>,
) -> RawTunnel {
    let id = EndpointId::from_bytes(node.endpoint_id.as_bytes()).unwrap();
    let mut addr = EndpointAddr::new(id);
    if let Some(url) = node.relay_url.as_deref() {
        addr = addr.with_relay_url(url.parse().unwrap());
    }
    let connection = within("dial", endpoint.connect(addr, wire::ALPN))
        .await
        .unwrap();
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    let hello = ClientFrame::Hello {
        grant: grant.to_owned(),
        version: "test".to_owned(),
        certificates,
    };
    wire::write_frame(&mut send, &hello).await.unwrap();
    let answer = within("hello", wire::read_frame(&mut recv)).await.unwrap();
    RawTunnel {
        connection,
        answer,
        _control: (send, recv),
    }
}

async fn raw_lock_request(connection: &Connection, request: &ClientFrame) -> NodeFrame {
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    wire::write_frame(&mut send, request).await.unwrap();
    within("lock answer", wire::read_frame(&mut recv))
        .await
        .unwrap()
}

fn refusal(frame: &NodeFrame) -> Option<RefusalCode> {
    match frame {
        NodeFrame::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_locked_at_enrollment_refuses_devices_without_a_certificate() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    // The app made the lock key and showed a setup command with its public
    // half next to the enrollment key (PALVENI_NODE_LOCK_KEYS).
    let lock_key = generate_lock_key().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let lock_file = dir.path().join("lock.json");
    let options = NodeOptions {
        lock_file: Some(lock_file.clone()),
        ..options(true, vec![lock_key.public()])
    };
    let home = home_node_with(&world, &alice, vec![echo_service().await], options).await;
    assert!(home.node.status().locked, "locked from birth");

    let phone = device(&alice, ConnectorOptions::default()).await;
    assert_eq!(
        refused(phone.connector.open(&home.id, None).await),
        RefusalCode::NotCertified
    );
    phone
        .connector
        .set_certificates(vec![certificate(&lock_key, &phone.identity)]);
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"locked").await, b"locked");

    // The app reads the lock through the tunnel; the first-lock window does
    // not apply to a node locked from birth.
    let lock = within("lock state", phone.connector.node_lock(&home.id))
        .await
        .unwrap();
    assert_eq!(lock.keys, [lock_key.public()]);
    assert_eq!(lock.first_lock_until, None);
    // The node keeps its lock in its data directory.
    let stored = LockState::load(&lock_file).unwrap().unwrap();
    assert_eq!(stored.keys, [lock_key.public()]);
    assert_eq!(stored.generation, lock.generation);
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_sets_the_first_lock_over_the_tunnel() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let home = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        options(true, Vec::new()),
    )
    .await;
    let phone = device(&alice, ConnectorOptions::default()).await;
    let before = within("lock state", phone.connector.node_lock(&home.id))
        .await
        .unwrap();
    assert!(!before.is_locked());
    assert!(
        before
            .first_lock_until
            .is_some_and(|until| until > unix_now())
    );

    // The app makes a lock key, certifies its own device, then locks.
    let lock_key = generate_lock_key().unwrap();
    phone
        .connector
        .set_certificates(vec![certificate(&lock_key, &phone.identity)]);
    let locked = within(
        "first lock",
        phone.connector.lock_node(&home.id, vec![lock_key.public()]),
    )
    .await
    .unwrap();
    assert_eq!(locked.keys, [lock_key.public()]);
    assert_eq!(locked.first_lock_until, None);
    assert_eq!(locked.generation, before.generation + 1);
    home.wait_for("node locked", |status| status.locked).await;

    // The owner's certified phone still gets in; another device does not.
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"mine").await, b"mine");
    let tablet = device(&alice, ConnectorOptions::default()).await;
    assert_eq!(
        refused(tablet.connector.open(&home.id, None).await),
        RefusalCode::NotCertified
    );
    // Only one first lock: setting it again is refused, even for the owner.
    let other = generate_lock_key().unwrap();
    assert_eq!(
        refused(
            phone
                .connector
                .lock_node(&home.id, vec![other.public()])
                .await
        ),
        RefusalCode::AlreadyLocked
    );
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_lock_is_refused_late_or_from_anyone_but_the_owner() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let lock_key = generate_lock_key().unwrap();
    let phone = device(&alice, ConnectorOptions::default()).await;

    // Enrolled with a code more than 30 minutes ago.
    let late = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        NodeOptions {
            first_lock_until: Some(unix_now() - 1),
            ..fast_node_options()
        },
    )
    .await;
    assert_eq!(
        within("late lock", phone.connector.node_lock(&late.id))
            .await
            .unwrap()
            .first_lock_until,
        None
    );
    assert_eq!(
        refused(
            phone
                .connector
                .lock_node(&late.id, vec![lock_key.public()])
                .await
        ),
        RefusalCode::FirstLockClosed
    );
    // Enrolled with a key: no first lock over the tunnel at all.
    let keyed = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        options(false, Vec::new()),
    )
    .await;
    assert_eq!(
        refused(
            phone
                .connector
                .lock_node(&keyed.id, vec![lock_key.public()])
                .await
        ),
        RefusalCode::FirstLockClosed
    );

    // Within the window, someone the node is shared with cannot lock it.
    let fresh = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        options(true, Vec::new()),
    )
    .await;
    alice
        .share(
            &fresh.id,
            &ShareRequest {
                username: "bob".into(),
                services: ServiceScope::all(),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    let bob_phone = device(&bob, ConnectorOptions::default()).await;
    let mallory_key = generate_lock_key().unwrap();
    assert_eq!(
        refused(
            bob_phone
                .connector
                .lock_node(&fresh.id, vec![mallory_key.public()])
                .await
        ),
        RefusalCode::NotOwner
    );
    // That did not use up the owner's first lock.
    phone
        .connector
        .set_certificates(vec![certificate(&lock_key, &phone.identity)]);
    let locked = within(
        "owner locks",
        phone
            .connector
            .lock_node(&fresh.id, vec![lock_key.public()]),
    )
    .await
    .unwrap();
    assert!(locked.is_locked());
    for home in [late, keyed, fresh] {
        home.node.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changing_the_lock_needs_a_signature_by_a_current_lock_key() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let (old_key, new_key) = (generate_lock_key().unwrap(), generate_lock_key().unwrap());
    let home = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        options(false, vec![old_key.public()]),
    )
    .await;
    // The phone holds certificates from both keys; the tablet only the old.
    let phone = device(&alice, ConnectorOptions::default()).await;
    phone.connector.set_certificates(vec![
        certificate(&old_key, &phone.identity),
        certificate(&new_key, &phone.identity),
    ]);
    let tablet = device(&alice, ConnectorOptions::default()).await;
    tablet
        .connector
        .set_certificates(vec![certificate(&old_key, &tablet.identity)]);
    let tablet_tunnel = within("tablet", tablet.connector.open(&home.id, None))
        .await
        .unwrap();
    let before = within("lock state", phone.connector.node_lock(&home.id))
        .await
        .unwrap();

    // An unsigned rotation is refused.
    assert_eq!(
        refused(
            phone
                .connector
                .lock_node(&home.id, vec![new_key.public()])
                .await
        ),
        RefusalCode::AlreadyLocked
    );
    // So is one signed by a key the node does not trust.
    assert_eq!(
        refused(
            phone
                .connector
                .change_node_lock(&home.id, &new_key, vec![new_key.public()])
                .await
        ),
        RefusalCode::BadLockChange
    );
    // Signed by the current key, it rotates the lock.
    let changed = within(
        "rotate",
        phone
            .connector
            .change_node_lock(&home.id, &old_key, vec![new_key.public()]),
    )
    .await
    .unwrap();
    assert_eq!(changed.keys, [new_key.public()]);
    assert_eq!(changed.generation, before.generation + 1);
    // The tablet, certified by the old key only, is out.
    let reason = within("tablet closed", tablet_tunnel.closed()).await;
    assert!(reason.contains("lock changed"), "{reason}");
    assert_eq!(
        refused(tablet.connector.open(&home.id, None).await),
        RefusalCode::NotCertified
    );
    // The same signed request cannot be played again.
    let replay = sign_lock_change(
        &old_key,
        home.key,
        before.generation,
        vec![old_key.public()],
        unix_now(),
    )
    .unwrap();
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    assert_eq!(
        refused(
            tunnel
                .lock_request(ClientFrame::ChangeLock { change: replay })
                .await
        ),
        RefusalCode::BadLockChange
    );
    // Removing keys is a new set too; an empty set (unlocking) is not
    // something a signature can do.
    assert!(
        sign_lock_change(
            &new_key,
            home.key,
            changed.generation,
            Vec::new(),
            unix_now()
        )
        .is_err()
    );
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"rotated").await, b"rotated");
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forged_owner_grant_cannot_change_an_existing_lock() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let mallory = world.user("mallory", false).await;
    let lock_key = generate_lock_key().unwrap();
    // Locked from birth, and (as if just enrolled with a code) inside the
    // first-lock window: neither makes the lock changeable by the server.
    let home = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        options(true, vec![lock_key.public()]),
    )
    .await;
    alice
        .share(
            &home.id,
            &ShareRequest {
                username: "bob".into(),
                services: ServiceScope::all(),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    // Alice certified Bob's device for her locked node.
    let bob_phone = device(&bob, ConnectorOptions::default()).await;
    let bob_certificate = certificate(&lock_key, &bob_phone.identity);
    let reply = bob
        .grant(
            &home.id,
            &GrantRequest {
                device_id: bob_phone.id.clone(),
                services: None,
            },
        )
        .await
        .unwrap();
    let genuine = verify_grant(&reply.grant, &world.server.server_key()).unwrap();
    assert!(!genuine.is_owner, "a share is not ownership");

    // Whoever controls the control server signs grants that say "owner".
    let server_key =
        SecretIdentity::load(&world.dir.path().join("server").join("server.key")).unwrap();
    let mut owner_claims = genuine.clone();
    owner_claims.is_owner = true;
    owner_claims.user.clone_from(&owner_claims.owner);
    let forged = owner_claims.sign(&server_key).unwrap();
    let attacker_key = generate_lock_key().unwrap();

    // For their own device: the lock keeps it out before any request.
    let mallory_phone = device(&mallory, ConnectorOptions::default()).await;
    let mut mallory_claims = owner_claims.clone();
    mallory_claims.client = mallory_phone.identity.public();
    mallory_claims.client_device.clone_from(&mallory_phone.id);
    let refused = raw_tunnel(
        &mallory_phone.connector.endpoint().await.unwrap(),
        &reply.node,
        &mallory_claims.sign(&server_key).unwrap(),
        Vec::new(),
    )
    .await;
    assert_eq!(refusal(&refused.answer), Some(RefusalCode::NotCertified));

    // For a device the owner did certify: it gets in, and still cannot
    // touch the lock.
    let admitted = raw_tunnel(
        &bob_phone.connector.endpoint().await.unwrap(),
        &reply.node,
        &forged,
        vec![bob_certificate],
    )
    .await;
    assert!(
        matches!(admitted.answer, NodeFrame::Welcome { .. }),
        "{:?}",
        admitted.answer
    );
    let connection = &admitted.connection;
    let set = ClientFrame::SetLock {
        keys: vec![attacker_key.public()],
    };
    assert_eq!(
        refusal(&raw_lock_request(connection, &set).await),
        Some(RefusalCode::AlreadyLocked)
    );
    let status = raw_lock_request(connection, &ClientFrame::LockStatus).await;
    let NodeFrame::LockState { generation, .. } = status else {
        panic!("{status:?}");
    };
    let unsigned = sign_lock_change(
        &attacker_key,
        home.key,
        generation,
        vec![attacker_key.public()],
        unix_now(),
    )
    .unwrap();
    assert_eq!(
        refusal(&raw_lock_request(connection, &ClientFrame::ChangeLock { change: unsigned }).await),
        Some(RefusalCode::BadLockChange)
    );
    let after = raw_lock_request(connection, &ClientFrame::LockStatus).await;
    assert_eq!(
        after,
        NodeFrame::LockState {
            keys: vec![lock_key.public()],
            generation,
            first_lock_until: None,
        }
    );
    assert!(home.node.status().locked);
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_local_reset_is_the_way_back_in() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let lost_key = generate_lock_key().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let lock_file = dir.path().join("lock.json");
    let home = home_node_with(
        &world,
        &alice,
        vec![echo_service().await],
        NodeOptions {
            lock_file: Some(lock_file.clone()),
            ..options(false, vec![lost_key.public()])
        },
    )
    .await;
    let phone = device(&alice, ConnectorOptions::default()).await;
    assert_eq!(
        refused(phone.connector.open(&home.id, None).await),
        RefusalCode::NotCertified
    );
    // The owner lost the lock key. On the node itself, `palveni-node lock
    // reset` rewrites the lock file; the running node picks it up.
    let mut state = LockState::load(&lock_file).unwrap().unwrap();
    state.reset(unix_now());
    state.save(&lock_file).unwrap();
    home.wait_for("node unlocked", |status| !status.locked)
        .await;
    // The owner's app can lock it again with a new key.
    let new_key = generate_lock_key().unwrap();
    phone
        .connector
        .set_certificates(vec![certificate(&new_key, &phone.identity)]);
    let locked = within(
        "lock again",
        phone.connector.lock_node(&home.id, vec![new_key.public()]),
    )
    .await
    .unwrap();
    assert_eq!(locked.keys, [new_key.public()]);
    assert_eq!(
        LockState::load(&lock_file).unwrap().unwrap().keys,
        [new_key.public()]
    );
    home.node.shutdown().await;
}
