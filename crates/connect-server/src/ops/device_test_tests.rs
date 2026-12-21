use super::tests::{NOW, World, provider, ticket_claims};
use super::{family, identities};
use crate::config::IdentityProvider;
use crate::store::{AuditActor, products, sessions, users};
use palveni_connect_proto::api::{
    DataRelayMode, GrantRequest, RelayTier, SettingsPatch, ShareRequest,
};
use palveni_connect_proto::family::{ClaimRequest, InviteKind, InviteRequest};
use palveni_connect_proto::ticket::{TicketClaims, TicketRules, verify_ticket};
use palveni_connect_proto::{SecretIdentity, ServiceScope, verify_grant};
use rusqlite::Connection;

const ACTOR: AuditActor<'static> = AuditActor::Service("operator");

fn ticket(app: &str, jti: &str) -> TicketClaims {
    let subject = format!("device-test:{app}:0123456789abcdef0123456789abcdef");
    let mut claims = ticket_claims(&subject, jti, None);
    claims.aud.push_str(":device-test");
    claims.app = Some(app.to_owned());
    claims.plan = Some("device-test".into());
    claims.tier = Some(0);
    claims
}

fn set(c: &mut Connection, claims: &TicketClaims, end: Option<u64>) -> crate::error::Result<()> {
    products::set(
        c,
        ACTOR,
        "primuse-ai",
        &claims.sub,
        claims.app.as_deref().unwrap(),
        &products::Access {
            enabled: end.is_some(),
            expires_at: end,
        },
        NOW,
    )
}

fn provision(c: &mut Connection, issuer: &IdentityProvider, claims: &TicketClaims) -> users::User {
    let (user, created) = identities::provision(c, ACTOR, issuer, &claims.sub, NOW).unwrap();
    assert!(created);
    assert!(user.device_test);
    assert_eq!(user.data_relay_mode, DataRelayMode::Off);
    user
}

#[test]
fn signed_test_tickets_require_a_separate_audience_and_explicit_per_app_access() {
    let w = World::new();
    let (issuer, key) = provider(true, true);
    let old_rules = TicketRules {
        key: &issuer.public_key,
        issuer: issuer.issuer(),
        audience: &issuer.audience,
        max_lifetime_secs: 900,
    };
    for app in ["primuse", "viozi", "lineby"] {
        let claims = ticket(app, app);
        let signed = claims.sign(&key, None).unwrap();
        assert!(verify_ticket(&signed, &old_rules, NOW).is_err());
        let verified = identities::verify(&issuer, &signed, NOW).unwrap();
        assert_eq!(claims, verified);
        let wrong_key = SecretIdentity::from_secret_bytes(&[5; 32]);
        assert!(identities::verify(&issuer, &claims.sign(&wrong_key, None).unwrap(), NOW).is_err());
        w.with(|c| {
            assert!(identities::exchange(c, &issuer, &verified, NOW).is_err());
            assert!(
                crate::store::identities::user_for(c, &issuer.id, &claims.sub)
                    .unwrap()
                    .is_none()
            );
            let user = provision(c, &issuer, &claims);
            let pending = ticket(app, &format!("{app}-pending"));
            assert!(identities::exchange(c, &issuer, &pending, NOW).is_err());
            let enabled = |c: &mut Connection, product: &str, expires_at| {
                products::set(
                    c,
                    ACTOR,
                    &issuer.id,
                    &claims.sub,
                    product,
                    &products::Access {
                        enabled: true,
                        expires_at,
                    },
                    NOW,
                )
            };
            assert!(enabled(c, app, None).is_err());
            assert!(enabled(c, app, Some(NOW)).is_err());
            assert!(enabled(c, app, Some(NOW + 30 * 86400 + 1)).is_err());
            assert!(enabled(c, "other", Some(NOW + 60)).is_err());
            set(c, &claims, Some(NOW + 90)).unwrap();
            assert!(identities::exchange(c, &issuer, &pending, NOW).is_err());
            let active = ticket(app, &format!("{app}-active"));
            let session = identities::exchange(c, &issuer, &active, NOW).unwrap();
            assert_eq!(session.user.id, user.id);
            assert_eq!(session.expires_at, NOW + 90);
            assert!(identities::exchange(c, &issuer, &active, NOW).is_err());
            assert!(
                sessions::user_for(c, &session.token, NOW + 89)
                    .unwrap()
                    .is_some()
            );
            set(c, &claims, Some(NOW + 300)).unwrap();
            assert!(
                sessions::user_for(c, &session.token, NOW + 90)
                    .unwrap()
                    .is_none()
            );
        });
    }
}

#[test]
fn mismatched_claims_and_both_directions_of_account_linking_are_denied() {
    let w = World::new();
    let (issuer, _) = provider(true, true);
    let ordinary = w.user("ordinary");
    let claims = ticket("primuse", "test");
    w.with(|c| {
        let test = provision(c, &issuer, &claims);
        set(c, &claims, Some(NOW + 90)).unwrap();
        for altered in [
            TicketClaims {
                aud: issuer.audience.clone(),
                ..claims.clone()
            },
            TicketClaims {
                app: Some("viozi".into()),
                ..claims.clone()
            },
            TicketClaims {
                sub: "ordinary".into(),
                ..claims.clone()
            },
            TicketClaims {
                tier: Some(10),
                ..claims.clone()
            },
            TicketClaims {
                plan: None,
                ..claims.clone()
            },
            TicketClaims {
                relay: Some(true),
                ..claims.clone()
            },
            ticket_claims(&claims.sub, "normal", None),
        ] {
            assert!(identities::exchange(c, &issuer, &altered, NOW).is_err());
        }
        for bad in [
            "device-test:primuse:123",
            "device-test:lineby:ABCDEF0123456789abcdef0123456789",
            "device-test:other:0123456789abcdef0123456789abcdef",
        ] {
            assert!(identities::provision(c, ACTOR, &issuer, bad, NOW).is_err());
        }
        assert!(
            identities::link(
                c,
                &ordinary,
                &issuer,
                &ticket("lineby", "not-provisioned"),
                NOW
            )
            .is_err()
        );
        assert!(
            identities::link(
                c,
                &test,
                &issuer,
                &ticket_claims("other", "real", Some(true)),
                NOW
            )
            .is_err()
        );
        assert!(super::create_enroll_key(c, &test, NOW).is_err());
        assert!(users::set_password_hash(c, &test.id, "unused").is_err());
        for change in [
            users::Changes {
                is_admin: Some(true),
                ..Default::default()
            },
            users::Changes {
                data_relay_mode: Some(DataRelayMode::On),
                ..Default::default()
            },
        ] {
            assert!(users::update(c, &test.id, &change).is_err());
        }
        let web = InviteRequest {
            kind: InviteKind::Web,
            node_id: None,
            services: vec![],
            access_until: None,
        };
        assert!(family::create(c, &test, AuditActor::Account(Some(&test.id)), &web, NOW).is_err());
        let site = family::Site {
            provider: issuer.id.clone(),
            subject: claims.sub.clone(),
            actor: "site".into(),
        };
        assert!(site.get(c, NOW).is_err());
        assert!(site.owner(c, &test.id).is_err());
    });
}

#[test]
fn invited_install_can_sign_back_in_but_never_borrow_the_owners_relay() {
    let w = World::new();
    w.settings(SettingsPatch {
        data_relay_enabled: Some(true),
        data_relay_open_to_all: Some(true),
        registration: None,
    });
    let owner = w.user("owner");
    let (_, node) = w.node(&owner, 31);
    let (issuer, _) = provider(false, true);
    let first = ticket("viozi", "first");
    let (guest, session) = w.with(|c| {
        let guest = provision(c, &issuer, &first);
        set(c, &first, Some(NOW + 120)).unwrap();
        (
            guest,
            identities::exchange(c, &issuer, &first, NOW).unwrap(),
        )
    });
    assert!(!session.user.data_relay);
    let (key, phone) = w.client(&guest, 32);
    let back = w.with(|c| {
        products::bind_device(c, &session.token, &phone.id).unwrap();
        let direct = ShareRequest {
            username: guest.username.clone(),
            services: ServiceScope::all(),
            expires_at: None,
        };
        assert!(super::share_node(c, &owner, &node.device_id, &direct, NOW).is_err());
        let invitation = family::create(
            c,
            &owner,
            ACTOR,
            &InviteRequest {
                kind: InviteKind::Member,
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
                code: invitation.code,
                device_id: phone.id.clone(),
            },
            NOW,
        )
        .unwrap();
        family::approve_member(c, &owner, &claim.id, None, ACTOR, NOW).unwrap();
        sessions::delete(c, &session.token).unwrap();
        identities::exchange(c, &issuer, &ticket("viozi", "back"), NOW + 1).unwrap()
    });
    assert!(w.admit(RelayTier::Signal, &key));
    assert!(!w.admit(RelayTier::Data, &key));
    assert_eq!(w.client(&guest, 32).1.id, phone.id);
    w.with(|c| {
        products::bind_device(c, &back.token, &phone.id).unwrap();
        let grant = super::issue_session_grant(
            c,
            &w.server,
            &w.relays,
            &guest,
            &node.device_id,
            &GrantRequest {
                device_id: phone.id,
                services: None,
            },
            (NOW + 1, &back.token),
        )
        .unwrap();
        let claims = verify_grant(&grant.grant, &w.server.public()).unwrap();
        assert!(!claims.is_owner && !claims.relay && !grant.relay);
        assert_eq!(claims.services, ServiceScope::only(["echo".to_owned()]));
        assert_eq!(grant.expires_at, NOW + 120);
        set(c, &first, None).unwrap();
        assert!(
            sessions::user_for(c, &back.token, NOW + 2)
                .unwrap()
                .is_none()
        );
        assert!(identities::exchange(c, &issuer, &ticket("viozi", "disabled"), NOW + 2).is_err());
    });
    assert!(!w.admit(RelayTier::Signal, &key));
    w.with(|c| {
        set(c, &first, Some(NOW + 300)).unwrap();
        assert!(
            sessions::user_for(c, &back.token, NOW + 3)
                .unwrap()
                .is_none()
        );
    });
}
