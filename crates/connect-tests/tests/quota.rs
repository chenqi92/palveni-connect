//! Real relay traffic from a guest and two nodes with a single budget.

#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::*;
use palveni_connect_client::{ConnectorOptions, PathKind};
use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::api::{
    AdminUserPatch, EdgeInvite, GrantRequest, SettingsPatch, ShareRequest,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_server::config::{EdgeConfig, RelaysConfig};
use palveni_connect_server::edge::EdgeServer;
use palveni_connect_server::quota;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guest_payload_uses_one_budget_across_nodes_and_an_edge() {
    let world = World::start(RelaysConfig::default()).await;
    let owner = world.user("owner", true).await;
    let guest = world.user("guest", false).await;
    let owner_id = owner.me().await.unwrap().id;
    let invite = owner
        .admin_invite_edge(&EdgeInvite {
            name: "east".into(),
            region: None,
        })
        .await
        .unwrap();
    let edge = EdgeServer::start_with(
        EdgeConfig {
            data_dir: world.dir.path().join("edge"),
            control_url: world.url(),
            relay: RelaysConfig {
                signal: Some(fixed_relay()),
                data: Some(fixed_relay()),
                ..RelaysConfig::default()
            },
        },
        Some(invite.join_token),
        Duration::from_millis(200),
    )
    .await
    .unwrap();
    owner
        .admin_update_settings(&SettingsPatch {
            data_relay_enabled: Some(true),
            ..SettingsPatch::default()
        })
        .await
        .unwrap();
    owner
        .admin_update_user(
            &owner_id,
            &AdminUserPatch {
                data_relay_allowed: Some(true),
                ..AdminUserPatch::default()
            },
        )
        .await
        .unwrap();

    let configure = |limit| {
        world
            .server
            .store()
            .call_blocking(|c| {
                quota::configure(c, &owner_id, Some(Some(limit)), Some(Some(1)), unix_now())
            })
            .unwrap()
    };
    let usage = || {
        world
            .server
            .store()
            .call_blocking(|c| quota::summary(c, &owner_id, unix_now()))
            .unwrap()
    };
    configure(1_000_000);
    let first = home_node(&world, &owner, vec![echo_service().await]).await;
    let second = home_node(&world, &owner, vec![echo_service().await]).await;
    let share = owner
        .share(
            &first.id,
            &ShareRequest {
                username: "guest".into(),
                services: ServiceScope::only(["echo"]),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    let visitor = device(
        &guest,
        ConnectorOptions {
            relay_only: true,
            ..ConnectorOptions::default()
        },
    )
    .await;
    let phone = device(&owner, ConnectorOptions::default()).await;
    let guest_tunnel = within("guest's relay", visitor.connector.open(&first.id, None))
        .await
        .unwrap();
    assert!(guest_tunnel.relay_allowed());
    let request = GrantRequest {
        device_id: phone.id.clone(),
        services: None,
    };
    assert!(!owner.grant(&second.id, &request).await.unwrap().relay);
    assert_eq!(usage().concurrent_used, 1);
    let (mut send, mut recv) = guest_tunnel.open_stream("echo").await.unwrap();
    let data = vec![5; 32_768];
    send.write_all(&data).await.unwrap();
    send.finish().unwrap();
    assert_eq!(
        within("echo", recv.read_to_end(data.len() + 1))
            .await
            .unwrap(),
        data
    );
    assert_eq!(guest_tunnel.path().kind, PathKind::Relay);
    let total = data.len() as u64 * 2;
    within("node reports the relayed upload and download", async {
        while usage().bytes_used < total {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(usage().bytes_used, total);
    owner.unshare(&share.id).await.unwrap();
    visitor.connector.close().await;
    assert!(owner.grant(&second.id, &request).await.unwrap().relay);
    configure(total);
    let signal = edge.directory().signal[0].url.clone();
    for home in [&first, &second] {
        home.wait_for("both nodes switch to signal", |status| {
            status.home_relay.as_ref() == Some(&signal)
        })
        .await;
    }
    let direct = within(
        "direct access after exhaustion",
        phone.connector.open(&second.id, None),
    )
    .await
    .unwrap();
    assert!(!direct.relay_allowed());
    let (mut send, mut recv) = direct.open_stream("echo").await.unwrap();
    send.write_all(b"direct").await.unwrap();
    send.finish().unwrap();
    assert_eq!(
        within("echo", recv.read_to_end(10)).await.unwrap(),
        b"direct"
    );
    assert_eq!(direct.path().kind, PathKind::Direct);
    phone.connector.close().await;
    first.node.shutdown().await;
    second.node.shutdown().await;
    assert_eq!(usage().bytes_used, total);
    edge.shutdown().await;
    world.server.shutdown().await;
}
