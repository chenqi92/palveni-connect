//! The node's control socket, as `paln` and the command line use it.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use hyper::Method;
use palveni_connect_client::{ClientError, ConnectorOptions};
use palveni_connect_node::api::{self, Access, ApiState, EnrollReply};
use palveni_connect_node::config::NodeConfig;
use palveni_connect_node::host::{HostConfig, HostStatus, LockView, NodeHost};
use palveni_connect_node::local::{self, LocalClient, LocalError};
use palveni_connect_node::logs::LogTail;
use palveni_connect_node::services::{ListedService, ManagedService};
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::wire::RefusalCode;
use serde_json::json;
use tokio_util::sync::CancellationToken;

struct Running {
    client: LocalClient,
    host: NodeHost,
    stop: CancellationToken,
    _dir: tempfile::TempDir,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn short_tempdir() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix("pn");
    #[cfg(unix)]
    {
        builder.tempdir_in("/tmp").unwrap()
    }
    #[cfg(not(unix))]
    {
        builder.tempdir().unwrap()
    }
}

/// A node host with its control socket, not yet in any account.
async fn start(world: &World) -> Running {
    // Unix socket paths are short: keep the directory near the root.
    let dir = short_tempdir();
    let data_dir: PathBuf = dir.path().join("d");
    let config: NodeConfig = toml::from_str(&format!(
        "control_url = {:?}\ndata_dir = {:?}\nname = \"test-node\"\n",
        world.url(),
        data_dir
    ))
    .unwrap();
    let identity = SecretIdentity::load_or_create(&config.key_path()).unwrap();
    let host = NodeHost::new(HostConfig {
        config_path: None,
        config,
        identity,
        lock_keys: Vec::new(),
        enroll_key: None,
        options: fast_node_options(),
        logs: LogTail::default(),
    });
    let stop = CancellationToken::new();
    let control = local::bind_control(&data_dir).await.unwrap();
    let router = local::protect(
        &control,
        api::routes(ApiState {
            host: host.clone(),
            access: Access::Local,
        }),
    );
    let serve = axum::serve(control, router).with_graceful_shutdown(stop.clone().cancelled_owned());
    tokio::spawn(async move { serve.await });
    let running = host.clone();
    let until = stop.clone();
    tokio::spawn(async move { running.run(until).await });
    Running {
        client: LocalClient::new(&data_dir),
        host,
        stop,
        _dir: dir,
    }
}

async fn status_when(
    client: &LocalClient,
    what: &str,
    condition: impl Fn(&HostStatus) -> bool,
) -> HostStatus {
    within(what, async {
        loop {
            let status: HostStatus = client.get("/v1/status").await.unwrap();
            if condition(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_node_joins_with_its_code_and_takes_services_at_once() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let node = start(&world).await;

    // Not in an account yet: it waits instead of exiting.
    let status = status_when(&node.client, "waiting", |status| !status.running).await;
    assert!(status.account.is_none() && status.enrolling.is_none());

    // The code, as paln shows it, approved in the app with the full code.
    let _: EnrollReply = node
        .client
        .call(Method::POST, "/v1/enroll", Some(&json!({})))
        .await
        .unwrap();
    let code = status_when(&node.client, "a code", |status| status.enrolling.is_some())
        .await
        .enrolling
        .unwrap();
    assert_eq!(code.full.len(), 19);
    assert_eq!(code.short.as_deref(), Some(&code.full[..9]));
    alice.approve_node(&code.full).await.unwrap();
    let joined = status_when(&node.client, "online", |status| status.online).await;
    assert_eq!(joined.account.unwrap().owner_name, "alice");
    assert!(joined.lock.first_lock_until.is_some());

    // A service added through the socket reaches the app at once.
    let echo = echo_service().await;
    let added: ManagedService = node
        .client
        .call(
            Method::POST,
            "/v1/services",
            Some(&json!({ "name": "家里的音乐", "target": echo.target })),
        )
        .await
        .unwrap();
    assert_eq!(added.id, "tcp");
    let listed: Vec<ListedService> = node.client.get("/v1/services").await.unwrap();
    assert_eq!(listed.len(), 1);
    let view = within("the app sees it", async {
        loop {
            let nodes = alice.nodes().await.unwrap();
            if let Some(view) = nodes.into_iter().find(|n| !n.services.is_empty()) {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(view.services[0].name, "家里的音乐");
    let phone = device(&alice, ConnectorOptions::default()).await;
    let tunnel = within("open", phone.connector.open(&view.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("tcp", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"hi").await, b"hi");

    // Renaming and removing by name, with a path that needs escaping.
    let renamed: ManagedService = node
        .client
        .call(
            Method::PATCH,
            "/v1/services/%E5%AE%B6%E9%87%8C%E7%9A%84%E9%9F%B3%E4%B9%90",
            Some(&json!({ "name": "客厅的音乐" })),
        )
        .await
        .unwrap();
    assert_eq!(
        (renamed.id.as_str(), renamed.name.as_str()),
        ("tcp", "客厅的音乐")
    );
    let duplicate = node
        .client
        .call::<_, ManagedService>(
            Method::POST,
            "/v1/services",
            Some(&json!({ "name": "客厅的音乐", "target": "127.0.0.1:1" })),
        )
        .await;
    assert!(
        matches!(duplicate, Err(LocalError::Api { status: 409, ref code, .. }) if code == "name_taken")
    );

    // The management page's port on this machine is never a target.
    node.host.guard_ports(vec![7272]);
    let refused = node
        .client
        .call::<_, ManagedService>(
            Method::POST,
            "/v1/services",
            Some(&json!({ "name": "管理页", "target": "127.0.0.1:7272" })),
        )
        .await;
    assert!(matches!(refused, Err(LocalError::Api { ref code, .. }) if code == "refused"));

    // Lock changes are local access: the socket takes them.
    let lock: LockView = node
        .client
        .call(
            Method::POST,
            "/v1/lock",
            Some(&json!({ "action": "reset" })),
        )
        .await
        .unwrap();
    assert!(!lock.locked);

    let _: ManagedService = node
        .client
        .call::<(), _>(Method::DELETE, "/v1/services/tcp", None)
        .await
        .unwrap();
    let mut stream = None;
    for _ in 0..50 {
        match tunnel.open_stream("tcp").await {
            Err(ClientError::Refused { code, .. }) => {
                stream = Some(code);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    assert_eq!(stream, Some(RefusalCode::UnknownService));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_service_pointing_at_the_management_page_is_refused_in_the_tunnel() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let page = echo_service().await;
    let port: u16 = page.target.rsplit_once(':').unwrap().1.parse().unwrap();
    let home = home_node(&world, &alice, vec![page]).await;
    let phone = device(&alice, ConnectorOptions::default()).await;
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    // Reachable until it is the page's port.
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"ok").await, b"ok");
    home.node.guard_ports(vec![port]);
    match tunnel.open_stream("echo").await {
        Err(ClientError::Refused { code, message }) => {
            assert_eq!(code, RefusalCode::TargetUnreachable);
            assert!(message.contains("management page"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn nothing_answers_when_the_node_is_not_running() {
    let dir = short_tempdir();
    let client = LocalClient::new(dir.path());
    assert!(matches!(
        client.get::<HostStatus>("/v1/status").await,
        Err(LocalError::NotRunning(_))
    ));
    // A second node on the same data directory is refused.
    let first = local::bind_control(dir.path()).await.unwrap();
    assert!(local::bind_control(dir.path()).await.is_err());
    drop(first);
}

#[tokio::test]
async fn control_socket_checks_for_newer_release_over_api() {
    use axum::{Json, Router, routing::get};
    use palveni_connect_node::update::UpdateView;

    let release_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let release_addr = release_listener.local_addr().unwrap();
    let release_url = format!("http://{release_addr}/releases/latest");
    let release_app = Router::new().route(
        "/releases/latest",
        get(move || async move {
            Json(json!({
                "tag_name": "v9.9.9",
                "html_url": format!("http://{release_addr}/tag/v9.9.9"),
                "draft": false,
                "prerelease": false,
                "assets": [
                    {
                        "name": "palveni-node-9.9.9-macos-universal.tar.gz",
                        "browser_download_url": format!("http://{release_addr}/macos.tar.gz")
                    },
                    {
                        "name": "palveni-node-9.9.9-linux-x86_64.tar.gz",
                        "browser_download_url": format!("http://{release_addr}/linux.tar.gz")
                    },
                    {
                        "name": "SHA256SUMS",
                        "browser_download_url": format!("http://{release_addr}/SHA256SUMS")
                    }
                ]
            }))
        }),
    );
    let mock = tokio::spawn(async move {
        let _ = axum::serve(release_listener, release_app).await;
    });

    let dir = short_tempdir();
    let data_dir: PathBuf = dir.path().join("d");
    let config: NodeConfig = toml::from_str(&format!(
        "control_url = \"http://127.0.0.1:19999\"\ndata_dir = {data_dir:?}\n[update]\napi_url = {release_url:?}\n"
    ))
    .unwrap();
    let identity = SecretIdentity::load_or_create(&config.key_path()).unwrap();
    let host = NodeHost::new(HostConfig {
        config_path: None,
        config,
        identity,
        lock_keys: Vec::new(),
        enroll_key: None,
        options: fast_node_options(),
        logs: LogTail::default(),
    });
    let stop = CancellationToken::new();
    let control = local::bind_control(&data_dir).await.unwrap();
    let router = local::protect(
        &control,
        api::routes(ApiState {
            host: host.clone(),
            access: Access::Local,
        }),
    );
    let stop_srv = stop.clone();
    tokio::spawn(async move {
        let _ = axum::serve(control, router)
            .with_graceful_shutdown(stop_srv.cancelled_owned())
            .await;
    });

    let client = LocalClient::new(&data_dir);
    let checked: UpdateView = client
        .call::<(), _>(Method::POST, "/v1/update/check", None)
        .await
        .unwrap();
    assert!(checked.update_available);
    assert_eq!(checked.latest_version.as_deref(), Some("9.9.9"));

    let status: HostStatus = client.get("/v1/status").await.unwrap();
    assert!(status.update.update_available);
    assert_eq!(status.update.latest_version.as_deref(), Some("9.9.9"));

    stop.cancel();
    mock.abort();
}
