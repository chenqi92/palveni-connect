//! Device-specific access through the website or a locked node.
#![allow(clippy::unwrap_used)]
mod common;

use common::*;
use palveni_connect_client::{
    ClientError, ConnectorOptions,
    lock::{certify_device, generate_lock_key},
};
use palveni_connect_node::NodeOptions;
use palveni_connect_proto::{
    ServiceScope,
    family::{Approval, ClaimRequest, InviteKind, InviteRequest, NodeInvitation},
    time::unix_now,
};

fn management(world: &World, owner: &str) -> palveni_connect_server::ops::family::Site {
    world
        .server
        .store()
        .call_blocking(|c| {
            palveni_connect_server::store::family::bind(c, owner, "palveni", "test-owner")
        })
        .unwrap();
    palveni_connect_server::ops::family::Site {
        provider: "palveni".into(),
        subject: "test-owner".into(),
        actor: "test-website".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn family_locked_node_needs_owner_approval_and_limited_device_certificate() {
    let world = World::start(both_relays()).await;
    let owner = world.user("owner", false).await;
    let guest = world.user("guest", false).await;
    let key = generate_lock_key().unwrap();
    let home = home_node_with(
        &world,
        &owner,
        vec![echo_service().await, bulk_service(1000).await],
        NodeOptions {
            initial_lock_keys: vec![key.public()],
            ..fast_node_options()
        },
    )
    .await;
    let phone = device(&guest, ConnectorOptions::default()).await;
    let expires = unix_now() + 3600;
    let invite = owner
        .invite(&InviteRequest {
            kind: InviteKind::App,
            node_id: Some(home.id.clone()),
            services: vec!["echo".into()],
            access_until: Some(expires),
        })
        .await
        .unwrap();
    let request = ClaimRequest {
        code: invite.code.to_lowercase().replace('-', ""),
        device_id: phone.id.clone(),
    };
    let (a, b) = tokio::join!(guest.claim_invite(&request), guest.claim_invite(&request));
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(a.or(b).unwrap().id, invite.id);
    let pending_claims = guest.family(Some(&phone.id)).await.unwrap().claims;
    assert_eq!(pending_claims.len(), 1);
    assert_eq!(pending_claims[0].id, invite.id);
    assert_eq!(pending_claims[0].share_id, None);
    assert!(guest.nodes().await.unwrap().is_empty());
    let pending = owner.family(None).await.unwrap().invites;
    assert_eq!(pending[0].device_key, Some(phone.identity.public()));
    assert!(
        guest
            .approve_invite(&invite.id, &Approval { certificate: None })
            .await
            .is_err()
    );
    let cert = |scope| {
        certify_device(
            &key,
            phone.identity.public(),
            "guest",
            scope,
            vec![home.key],
            unix_now(),
            Some(expires),
        )
        .unwrap()
    };
    let owner_id = owner.me().await.unwrap().id;
    let site = management(&world, &owner_id);
    assert!(
        world
            .server
            .store()
            .call_blocking(|c| site.approve(c, &owner_id, &invite.id, unix_now()))
            .is_err()
    );
    let endpoint = format!("{}/v1/node/family/invites", world.url());
    let http = reqwest::Client::new();
    let pending = http
        .get(&endpoint)
        .bearer_auth(&home.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Vec<NodeInvitation>>()
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].device_key, phone.identity.public());
    assert_eq!(pending[0].services, ["echo"]);
    assert_eq!(pending[0].id, invite.id);
    let submit = async |certificate: String| {
        http.post(format!("{endpoint}/{}/approve", invite.id))
            .bearer_auth(&home.token)
            .json(&Approval {
                certificate: Some(certificate),
            })
            .send()
            .await
            .unwrap()
            .status()
    };
    assert!(submit(cert(ServiceScope::all())).await.is_client_error());
    let other_key = generate_lock_key().unwrap();
    let wrong = certify_device(
        &other_key,
        phone.identity.public(),
        "guest",
        ServiceScope::only(["echo"]),
        vec![home.key],
        unix_now(),
        Some(expires),
    )
    .unwrap();
    assert!(submit(wrong).await.is_client_error());
    let good = cert(ServiceScope::only(["echo"]));
    assert!(
        owner
            .approve_invite(
                &invite.id,
                &Approval {
                    certificate: Some(good.clone())
                }
            )
            .await
            .is_err()
    );
    assert_eq!(submit(good.clone()).await, reqwest::StatusCode::NO_CONTENT);
    assert_eq!(submit(good).await, reqwest::StatusCode::NOT_FOUND);
    let nodes = guest.nodes().await.unwrap();
    assert_eq!(nodes[0].services.len(), 1);
    assert_eq!(nodes[0].services[0].id, "echo");
    let grants = guest.family(Some(&phone.id)).await.unwrap();
    assert_eq!(grants.received.len(), 1);
    assert_eq!(grants.claims.len(), 1);
    assert_eq!(grants.claims[0].id, invite.id);
    assert_eq!(
        grants.claims[0].share_id.as_ref(),
        Some(&grants.received[0].id)
    );
    assert_eq!(grants.certificates.len(), 1);
    assert!(guest.family(None).await.unwrap().certificates.is_empty());
    assert!(matches!(
        owner.family(Some(&phone.id)).await,
        Err(ClientError::NotFound)
    ));
    phone.connector.set_certificates(grants.certificates);
    let tunnel = within("paired app", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"family").await, b"family");
    assert!(tunnel.open_stream("bulk").await.is_err());
    guest.unshare(&grants.received[0].id).await.unwrap();
    within("withdrawal", tunnel.closed()).await;
    assert!(
        guest
            .family(Some(&phone.id))
            .await
            .unwrap()
            .claims
            .is_empty()
    );
    assert!(
        guest
            .family(Some(&phone.id))
            .await
            .unwrap()
            .certificates
            .is_empty()
    );
    assert!(guest.nodes().await.unwrap().is_empty());
    phone.connector.close().await;
    home.node.shutdown().await;
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn app_code_requires_verified_owner_then_revokes_only_the_approved_device() {
    use palveni_connect_proto::SecretIdentity;
    use serde_json::{Value, json};

    let world = World::start(both_relays()).await;
    let owner = world.user("owner", false).await;
    let recipient = world.user("recipient", false).await;
    let home = home_node(
        &world,
        &owner,
        vec![echo_service().await, bulk_service(1000).await],
    )
    .await;
    let origin = device(&owner, ConnectorOptions::default()).await;
    let receiving = device(&recipient, ConnectorOptions::default()).await;
    let presence = SecretIdentity::generate().unwrap();
    let http = reqwest::Client::new();
    let path = format!("{}/v1/family/access", world.url());
    let owner_token = owner.session_token().unwrap();
    let recipient_token = recipient.session_token().unwrap();
    let post = async |token: &str, body: Value| {
        http.post(&path)
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    };
    let read = async |token: &str| {
        http.get(&path)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let mine = read(&owner_token).await;
    assert_eq!(mine["nodes"][0]["locked"], false);
    let code = post(
        &owner_token,
        json!({"op":"guest","nodeId":home.id,
        "presenceKey":presence.public(),"days":1,"services":["echo"]}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    let claim = json!({"op":"claim","code":code["code"]});
    let (left, right) = tokio::join!(
        post(&recipient_token, claim.clone()),
        post(&recipient_token, claim)
    );
    assert_ne!(left.status().is_success(), right.status().is_success());
    assert!(recipient.nodes().await.unwrap().is_empty());
    let request = &read(&owner_token).await["outgoing"][0];
    let check = &read(&recipient_token).await["incoming"][0];
    assert_eq!(check["comparison"], request["comparison"]);
    assert_eq!(request["id"], code["id"]);
    let message = format!(
        "palveni-connect/access/v1|SH|{}|{}|{}|{}",
        code["id"].as_str().unwrap(),
        receiving.identity.public(),
        check["comparison"].as_str().unwrap(),
        request["challenge"].as_str().unwrap()
    );
    let sign = |key: &SecretIdentity| {
        key.sign(message.as_bytes())
            .iter()
            .fold(String::new(), |mut s, b| {
                use std::fmt::Write;
                write!(&mut s, "{b:02x}").unwrap();
                s
            })
    };
    let confirm = json!({"op":"confirm","id":request["id"],"signature":sign(&origin.identity),
        "presenceSignature":sign(&presence)});
    assert!(
        !post(&recipient_token, confirm.clone())
            .await
            .status()
            .is_success()
    );
    post(&owner_token, confirm)
        .await
        .error_for_status()
        .unwrap();
    let nodes = recipient.nodes().await.unwrap();
    assert_eq!(nodes[0].services.len(), 1);
    assert_eq!(nodes[0].services[0].id, "echo");
    let tunnel = within("app grant", receiving.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"access").await, b"access");
    assert!(tunnel.open_stream("bulk").await.is_err());
    let grant = &read(&owner_token).await["grants"][0];
    post(&owner_token, json!({"op":"revoke","id":grant["id"]}))
        .await
        .error_for_status()
        .unwrap();
    within("app access revoked", tunnel.closed()).await;
    assert!(recipient.nodes().await.unwrap().is_empty());
    origin.connector.close().await;
    receiving.connector.close().await;
    home.node.shutdown().await;
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn family_approval_is_device_specific_even_without_a_node_lock() {
    let world = World::start(both_relays()).await;
    let owner = world.user("owner", false).await;
    let member = world.user("member", false).await;
    let home = home_node(
        &world,
        &owner,
        vec![echo_service().await, bulk_service(1000).await],
    )
    .await;
    let phone = device(&member, ConnectorOptions::default()).await;
    let tablet = device(&member, ConnectorOptions::default()).await;
    let owner_id = owner.me().await.unwrap().id;
    let site = management(&world, &owner_id);
    let approve = async |id: &str, service: &str, until: Option<u64>| {
        let invite = owner
            .invite(&InviteRequest {
                kind: InviteKind::Member,
                node_id: Some(home.id.clone()),
                services: vec![service.to_owned()],
                access_until: until,
            })
            .await
            .unwrap();
        member
            .claim_invite(&ClaimRequest {
                code: invite.code,
                device_id: id.to_owned(),
            })
            .await
            .unwrap();
        world
            .server
            .store()
            .call_blocking(|c| site.approve(c, &owner_id, &invite.id, unix_now()))
            .unwrap();
    };
    let grant = async |id: &str| {
        member
            .grant(
                &home.id,
                &palveni_connect_proto::api::GrantRequest {
                    device_id: id.to_owned(),
                    services: None,
                },
            )
            .await
    };
    approve(&phone.id, "echo", None).await;
    grant(&phone.id).await.unwrap();
    assert!(grant(&tablet.id).await.is_err());
    member.remove_device(&phone.id).await.unwrap();
    assert!(grant(&tablet.id).await.is_err());
    assert!(
        member
            .family(Some(&tablet.id))
            .await
            .unwrap()
            .received
            .is_empty()
    );
    approve(&tablet.id, "echo", None).await;
    grant(&tablet.id).await.unwrap();
    let other_app = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    other_app.login("member", PASSWORD).await.unwrap();
    let third = device(&other_app, ConnectorOptions::default()).await;
    assert!(other_app.nodes().await.unwrap().is_empty());
    let until = unix_now() + 90;
    approve(&third.id, "bulk", Some(until)).await;
    let claims = |reply: palveni_connect_proto::api::GrantReply| {
        palveni_connect_proto::grant::verify_grant(&reply.grant, &world.server.server_key())
            .unwrap()
    };
    let music = claims(grant(&tablet.id).await.unwrap());
    let video = claims(grant(&third.id).await.unwrap());
    assert_eq!(music.services, ServiceScope::only(["echo"]));
    assert_eq!(video.services, ServiceScope::only(["bulk"]));
    assert!(music.exp > until);
    assert_eq!(video.exp, until);
    let songs = member.nodes().await.unwrap();
    let movies = other_app.nodes().await.unwrap();
    assert_eq!(songs[0].services.len(), 1);
    assert_eq!(songs[0].services[0].id, "echo");
    assert_eq!(movies[0].services.len(), 1);
    assert_eq!(movies[0].services[0].id, "bulk");
    assert_eq!(
        member.family(Some(&third.id)).await.unwrap().received[0].services,
        video.services
    );
    assert_eq!(owner.family(None).await.unwrap().shares.len(), 1);
    phone.connector.close().await;
    tablet.connector.close().await;
    third.connector.close().await;
    home.node.shutdown().await;
    world.server.shutdown().await;
}
