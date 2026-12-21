use super::family::access::{Action, act, state};
use super::tests::{NOW, World, provider, ticket_claims};
use super::*;
use crate::store::{family as db, products};
use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::cert::DeviceCertificate;
use palveni_connect_proto::family::{Approval, InviteKind, InviteRequest};
use serde_json::{Value, json};

fn session(c: &Connection, user: &User, device: &str) -> String {
    let (token, _) = sessions::create(c, &user.id, NOW).unwrap();
    sessions::remember_device(c, &token, device).unwrap();
    token
}
fn view(c: &Connection, user: &User, token: &str) -> Value {
    serde_json::to_value(state(c, user, token, NOW).unwrap()).unwrap()
}

fn confirmation(r: &Value, secret: &SecretIdentity, second: &SecretIdentity) -> Action {
    let purpose = if r["personal"] == true { "ME" } else { "SH" };
    let input = format!(
        "palveni-connect/access/v1|{purpose}|{}|{}|{}|{}",
        r["id"].as_str().unwrap(),
        r["deviceKey"].as_str().unwrap(),
        r["comparison"].as_str().unwrap(),
        r["challenge"].as_str().unwrap()
    );
    serde_json::from_value(
        json!({"op":"confirm","id":r["id"],"signature":hex::encode(secret.sign(input.as_bytes())),
        "presenceSignature":hex::encode(second.sign(input.as_bytes()))}),
    )
    .unwrap()
}

#[test]
fn personal_handoff_requires_issuing_device_and_second_factor_without_merging_accounts() {
    let w = World::new();
    let owner = w.user("owner");
    let guest = w.user("other_app");
    let (secret, phone) = w.client(&owner, 21);
    let (_, mac) = w.client(&owner, 22);
    let (_, tablet) = w.client(&guest, 23);
    let (_, other) = w.client(&guest, 24);
    let (_, a) = w.node(&owner, 25);
    let (_, b) = w.node(&owner, 26);
    let second = SecretIdentity::generate().unwrap();
    w.with(|c| {
        let token = session(c, &owner, &phone.id);
        let alt = session(c, &owner, &mac.id);
        let target = session(c, &guest, &tablet.id);
        let make = || Action::Personal {
            presence_key: second.public(),
        };
        assert!(act(c, &owner, &token, make(), NOW).is_err());
        for node in [&a, &b] {
            db::record_lock(c, &node.device_id, &[]).unwrap()
        }
        let own_code = act(c, &owner, &token, make(), NOW).unwrap().code.unwrap();
        let own_claim = || Action::Claim {
            code: own_code.clone(),
        };
        assert!(
            act(c, &owner, &alt, own_claim(), NOW)
                .unwrap()
                .already_owner
        );
        assert!(act(c, &guest, &target, own_claim(), NOW).is_err());
        assert!(
            view(c, &owner, &token)["outgoing"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(db::claims(c, &mac.id, NOW).unwrap().is_empty());
        let invite = act(c, &owner, &token, make(), NOW).unwrap();
        let code = invite.code.unwrap();
        assert!(code.starts_with("ME-"));
        assert_eq!(invite.expires_at, Some(NOW + 300));
        let claim = || Action::Claim { code: code.clone() };
        assert!(
            act(
                c,
                &guest,
                &target,
                Action::Claim {
                    code: code.replace("ME-", "SH-")
                },
                NOW
            )
            .is_err()
        );
        assert_eq!(act(c, &guest, &target, claim(), NOW).unwrap().id, invite.id);
        assert!(act(c, &guest, &target, claim(), NOW).is_err());
        assert!(list_nodes(c, &guest, NOW).unwrap().is_empty());
        let r = &view(c, &owner, &token)["outgoing"][0];
        assert_eq!(
            r["comparison"],
            view(c, &guest, &target)["incoming"][0]["comparison"]
        );
        assert_eq!(r["targets"].as_array().unwrap().len(), 2);
        assert!(
            view(c, &owner, &alt)["outgoing"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let approve = || confirmation(r, &secret, &second);
        assert!(act(c, &owner, &alt, approve(), NOW).is_err());
        assert!(act(c, &owner, &token, confirmation(r, &secret, &secret), NOW).is_err());
        assert!(act(c, &owner, &token, confirmation(r, &second, &second), NOW).is_err());
        assert!(act(c, &owner, &token, approve(), NOW + 300).is_err());
        db::record_lock(c, &b.device_id, &[secret.public()]).unwrap();
        assert!(act(c, &owner, &token, approve(), NOW).is_err());
        assert!(list_nodes(c, &guest, NOW).unwrap().is_empty());
        db::record_lock(c, &b.device_id, &[]).unwrap();
        act(c, &owner, &token, approve(), NOW).unwrap();
        assert!(act(c, &owner, &token, approve(), NOW).is_err());
        let nodes = list_nodes_for_device(c, &guest, Some(&tablet.id), NOW).unwrap();
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().all(|n| n.shared && n.services.len() == 2));
        assert!(
            list_nodes_for_device(c, &guest, Some(&other.id), NOW)
                .unwrap()
                .is_empty()
        );
        assert!(
            view(c, &guest, &target)["nodes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(act(c, &guest, &target, make(), NOW).is_err());
        assert_eq!(
            sessions::user_for(c, &target, NOW).unwrap().unwrap().id,
            guest.id
        );
    });
}

#[test]
fn passwordless_apps_can_cancel_a_claim_and_keep_their_own_identity_and_entitlements() {
    let w = World::new();
    let (issuer, _) = provider(true, true);
    let login = |app: &str, jti: &str, relay| {
        let mut ticket = ticket_claims(app, jti, Some(relay));
        ticket.app = Some(app.to_owned());
        w.with(|c| {
            let session = identities::exchange(c, &issuer, &ticket, NOW).unwrap();
            let user = users::by_id(c, &session.user.id).unwrap().unwrap();
            assert_eq!(user.password_hash, identities::NO_PASSWORD);
            (user, session.token)
        })
    };
    let (owner, token) = login("primuse", "owner1", true);
    let (guest, target) = login("viozi", "receiver1", false);
    let (key, phone) = w.client(&owner, 71);
    let (_, tablet) = w.client(&guest, 72);
    let (_, node) = w.node(&owner, 73);
    let second = SecretIdentity::generate().unwrap();
    w.with(|c| {
        for (session, device) in [(&token, &phone), (&target, &tablet)] {
            sessions::remember_device(c, session, &device.id).unwrap();
            products::bind_device(c, session, &device.id).unwrap();
        }
        db::record_lock(c, &node.device_id, &[]).unwrap();
        let request = |c: &mut Connection| {
            let make = Action::Personal {
                presence_key: second.public(),
            };
            let code = act(c, &owner, &token, make, NOW).unwrap().code.unwrap();
            act(c, &guest, &target, Action::Claim { code }, NOW)
                .unwrap()
                .id
        };
        let id = request(c);
        let first = &view(c, &owner, &token)["outgoing"][0];
        assert_eq!(first["app"], "viozi");
        assert_eq!(first["account"], guest.username);
        act(c, &owner, &token, Action::Cancel { id }, NOW).unwrap();
        assert!(
            view(c, &guest, &target)["incoming"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        request(c);
        assert!(act(c, &owner, &token, confirmation(first, &key, &second), NOW).is_err());
        assert!(list_nodes(c, &guest, NOW).unwrap().is_empty());
        let next = &view(c, &owner, &token)["outgoing"][0];
        let approve = || confirmation(next, &key, &second);
        let enable_guest = |c: &mut Connection, enabled| {
            products::set(
                c,
                AuditActor::Service("site"),
                &issuer.id,
                "viozi",
                "viozi",
                &products::Access {
                    enabled,
                    expires_at: None,
                },
                NOW,
            )
            .unwrap();
        };
        enable_guest(c, false);
        assert!(act(c, &owner, &token, approve(), NOW).is_err());
        enable_guest(c, true);
        act(c, &owner, &token, approve(), NOW).unwrap();
        assert_eq!(
            list_nodes_for_device(c, &guest, Some(&tablet.id), NOW)
                .unwrap()
                .len(),
            1
        );
        assert!(!db::linked(c, &owner.id).unwrap());
        assert!(!db::linked(c, &guest.id).unwrap());
    });
    let (again, _) = login("viozi", "receiver2", false);
    assert_eq!(again.id, guest.id);
    assert_ne!(again.id, owner.id);
    assert!(!again.data_relay_allowed());
    assert!(w.reload(&owner).data_relay_allowed());
}

#[test]
fn sharing_limits_services_and_revokes_one_receipt_at_a_time() {
    let w = World::new();
    let owner = w.user("owner");
    let guest = w.user("guest");
    let (secret, phone) = w.client(&owner, 41);
    let (_, one) = w.client(&guest, 42);
    let (_, two) = w.client(&guest, 43);
    let (_, node) = w.node(&owner, 44);
    let second = SecretIdentity::generate().unwrap();
    w.with(|c| {
        let token = session(c, &owner, &phone.id);
        db::record_lock(c, &node.device_id, &[]).unwrap();
        let make = |services| Action::Guest {
            node_id: node.device_id.clone(),
            services,
            days: 7,
            presence_key: second.public(),
        };
        assert!(act(c, &owner, &token, make(vec![]), NOW).is_err());
        assert!(act(c, &owner, &token, make(vec!["*".into()]), NOW).is_err());
        let mut ids = vec![];
        for d in [&one, &two] {
            let target = session(c, &guest, &d.id);
            let i = act(c, &owner, &token, make(vec!["echo".into()]), NOW).unwrap();
            assert_eq!(i.expires_at, Some(NOW + 86400));
            assert!(i.code.as_ref().unwrap().starts_with("SH-"));
            act(
                c,
                &guest,
                &target,
                Action::Claim {
                    code: i.code.unwrap(),
                },
                NOW,
            )
            .unwrap();
            let r = &view(c, &owner, &token)["outgoing"][0];
            assert_eq!(r["accessUntil"], NOW + 7 * 86400);
            assert_eq!(r["personal"], false);
            act(c, &owner, &token, confirmation(r, &secret, &second), NOW).unwrap();
            ids.push(db::claims(c, &d.id, NOW).unwrap()[0].id.clone());
            let n = list_nodes_for_device(c, &guest, Some(&d.id), NOW).unwrap();
            assert_eq!(n[0].services.len(), 1);
            assert_eq!(n[0].services[0].id, "echo");
        }
        let revoke = || Action::Revoke { id: ids[0].clone() };
        act(c, &owner, &token, revoke(), NOW + 1).unwrap();
        assert!(act(c, &owner, &token, revoke(), NOW + 1).is_err());
        assert!(
            list_nodes_for_device(c, &guest, Some(&one.id), NOW + 1)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list_nodes_for_device(c, &guest, Some(&two.id), NOW + 1)
                .unwrap()
                .len(),
            1
        );
        assert!(
            list_nodes_for_device(c, &guest, Some(&two.id), NOW + 7 * 86400)
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn locked_node_still_requires_its_certificate_after_device_confirmation() {
    let w = World::new();
    let owner = w.user("owner");
    let guest = w.user("guest");
    let (secret, phone) = w.client(&owner, 51);
    let (key, receiver) = w.client(&guest, 52);
    let (nas, node) = w.node(&owner, 53);
    let lock = SecretIdentity::generate().unwrap();
    let second = SecretIdentity::generate().unwrap();
    w.with(|c| {
        db::record_lock(c, &node.device_id, &[lock.public()]).unwrap();
        let token = session(c, &owner, &phone.id);
        let target = session(c, &guest, &receiver.id);
        let make = || Action::Guest {
            node_id: node.device_id.clone(),
            services: vec!["echo".into()],
            days: 0,
            presence_key: second.public(),
        };
        let canceled = act(c, &owner, &token, make(), NOW).unwrap();
        act(c, &owner, &token, Action::Cancel { id: canceled.id }, NOW).unwrap();
        assert!(
            act(
                c,
                &guest,
                &target,
                Action::Claim {
                    code: canceled.code.unwrap()
                },
                NOW
            )
            .is_err()
        );
        let invite = act(c, &owner, &token, make(), NOW).unwrap();
        act(
            c,
            &guest,
            &target,
            Action::Claim {
                code: invite.code.unwrap(),
            },
            NOW,
        )
        .unwrap();
        let r = &view(c, &owner, &token)["outgoing"][0];
        let n = devices::by_id(c, &node.device_id).unwrap().unwrap();
        assert!(family::node_requests(c, &n, NOW).unwrap().is_empty());
        let mut invites = Vec::new();
        for _ in 0..32 {
            let request = InviteRequest {
                kind: InviteKind::Member,
                node_id: Some(node.device_id.clone()),
                services: vec!["echo".into()],
                access_until: None,
            };
            invites.push(db::create(c, &owner.id, &request, NOW).unwrap().id);
        }
        assert!(matches!(
            act(c, &owner, &token, confirmation(r, &secret, &second), NOW),
            Err(Error::RateLimited)
        ));
        db::remove(c, &owner.id, &invites[0]).unwrap();
        act(c, &owner, &token, confirmation(r, &secret, &second), NOW).unwrap();
        assert!(list_nodes(c, &guest, NOW).unwrap().is_empty());
        let id = &family::node_requests(c, &n, NOW).unwrap()[0].id;
        assert!(
            family::approve_member(c, &owner, id, None, AuditActor::Service("site"), NOW).is_err()
        );
        let cert = DeviceCertificate {
            v: 1,
            signer: lock.public(),
            device: key.public(),
            label: "phone".into(),
            services: ServiceScope::only(["echo"]),
            nodes: vec![nas.public()],
            issued_at: NOW,
            expires_at: None,
        }
        .sign(&lock)
        .unwrap();
        family::approve_on_node(
            c,
            &n,
            id,
            &Approval {
                certificate: Some(cert),
            },
            NOW,
        )
        .unwrap();
        assert_eq!(db::certificates(c, &receiver.id, NOW).unwrap().len(), 1);
    });
}
