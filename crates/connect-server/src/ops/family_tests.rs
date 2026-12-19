use super::tests::{NOW, World, provider, ticket_claims};
use super::{family, identities, issue_session_grant};
use crate::error::Error;
use crate::store::{AuditActor, devices, products, users};
use palveni_connect_proto::api::GrantRequest;
use palveni_connect_proto::family::{ClaimRequest, DeviceClaim, InviteKind, InviteRequest};

#[test]
fn device_receipts_follow_only_the_claim_that_created_the_active_grant() {
    let w = World::new();
    let owner = w.user("owner");
    let guest = w.user("guest");
    let actor = AuditActor::Account(Some(&owner.id));
    let (_, node) = w.node(&owner, 71);
    let (_, phone) = w.client(&guest, 72);
    let (_, tablet) = w.client(&guest, 73);
    let make = InviteRequest {
        kind: InviteKind::Member,
        node_id: Some(node.device_id),
        services: vec!["echo".into()],
        access_until: Some(NOW + 120),
    };
    w.with(|c| {
        let request = |c: &mut rusqlite::Connection| {
            let invitation = family::create(c, &owner, actor, &make, NOW).unwrap();
            family::claim(
                c,
                &guest,
                &ClaimRequest {
                    code: invitation.code,
                    device_id: phone.id.clone(),
                },
                NOW,
            )
            .unwrap()
            .id
        };
        let receipts = |c: &rusqlite::Connection, t| {
            family::get(c, &guest, Some(&phone.id), t).unwrap().claims
        };
        let first = request(c);
        assert_eq!(
            receipts(c, NOW),
            [DeviceClaim {
                id: first.clone(),
                share_id: None
            }]
        );
        assert!(family::get(c, &guest, None, NOW).unwrap().claims.is_empty());
        assert!(
            family::get(c, &guest, Some(&tablet.id), NOW)
                .unwrap()
                .claims
                .is_empty()
        );
        family::approve_member(c, &owner, &first, None, AuditActor::Service("site"), NOW).unwrap();
        let share = family::get(c, &guest, Some(&phone.id), NOW)
            .unwrap()
            .received[0]
            .id
            .clone();
        let active = DeviceClaim {
            id: first,
            share_id: Some(share.clone()),
        };
        let cancelled = request(c);
        assert_eq!(receipts(c, NOW).len(), 2);
        family::cancel(c, &owner, actor, &cancelled, NOW).unwrap();
        assert_eq!(receipts(c, NOW), [active]);
        let renewal = request(c);
        family::approve_member(
            c,
            &owner,
            &renewal,
            None,
            AuditActor::Service("site"),
            NOW + 1,
        )
        .unwrap();
        assert_eq!(
            receipts(c, NOW + 2),
            [DeviceClaim {
                id: renewal,
                share_id: Some(share.clone())
            }]
        );
        let pending = request(c);
        assert!(receipts(c, NOW + 120).is_empty());
        super::remove_share(c, &guest, &share, NOW + 3).unwrap();
        let remaining = receipts(c, NOW + 4);
        assert_eq!(
            remaining,
            [DeviceClaim {
                id: pending,
                share_id: None
            }]
        );
    });
}

#[test]
fn expired_cancelled_and_stale_invitations_never_grant_new_services() {
    let w = World::new();
    let owner = w.user("owner");
    let actor = AuditActor::Account(Some(&owner.id));
    let guest = w.user("guest");
    let (_, node) = w.node(&owner, 31);
    let (_, phone) = w.client(&guest, 32);
    let (_, other) = w.client(&owner, 33);
    let mut make = InviteRequest {
        kind: InviteKind::Member,
        node_id: Some(node.device_id.clone()),
        services: vec![],
        access_until: None,
    };
    w.with(|c| {
        for invalid in [
            vec![],
            vec!["*".into()],
            vec!["unknown".into()],
            vec!["echo".into(), "echo".into()],
        ] {
            make.services = invalid;
            assert!(family::create(c, &owner, actor, &make, NOW).is_err());
        }
        make.services = vec!["echo".into()];
        assert!(
            family::create(c, &guest, AuditActor::Account(Some(&guest.id)), &make, NOW).is_err()
        );
        let invite = family::create(c, &owner, actor, &make, NOW).unwrap();
        assert_eq!(invite.expires_at, NOW + 86400);
        let mut request = ClaimRequest {
            code: invite.code,
            device_id: other.id,
        };
        assert!(matches!(
            family::claim(c, &guest, &request, NOW),
            Err(Error::NotFound)
        ));
        request.device_id = phone.id.clone();
        assert!(family::claim(c, &guest, &request, invite.expires_at).is_err());
        family::cancel(c, &owner, actor, &invite.id, NOW).unwrap();
        assert!(family::claim(c, &guest, &request, NOW).is_err());
        make.access_until = Some(NOW + 60);
        let fresh = family::create(c, &owner, actor, &make, NOW).unwrap();
        request.code = fresh.code;
        family::claim(c, &guest, &request, NOW).unwrap();
        assert!(
            family::approve_member(
                c,
                &owner,
                &fresh.id,
                None,
                AuditActor::Service("site"),
                NOW + 60
            )
            .is_err()
        );
        devices::record_sync(c, &node.device_id, None, None, &[], NOW + 2).unwrap();
        assert!(
            family::approve_member(
                c,
                &owner,
                &fresh.id,
                None,
                AuditActor::Service("site"),
                NOW + 3
            )
            .is_err()
        );
        assert!(
            family::get(c, &guest, None, NOW + 4)
                .unwrap()
                .received
                .is_empty()
        );
        super::prune(c, NOW + 65).unwrap();
        assert!(
            family::get(c, &owner, None, NOW + 66)
                .unwrap()
                .invites
                .is_empty()
        );
    });
}

#[test]
fn scoped_products_are_checked_for_each_renewal_including_guests_and_legacy_sessions() {
    let w = World::new();
    let owner = w.user("owner");
    let (_, node) = w.node(&owner, 51);
    let (issuer, _) = provider(true, false);
    let sign_in = |app: &str, jti: &str| {
        let mut ticket = ticket_claims("member", jti, None);
        ticket.app = Some(app.into());
        w.with(|c| identities::exchange(c, &issuer, &ticket, NOW).unwrap())
    };
    let music = sign_in("primuse", "one");
    let film = sign_in("viozi", "two");
    assert_eq!(music.user.id, film.user.id);
    let guest = w.with(|c| users::by_id(c, &music.user.id).unwrap().unwrap());
    let (_, phone) = w.client(&guest, 52);
    let (_, tv) = w.client(&guest, 53);
    let actor = AuditActor::Service("entitlements");
    w.with(|c| {
        let legacy = super::open_session(c, &guest, NOW).unwrap();
        products::bind_device(c, &music.token, &phone.id).unwrap();
        products::bind_device(c, &film.token, &tv.id).unwrap();
        let invite = family::create(
            c,
            &owner,
            AuditActor::Account(Some(&owner.id)),
            &InviteRequest {
                kind: InviteKind::App,
                node_id: Some(node.device_id.clone()),
                services: vec!["echo".into()],
                access_until: None,
            },
            NOW,
        )
        .unwrap();
        let claim = family::claim(
            c,
            &guest,
            &ClaimRequest {
                code: invite.code,
                device_id: phone.id.clone(),
            },
            NOW,
        )
        .unwrap();
        assert_eq!(
            family::get(c, &owner, None, NOW).unwrap().invites[0]
                .app
                .as_deref(),
            Some("primuse")
        );
        family::approve_member(c, &owner, &claim.id, None, AuditActor::Service("site"), NOW)
            .unwrap();
        let until = NOW + 120;
        products::set(
            c,
            actor,
            &issuer.id,
            "member",
            "primuse",
            &products::Access {
                enabled: true,
                expires_at: Some(until),
            },
            NOW,
        )
        .unwrap();
        let auth = |c: &rusqlite::Connection, token: &str, id: &str, t: u64| {
            products::authorize(c, &guest.id, token, id, t)
        };
        assert!(auth(c, &music.token, &tv.id, NOW).is_err());
        assert!(products::allows_relay(c, &guest.id, &phone.id, NOW).unwrap());
        assert!(!products::allows_relay(c, &guest.id, &tv.id, NOW).unwrap());
        assert!(auth(c, &film.token, &tv.id, NOW).is_err());
        assert!(auth(c, &legacy.token, &phone.id, NOW).is_err());
        assert!(auth(c, &music.token, &phone.id, until).is_err());
        let grant = issue_session_grant(
            c,
            &w.server,
            &w.relays,
            &guest,
            &node.device_id,
            &GrantRequest {
                device_id: phone.id.clone(),
                services: None,
            },
            (NOW, &music.token),
        )
        .unwrap();
        assert_eq!(grant.expires_at, until);
        let cursor = crate::store::revocations::since(c, &node.device_id, 0)
            .unwrap()
            .1;
        products::set(
            c,
            actor,
            &issuer.id,
            "member",
            "primuse",
            &products::Access {
                enabled: false,
                expires_at: None,
            },
            NOW + 15,
        )
        .unwrap();
        assert!(auth(c, &music.token, &phone.id, NOW + 16).is_err());
        assert!(!products::allows_relay(c, &guest.id, &phone.id, NOW + 16).unwrap());
        let (closed, _, _) = crate::store::revocations::since(c, &node.device_id, cursor).unwrap();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].client, phone.endpoint_id);
        crate::store::identities::unlink_subject(c, &issuer.id, "member").unwrap();
        assert!(
            crate::store::sessions::user_for(c, &music.token, NOW + 20)
                .unwrap()
                .is_none()
        );
        assert!(auth(c, &legacy.token, &phone.id, NOW + 20).is_err());
    });
}
