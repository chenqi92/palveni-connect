//! Services changed on a running node reach the apps within one sync.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::*;
use palveni_connect_client::{ClientError, ConnectorOptions, ControlApi};
use palveni_connect_node::ServiceConfig;
use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::api::{NodeView, ShareRequest};
use palveni_connect_proto::wire::RefusalCode;

/// The node as `api` sees it once `condition` holds.
async fn node_when(
    api: &ControlApi,
    node_id: &str,
    what: &str,
    condition: impl Fn(&NodeView) -> bool,
) -> NodeView {
    within(what, async {
        loop {
            if let Some(node) = api
                .nodes()
                .await
                .unwrap()
                .into_iter()
                .find(|node| node.id == node_id)
                && condition(&node)
            {
                return node;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
}

fn names(node: &NodeView) -> Vec<(String, String)> {
    node.services
        .iter()
        .map(|service| (service.id.clone(), service.name.clone()))
        .collect()
}

fn named(mut service: ServiceConfig, id: &str, name: &str) -> ServiceConfig {
    service.id = id.to_owned();
    service.name = Some(name.to_owned());
    service
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn services_changed_on_a_running_node_reach_apps_and_shares() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let echo = echo_service().await;
    let home = home_node(&world, &alice, vec![echo.clone()]).await;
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
    let phone = device(&alice, ConnectorOptions::default()).await;
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();

    // A stream that stays open while the services change.
    let (mut send, mut recv) = within("stream", tunnel.open_stream("echo")).await.unwrap();
    send.write_all(b"ping").await.unwrap();
    let mut pong = [0u8; 4];
    within("echo", recv.read_exact(&mut pong)).await.unwrap();

    // A service with a name in Chinese appears, without a restart.
    let music = named(echo_service().await, "subsonic", "家里的音乐");
    home.node
        .set_services(vec![echo.clone(), music.clone()])
        .unwrap();
    let seen = node_when(&alice, &home.id, "the new service", |node| {
        node.services.len() == 2
    })
    .await;
    assert_eq!(
        names(&seen),
        [
            ("echo".to_owned(), "echo".to_owned()),
            ("subsonic".to_owned(), "家里的音乐".to_owned())
        ]
    );
    // Bob's share covers every service, the new one too.
    node_when(&bob, &home.id, "the shared view", |node| {
        node.services
            .iter()
            .any(|service| service.name == "家里的音乐")
    })
    .await;
    let forward = tunnel
        .forward("subsonic", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"music").await, b"music");

    // Renamed: same id, so shares and app bindings keep working.
    let music = named(music, "subsonic", "客厅的音乐");
    home.node
        .set_services(vec![echo.clone(), music.clone()])
        .unwrap();
    node_when(&alice, &home.id, "the new name", |node| {
        names(node).contains(&("subsonic".to_owned(), "客厅的音乐".to_owned()))
    })
    .await;
    assert_eq!(echo_via(forward.local_addr(), b"again").await, b"again");
    // The open stream to echo was untouched by the rename.
    send.write_all(b"ping").await.unwrap();
    within("echo", recv.read_exact(&mut pong)).await.unwrap();

    // Removed: the open stream ends, a new one is refused.
    home.node.set_services(vec![music.clone()]).unwrap();
    let ended = within("the stream ends", recv.read_to_end(1 << 16)).await;
    assert!(
        ended.is_err(),
        "the stream to a removed service must be reset"
    );
    match tunnel.open_stream("echo").await {
        Err(ClientError::Refused { code, .. }) => assert_eq!(code, RefusalCode::UnknownService),
        other => panic!("expected a refusal, got {other:?}"),
    }
    node_when(&alice, &home.id, "echo gone", |node| {
        names(node) == [("subsonic".to_owned(), "客厅的音乐".to_owned())]
    })
    .await;

    // A share that names services sees only those.
    let shares = alice.shares(&home.id).await.unwrap();
    alice.unshare(&shares[0].id).await.unwrap();
    alice
        .share(
            &home.id,
            &ShareRequest {
                username: "bob".into(),
                services: ServiceScope::only(["subsonic"]),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    home.node
        .set_services(vec![music, named(echo, "photos", "照片")])
        .unwrap();
    node_when(&alice, &home.id, "photos for alice", |node| {
        node.services.len() == 2
    })
    .await;
    let bobs = node_when(&bob, &home.id, "bob's view", |_| true).await;
    assert_eq!(
        names(&bobs),
        [("subsonic".to_owned(), "客厅的音乐".to_owned())]
    );

    // A list the control server would refuse never leaves the node.
    let mut bad = echo_service().await;
    bad.id = "Not An Id".into();
    assert!(home.node.set_services(vec![bad]).is_err());
}
