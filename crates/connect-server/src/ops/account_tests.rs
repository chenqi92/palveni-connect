//! Deleting an account at its own request.

use palveni_connect_proto::api::{AdminUserPatch, EnrollStart, ShareRequest};
use palveni_connect_proto::family::{InviteKind, InviteRequest};
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_proto::{SecretIdentity, ServiceScope};
use rusqlite::Connection;

use super::tests::{NOW, World, provider, ticket_claims};
use super::*;
use crate::ops::identities;
use crate::policy::RelayTier;
use crate::store::{
    Store, family as invitations, identities as identity_store, recent_audit, users,
};

/// The tables, columns and row counts that name `user_id` in an account
/// column (`users.id`, `user_id`, `grantee_user_id`…). Read from the schema,
/// so a table added later is checked too. The audit log is left out: its
/// records keep account ids until they age out.
fn rows_naming(c: &Connection, user_id: &str) -> Vec<(String, String, i64)> {
    let names = |sql: &str| -> Vec<String> {
        c.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let mut found = Vec::new();
    let tables = names(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != 'audit' ORDER BY name",
    );
    for table in tables {
        for column in names(&format!("SELECT name FROM pragma_table_info('{table}')")) {
            let names_account = column == "user_id"
                || column.ends_with("_user_id")
                || (table == "users" && column == "id");
            if !names_account {
                continue;
            }
            let count: i64 = c
                .query_row(
                    &format!("SELECT COUNT(*) FROM \"{table}\" WHERE \"{column}\" = ?1"),
                    [user_id],
                    |row| row.get(0),
                )
                .unwrap();
            if count > 0 {
                found.push((table.clone(), column, count));
            }
        }
    }
    found
}

fn share_all(username: &str) -> ShareRequest {
    ShareRequest {
        username: username.into(),
        services: ServiceScope::all(),
        expires_at: None,
    }
}

fn make_admin(world: &World, user: &User) -> User {
    world.with(|c| {
        let changes = users::Changes {
            is_admin: Some(true),
            ..Default::default()
        };
        users::update(c, &user.id, &changes).unwrap()
    })
}

#[test]
fn deleting_a_node_owner_with_a_pending_site_invite_needs_no_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connect.sqlite3");
    let world = World {
        store: Store::open(&path).unwrap(),
        ..World::new()
    };
    let owner = world.user("owner");
    let (_, node) = world.node(&owner, 10);
    let session = world.with(|c| {
        let (token, _) = sessions::create(c, &owner.id, NOW).unwrap();
        let invite = InviteRequest {
            kind: InviteKind::Web,
            node_id: None,
            services: vec![],
            access_until: None,
        };
        let actor = AuditActor::Account(Some(&owner.id));
        family::create(c, &owner, actor, &invite, NOW).unwrap();
        assert_eq!(invitations::pending(c, &owner.id, NOW).unwrap().len(), 1);
        // A writable system temp directory on the test host would mask a spill.
        let temp_store: i64 = c.query_row("PRAGMA temp_store", [], |r| r.get(0)).unwrap();
        assert_eq!(temp_store, 2, "statement journals must stay in memory");
        delete_account(c, &owner, NOW).unwrap();
        token
    });
    drop(world);

    Store::open(&path)
        .unwrap()
        .call_blocking(|c| {
            assert!(users::by_id(c, &owner.id)?.is_none());
            assert!(sessions::user_for(c, &session, NOW)?.is_none());
            assert!(node_for_token(c, &node.token)?.is_none());
            assert!(invitations::pending(c, &owner.id, NOW)?.is_empty());
            let entry = recent_audit(c, 1)?.remove(0);
            assert_eq!(entry.action, "user.delete");
            assert_eq!(entry.user_id.as_deref(), Some(owner.id.as_str()));
            Ok(())
        })
        .unwrap();
}

#[test]
fn deleting_an_account_removes_what_it_owns_and_nothing_else() {
    let world = World::new();
    let alice = world.user("alice");
    let bob = world.user("bob");
    let carol = world.user("carol");
    let (alice_phone_key, alice_phone) = world.client(&alice, 10);
    let (alice_node_key, alice_node) = world.node(&alice, 30);
    let (bob_phone_key, bob_phone) = world.client(&bob, 20);
    let (_, bob_node) = world.node(&bob, 40);
    let (_, carol_phone) = world.client(&carol, 50);

    // Alice has a row in every table that names accounts: sessions, an
    // unused enrollment key and challenge, a node approved by code that has
    // not picked up its credentials yet, an identity link, and shares both
    // ways. Bob also shares his node with Carol.
    let (provider, _) = provider(true, false);
    let code_node = SecretIdentity::from_secret_bytes(&[60; 32]);
    let (alice_session, bob_session, started) = world.with(|c| {
        let (alice_session, _) = sessions::create(c, &alice.id, NOW).unwrap();
        let (bob_session, _) = sessions::create(c, &bob.id, NOW).unwrap();
        create_enroll_key(c, &alice, NOW).unwrap();
        challenges::issue(c, ProofPurpose::RegisterDevice, Some(&alice.id), NOW).unwrap();
        let (challenge, _) = challenges::issue(c, ProofPurpose::EnrollNode, None, NOW).unwrap();
        let request = EnrollStart {
            endpoint_id: code_node.public(),
            name: "attic".into(),
            platform: None,
            signature: sign_proof(&code_node, ProofPurpose::EnrollNode, &challenge),
            challenge,
        };
        let started = enroll_start(c, &request, "network", NOW).unwrap();
        enroll_approve(c, &alice, &started.user_code, "elsewhere", NOW).unwrap();
        identities::link(
            c,
            &alice,
            &provider,
            &ticket_claims("acct-a", "a1", None),
            NOW,
        )
        .unwrap();
        share_node(c, &alice, &alice_node.device_id, &share_all("bob"), NOW).unwrap();
        share_node(c, &bob, &bob_node.device_id, &share_all("alice"), NOW).unwrap();
        share_node(c, &bob, &bob_node.device_id, &share_all("carol"), NOW).unwrap();
        (alice_session, bob_session, started)
    });
    let tables: Vec<String> = world
        .with(|c| rows_naming(c, &alice.id))
        .into_iter()
        .map(|(table, _, _)| table)
        .collect();
    assert_eq!(
        tables,
        [
            "challenges",
            "devices",
            "enroll_keys",
            "enrollments",
            "external_identities",
            "sessions",
            "shares",
            "users"
        ]
    );
    // Alice's phone holds a grant for Bob's node.
    world
        .grant(&alice, &bob_node.device_id, &alice_phone.id, None)
        .unwrap();
    let bob_cursor = world.sync_revocations(&bob_node.token, 0).revocation_cursor;

    world.with(|c| delete_account(c, &alice, NOW).unwrap());

    world.with(|c| {
        let left = rows_naming(c, &alice.id);
        assert!(left.is_empty(), "{left:?}");
        assert!(users::by_id(c, &alice.id).unwrap().is_none());
        // The shares of her node went with it; Bob's share with Carol stays.
        let shares: i64 = c
            .query_row("SELECT COUNT(*) FROM shares", [], |row| row.get(0))
            .unwrap();
        assert_eq!(shares, 1);
        // Her session, her node's token and the pending code enrollment are gone.
        assert!(
            sessions::user_for(c, &alice_session, NOW)
                .unwrap()
                .is_none()
        );
        assert!(node_for_token(c, &alice_node.token).unwrap().is_none());
        assert!(matches!(
            enroll_poll(
                c,
                &world.server,
                &started.enroll_id,
                &started.poll_secret,
                NOW
            ),
            Err(Error::NotFound)
        ));
        // One audit record, naming the account by id only.
        let entry = recent_audit(c, 1).unwrap().remove(0);
        assert_eq!(entry.action, "user.delete");
        assert_eq!(entry.user_id.as_deref(), Some(alice.id.as_str()));
        assert_eq!(entry.detail.as_deref(), Some(alice.id.as_str()));
    });

    // Bob's node drops Alice's phone at its next sync, and only it.
    let revoked: Vec<_> = world
        .sync_revocations(&bob_node.token, bob_cursor)
        .revocations
        .iter()
        .map(|r| r.client)
        .collect();
    assert_eq!(revoked, [alice_phone_key.public()]);
    // A request still carrying Alice's account record gets nowhere.
    assert!(matches!(
        world.grant(&alice, &bob_node.device_id, &alice_phone.id, None),
        Err(Error::NotFound)
    ));
    // Relays no longer admit her phone or her node.
    assert!(!world.admit(RelayTier::Signal, &alice_phone_key));
    assert!(!world.admit(RelayTier::Signal, &alice_node_key));
    assert!(!world.admit(RelayTier::Signal, &code_node));

    // Bob and Carol keep their accounts, devices, sessions and shares.
    assert!(world.admit(RelayTier::Signal, &bob_phone_key));
    world.with(|c| {
        assert!(sessions::user_for(c, &bob_session, NOW).unwrap().is_some());
        assert!(node_for_token(c, &bob_node.token).unwrap().is_some());
        assert_eq!(list_devices(c, &bob).unwrap().len(), 2);
        let nodes = list_nodes(c, &bob, NOW).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].id, bob_node.device_id);
        let shares = list_shares(c, &bob, &bob_node.device_id).unwrap();
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0].grantee_name, "carol");
    });
    assert!(matches!(
        world.grant(&bob, &alice_node.device_id, &bob_phone.id, None),
        Err(Error::NotFound)
    ));
    world
        .grant(&bob, &bob_node.device_id, &bob_phone.id, None)
        .unwrap();
    world
        .grant(&carol, &bob_node.device_id, &carol_phone.id, None)
        .unwrap();
}

#[test]
fn a_deleted_identity_signs_up_afresh() {
    let world = World::new();
    let (with_signup, _) = provider(true, false);
    let exchange = |provider: &crate::config::IdentityProvider, jti: &str| {
        world.store.call_blocking(|c| {
            identities::exchange(c, provider, &ticket_claims("acct-1", jti, None), NOW)
        })
    };
    let first = exchange(&with_signup, "t1").unwrap();
    let user = world.with(|c| users::by_id(c, &first.user.id).unwrap().unwrap());
    world.client(&user, 10);
    world.node(&user, 30);
    world.with(|c| delete_account(c, &user, NOW).unwrap());
    assert!(
        world
            .with(|c| sessions::user_for(c, &first.token, NOW).unwrap())
            .is_none()
    );

    // The same identity gets a new account with nothing in it, under the
    // same name, which is derived from the identity and free again.
    let second = exchange(&with_signup, "t2").unwrap();
    assert_ne!(second.user.id, first.user.id);
    assert_eq!(second.user.username, first.user.username);
    let fresh = world.with(|c| users::by_id(c, &second.user.id).unwrap().unwrap());
    world.with(|c| {
        assert!(list_devices(c, &fresh).unwrap().is_empty());
        assert!(list_nodes(c, &fresh, NOW).unwrap().is_empty());
        let links = identity_store::list_for_user(c, &fresh.id).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].subject, "acct-1");
    });

    // Where the provider does not allow sign-up, a deleted identity stays out.
    world.with(|c| delete_account(c, &fresh, NOW).unwrap());
    let (no_signup, _) = provider(false, false);
    assert!(matches!(
        exchange(&no_signup, "t3"),
        Err(Error::Forbidden(_))
    ));
}

#[test]
fn the_last_administrator_cannot_delete_their_account() {
    let world = World::new();
    let root = make_admin(&world, &world.user("root"));
    world.client(&root, 10);
    assert!(matches!(
        world.with(|c| delete_account(c, &root, NOW)),
        Err(Error::Conflict(_))
    ));
    // Refused before anything changed.
    world.with(|c| {
        assert!(users::by_id(c, &root.id).unwrap().is_some());
        assert_eq!(list_devices(c, &root).unwrap().len(), 1);
    });

    // With another administrator either may go, but not both.
    let second = make_admin(&world, &world.user("second"));
    world.with(|c| delete_account(c, &root, NOW).unwrap());
    assert!(matches!(
        world.with(|c| delete_account(c, &second, NOW)),
        Err(Error::Conflict(_))
    ));
    // A disabled administrator does not count as the one that remains.
    let third = make_admin(&world, &world.user("third"));
    world.with(|c| {
        let patch = AdminUserPatch {
            disabled: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&second.id), &third.id, &patch, NOW).unwrap();
    });
    assert!(matches!(
        world.with(|c| delete_account(c, &second, NOW)),
        Err(Error::Conflict(_))
    ));
}

#[test]
fn a_disabled_account_cannot_delete_itself() {
    let world = World::new();
    let root = make_admin(&world, &world.user("root"));
    let alice = world.user("alice");
    world.with(|c| {
        let patch = AdminUserPatch {
            disabled: Some(true),
            ..Default::default()
        };
        patch_user(c, Some(&root.id), &alice.id, &patch, NOW).unwrap();
    });
    // Its sessions ended when it was disabled; a request that got past that
    // check with the old record is turned away too.
    assert!(matches!(
        world.with(|c| delete_account(c, &alice, NOW)),
        Err(Error::Unauthorized)
    ));
    assert!(
        world
            .with(|c| users::by_id(c, &alice.id).unwrap())
            .is_some()
    );
}
