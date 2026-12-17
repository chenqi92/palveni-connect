//! End to end: real QUIC tunnels through real relays on localhost.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::*;
use palveni_connect_client::{ClientError, ConnectorOptions, IdleLimits, PathKind};
use palveni_connect_proto::api::{
    AdminUserPatch, ChannelCreate, ChannelPatch, DataRelayMode, EdgeInvite, EdgePatch,
    GrantRequest, InviteCreate, InviteState, RelayTier, SettingsPatch, ShareRequest,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{NodeFrame, RefusalCode};
use palveni_connect_proto::{SecretIdentity, ServiceScope, verify_grant};
use palveni_connect_server::config::{EdgeConfig, RelaysConfig};
use palveni_connect_server::edge::EdgeServer;

fn refused(result: Result<impl std::fmt::Debug, ClientError>) -> RefusalCode {
    match result {
        Err(ClientError::Refused { code, .. }) => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn allow_data_relay(admin: &palveni_connect_client::ControlApi, username: &str) {
    admin
        .admin_update_settings(&SettingsPatch {
            data_relay_enabled: Some(true),
            ..SettingsPatch::default()
        })
        .await
        .unwrap();
    let user = admin
        .admin_users()
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.username == username)
        .unwrap();
    admin
        .admin_update_user(
            &user.id,
            &AdminUserPatch {
                data_relay_allowed: Some(true),
                ..AdminUserPatch::default()
            },
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owners_reach_their_services_and_nobody_else_does() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let home = home_node(&world, &alice, vec![echo_service().await]).await;
    let phone = device(&alice, ConnectorOptions::default()).await;

    // Alice: through a loopback forward, as an app would use it.
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"hello").await, b"hello");
    // Without a data-relay allowance the node serves streams only over a
    // direct path, which the two ends found without the control server
    // handing out any address: it gives apps the node's key and home relay.
    assert!(!tunnel.relay_allowed());
    assert_eq!(tunnel.path().kind, PathKind::Direct);

    // Bob cannot see the node, and asking for it looks like it does not exist.
    let bob_phone = device(&bob, ConnectorOptions::default()).await;
    assert!(bob.nodes().await.unwrap().is_empty());
    assert!(matches!(
        bob_phone.connector.open(&home.id, None).await,
        Err(ClientError::NotFound)
    ));
    // Nor can Bob ask for a grant naming Alice's device.
    let request = GrantRequest {
        device_id: phone.id.clone(),
        services: None,
    };
    assert!(matches!(
        bob.grant(&home.id, &request).await,
        Err(ClientError::NotFound)
    ));

    // A grant Alice obtained is useless from Bob's device: it names Alice's key.
    let reply = alice.grant(&home.id, &request).await.unwrap();
    assert!(reply.node.direct_addrs.is_empty(), "no addresses served");
    assert!(reply.node.relay_url.is_some());
    let answer = raw_hello(
        &bob_phone.connector.endpoint().await.unwrap(),
        &reply.node,
        &reply.grant,
    )
    .await;
    assert!(
        matches!(
            answer,
            NodeFrame::Refused {
                code: RefusalCode::InvalidGrant,
                ..
            }
        ),
        "{answer:?}"
    );

    // A grant signed by anyone but the pinned server key is refused.
    let mut claims = verify_grant(&reply.grant, &world.server.server_key()).unwrap();
    let attacker = SecretIdentity::generate().unwrap();
    claims.iss = attacker.public();
    let forged = claims.sign(&attacker).unwrap();
    let answer = raw_hello(
        &phone.connector.endpoint().await.unwrap(),
        &reply.node,
        &forged,
    )
    .await;
    assert!(
        matches!(
            answer,
            NodeFrame::Refused {
                code: RefusalCode::InvalidGrant,
                ..
            }
        ),
        "{answer:?}"
    );
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shares_are_limited_and_withdrawing_one_closes_the_tunnel() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let services = vec![echo_service().await, bulk_service(1024).await];
    let home = home_node(&world, &alice, services).await;
    let bob_phone = device(&bob, ConnectorOptions::default()).await;

    let share = alice
        .share(
            &home.id,
            &ShareRequest {
                username: "bob".into(),
                services: ServiceScope::only(["echo"]),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    let nodes = bob.nodes().await.unwrap();
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].shared);
    let visible: Vec<&str> = nodes[0].services.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(visible, ["echo"]);

    // Asking for more than was shared is refused by the control server…
    assert!(matches!(
        bob_phone
            .connector
            .open(&home.id, Some(ServiceScope::only(["bulk"])))
            .await,
        Err(ClientError::Forbidden(_))
    ));
    // …and the node enforces the grant's scope on every stream.
    let tunnel = within("open", bob_phone.connector.open(&home.id, None))
        .await
        .unwrap();
    assert_eq!(
        refused(tunnel.open_stream("bulk").await),
        RefusalCode::ServiceNotGranted
    );
    let (mut send, mut recv) = tunnel.open_stream("echo").await.unwrap();
    send.write_all(b"shared").await.unwrap();
    send.finish().unwrap();
    let echoed = within("echo", recv.read_to_end(1024)).await.unwrap();
    assert_eq!(echoed, b"shared");

    // Alice withdraws the share: the node learns it on its next sync and
    // closes Bob's tunnel without waiting for the grant to expire.
    alice.unshare(&share.id).await.unwrap();
    let reason = within("tunnel closed after unsharing", tunnel.closed()).await;
    assert!(reason.contains("withdrawn"), "{reason}");
    assert!(matches!(
        bob_phone.connector.open(&home.id, None).await,
        Err(ClientError::NotFound)
    ));
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relayed_data_needs_the_data_relay() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", true).await;
    const BULK: usize = 4 << 20;
    let services = vec![echo_service().await, bulk_service(BULK).await];
    let home = home_node(&world, &alice, services).await;
    // No direct paths at all: everything has to cross a relay.
    let phone = device(
        &alice,
        ConnectorOptions {
            relay_only: true,
            ..ConnectorOptions::default()
        },
    )
    .await;

    // Data relay off: the tunnel is set up through the signal relay, but
    // the node refuses to carry data without a direct path.
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    assert!(!tunnel.relay_allowed());
    assert_eq!(
        refused(tunnel.open_stream("echo").await),
        RefusalCode::DirectPathRequired
    );
    tunnel.close();

    // The operator switches the data relay on and allows Alice.
    allow_data_relay(&alice, "alice").await;
    let data_url = world.server.relays().data[0].url.clone();
    home.wait_for("node homes on the data relay", |status| {
        status.home_relay.as_deref() == Some(data_url.as_str())
    })
    .await;

    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    assert!(tunnel.relay_allowed());
    let (_send, mut recv) = tunnel.open_stream("bulk").await.unwrap();
    // The signal relay passes 8 KiB/s; 4 MiB in time means the data relay.
    let received = within("bulk download", recv.read_to_end(BULK + 1))
        .await
        .unwrap();
    assert_eq!(received.len(), BULK);
    assert_eq!(tunnel.path().kind, PathKind::Relay);

    // Switching it off again cuts the node from the data relay.
    alice
        .admin_update_settings(&SettingsPatch {
            data_relay_enabled: Some(false),
            ..SettingsPatch::default()
        })
        .await
        .unwrap();
    let signal_url = world.server.relays().signal[0].url.clone();
    home.wait_for("node back on the signal relay", |status| {
        status.home_relay.as_deref() == Some(signal_url.as_str())
    })
    .await;
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edge_relays_join_and_carry_tunnels() {
    // A control server without relays of its own; an edge provides them.
    let world = World::start(RelaysConfig::default()).await;
    let alice = world.user("alice", true).await;
    let invite = alice
        .admin_invite_edge(&EdgeInvite {
            name: "east-1".into(),
            region: Some("east".into()),
        })
        .await
        .unwrap();
    let edge_config = EdgeConfig {
        data_dir: world.dir.path().join("edge"),
        control_url: world.url(),
        relay: RelaysConfig {
            signal: Some(fixed_relay()),
            data: Some(fixed_relay()),
            ..RelaysConfig::default()
        },
    };
    let edge = EdgeServer::start_with(
        edge_config.clone(),
        Some(invite.join_token.clone()),
        Duration::from_millis(200),
    )
    .await
    .unwrap();
    assert_eq!(edge.name(), "east-1");
    let info = alice.info().await.unwrap();
    assert_eq!(info.relays.signal.len(), 1);
    assert_eq!(info.relays.signal[0].region.as_deref(), Some("east"));
    assert!(info.relays.data.is_empty(), "data relay is off by default");

    // The join token works once.
    edge.shutdown().await;
    let mut second = edge_config.clone();
    second.data_dir = world.dir.path().join("edge-copy");
    second.relay = both_relays();
    assert!(
        EdgeServer::start(second, Some(invite.join_token))
            .await
            .is_err()
    );
    // A restarted edge keeps its identity.
    let edge = EdgeServer::start_with(edge_config, None, Duration::from_millis(200))
        .await
        .unwrap();

    const BULK: usize = 2 << 20;
    let home = home_node(&world, &alice, vec![bulk_service(BULK).await]).await;
    allow_data_relay(&alice, "alice").await;
    let data_url = edge.directory().data[0].url.clone();
    home.wait_for("node homes on the edge's data relay", |status| {
        status.home_relay.as_deref() == Some(data_url.as_str())
    })
    .await;
    let phone = device(
        &alice,
        ConnectorOptions {
            relay_only: true,
            ..ConnectorOptions::default()
        },
    )
    .await;
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let (_send, mut recv) = tunnel.open_stream("bulk").await.unwrap();
    let received = within("bulk download", recv.read_to_end(BULK + 1))
        .await
        .unwrap();
    assert_eq!(received.len(), BULK);

    // The edge reports its figures with its heartbeat: clients connected to
    // each of its relays (the node and the phone on the data relay), its
    // uptime and the round trip of its previous heartbeat.
    let reported = within("edge figures", async {
        loop {
            let edge = alice.admin_edges().await.unwrap().remove(0);
            let data = edge
                .clients
                .iter()
                .find(|entry| entry.tier == RelayTier::Data)
                .map_or(0, |entry| entry.clients);
            if data >= 2 && edge.control_rtt_ms.is_some() {
                break edge;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(reported.started_at.is_some_and(|at| at <= unix_now()));
    assert_eq!(reported.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));

    // Disabling the edge takes it out of the directory and drops its clients.
    let edges = alice.admin_edges().await.unwrap();
    alice
        .admin_update_edge(
            &edges[0].id,
            &EdgePatch {
                enabled: Some(false),
            },
        )
        .await
        .unwrap();
    within("tunnel loses its relay", async {
        loop {
            if alice.info().await.unwrap().relays.signal.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    home.node.shutdown().await;
    edge.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_administration_api_is_off_unless_configured() {
    init_tracing();
    let dir = tempfile::tempdir().unwrap();
    let config = palveni_connect_server::config::Config {
        data_dir: dir.path().to_owned(),
        api: palveni_connect_server::config::ApiConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            admin: false,
            web: false,
            client_ip_header: None,
            trusted_proxies: Vec::new(),
        },
        relay: RelaysConfig::default(),
        identity_providers: Vec::new(),
        internal: None,
    };
    let server = palveni_connect_server::ConnectServer::start(config)
        .await
        .unwrap();
    let hash = palveni_connect_server::auth::hash_password(PASSWORD.to_owned())
        .await
        .unwrap();
    server
        .store()
        .call_blocking(|c| palveni_connect_server::store::users::insert(c, "root", &hash, true, 1))
        .unwrap();
    let api = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    api.login("root", PASSWORD).await.unwrap();
    assert!(matches!(
        api.admin_settings().await,
        Err(ClientError::NotFound)
    ));
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_compromised_control_server_cannot_open_locked_nodes() {
    use palveni_connect_node::config::LockConfig;
    use palveni_connect_proto::cert::{CERTIFICATE_VERSION, DeviceCertificate};

    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    // Alice's lock key stays on her own device; the node pins its public half.
    let lock_key = SecretIdentity::generate().unwrap();
    // Also exercises a fixed UDP port, as used with a router port forward.
    let port = std::net::UdpSocket::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let options = palveni_connect_node::NodeOptions {
        lock: LockConfig {
            keys: vec![lock_key.public()],
            revoked_devices: Vec::new(),
        },
        port,
        ..fast_node_options()
    };
    let services = vec![echo_service().await, bulk_service(1024).await];
    let home = home_node_with(&world, &alice, services, options).await;
    let phone = device(&alice, ConnectorOptions::default()).await;

    // A valid grant alone no longer opens the node.
    assert_eq!(
        refused(phone.connector.open(&home.id, None).await),
        RefusalCode::NotCertified
    );

    // With a certificate from Alice's lock key (echo only), it does.
    let certify = |device: &SecretIdentity, services: ServiceScope| {
        DeviceCertificate {
            v: CERTIFICATE_VERSION,
            signer: lock_key.public(),
            device: device.public(),
            label: "phone".into(),
            services,
            nodes: vec![home.key],
            issued_at: palveni_connect_proto::time::unix_now(),
            expires_at: None,
        }
        .sign(&lock_key)
        .unwrap()
    };
    phone
        .connector
        .set_certificates(vec![certify(&phone.identity, ServiceScope::only(["echo"]))]);
    let tunnel = within("open", phone.connector.open(&home.id, None))
        .await
        .unwrap();
    let forward = tunnel
        .forward("echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(forward.local_addr(), b"locked").await, b"locked");
    assert_eq!(
        refused(tunnel.open_stream("bulk").await),
        RefusalCode::ServiceNotGranted
    );

    // An attacker who owns the control server, signing key included, mints
    // a perfectly valid grant for a device of their own…
    let server_key =
        SecretIdentity::load(&world.dir.path().join("server").join("server.key")).unwrap();
    let attacker = device(
        &world.user("mallory", false).await,
        ConnectorOptions::default(),
    )
    .await;
    let reply = alice
        .grant(
            &home.id,
            &GrantRequest {
                device_id: phone.id.clone(),
                services: None,
            },
        )
        .await
        .unwrap();
    let mut claims = verify_grant(&reply.grant, &world.server.server_key()).unwrap();
    claims.client = attacker.identity.public();
    claims.client_device = attacker.id.clone();
    let minted = claims.sign(&server_key).unwrap();
    // …and it is refused: no certificate from Alice's lock key names that device.
    let answer = raw_hello(
        &attacker.connector.endpoint().await.unwrap(),
        &reply.node,
        &minted,
    )
    .await;
    assert!(
        matches!(
            answer,
            NodeFrame::Refused {
                code: RefusalCode::NotCertified,
                ..
            }
        ),
        "{answer:?}"
    );
    // Copying Alice's certificate does not help: it names her device's key.
    attacker
        .connector
        .set_certificates(vec![certify(&phone.identity, ServiceScope::all())]);
    assert!(matches!(
        attacker.connector.open(&home.id, None).await,
        Err(ClientError::NotFound)
    ));
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn password_guessing_is_rate_limited() {
    let world = World::start(RelaysConfig::default()).await;
    world.user("alice", false).await;
    let api = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let guesses: Vec<_> = (0..12)
        .map(|i| {
            let api = api.clone();
            tokio::spawn(async move { api.login("alice", &format!("wrong guess {i}")).await })
        })
        .collect();
    let mut limited = 0;
    for guess in guesses {
        match guess.await.unwrap() {
            Err(ClientError::Unauthorized) => {}
            Err(ClientError::Api { status: 429, .. }) => limited += 1,
            other => panic!("unexpected: {other:?}"),
        }
    }
    // Ten attempts per account and window, counted before the password check,
    // so even concurrent guesses cannot exceed them.
    assert_eq!(limited, 2);
    assert!(matches!(
        api.login("alice", PASSWORD).await,
        Err(ClientError::Api { status: 429, .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn service_endpoints_survive_tunnel_loss_and_share_one_tunnel() {
    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let services = vec![echo_service().await, bulk_service(4096).await];
    let home = home_node(&world, &alice, services).await;
    let phone = device(&alice, ConnectorOptions::default()).await;

    // Two services of one node, each on its own stable loopback port.
    let echo = phone
        .connector
        .serve(&home.id, "echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let bulk = phone
        .connector
        .serve(&home.id, "bulk", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(echo_via(echo.local_addr(), b"first").await, b"first");
    let mut socket = tokio::net::TcpStream::connect(bulk.local_addr())
        .await
        .unwrap();
    let mut received = Vec::new();
    within(
        "bulk",
        tokio::io::AsyncReadExt::read_to_end(&mut socket, &mut received),
    )
    .await
    .unwrap();
    assert_eq!(received.len(), 4096);
    // Both went through one tunnel.
    home.wait_for("one tunnel", |status| status.tunnels == 1)
        .await;
    assert!(echo.path().await.is_some());

    // The tunnel is lost (as when an app is suspended); the port stays the
    // same and the next connection opens a new tunnel by itself.
    let port = echo.local_addr();
    phone.connector.drop_tunnel(&home.id).await;
    home.wait_for("tunnel gone", |status| status.tunnels == 0)
        .await;
    assert_eq!(echo.local_addr(), port);
    assert_eq!(echo_via(port, b"again").await, b"again");
    assert!(echo.last_error().is_none());

    // Closing tunnels (an app going to the background) keeps the endpoints
    // usable: the next connection opens a new tunnel.
    phone.connector.close_tunnels().await;
    phone.connector.network_changed().await;
    assert_eq!(echo_via(port, b"after close").await, b"after close");

    // A port that is taken is reported as such, not moved elsewhere.
    let taken = phone
        .connector
        .serve(&home.id, "echo", port)
        .await
        .unwrap_err();
    assert!(
        matches!(taken, ClientError::PortInUse(p) if p == port.port()),
        "{taken:?}"
    );
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_tunnels_and_the_endpoint_close_and_come_back() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let home = home_node(&world, &alice, vec![echo_service().await]).await;
    let idle = IdleLimits {
        tunnel: Duration::from_millis(600),
        endpoint: Duration::from_millis(600),
        check: Duration::from_millis(100),
    };
    let phone = device(
        &alice,
        ConnectorOptions {
            idle,
            ..ConnectorOptions::default()
        },
    )
    .await;
    let echo = phone
        .connector
        .serve(&home.id, "echo", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let port = echo.local_addr();

    // A connection that stays open keeps the tunnel, however quiet it is.
    let mut held = tokio::net::TcpStream::connect(port).await.unwrap();
    held.write_all(b"held").await.unwrap();
    let mut answer = [0u8; 4];
    within("first echo", held.read_exact(&mut answer))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    held.write_all(b"kept").await.unwrap();
    within("echo on the held connection", held.read_exact(&mut answer))
        .await
        .unwrap();
    assert_eq!(&answer, b"kept");
    assert!(phone.connector.is_bound().await);
    drop(held);

    // Unused, the tunnel closes, and then the endpoint.
    home.wait_for("idle tunnel closed", |status| status.tunnels == 0)
        .await;
    within("idle endpoint closed", async {
        while phone.connector.is_bound().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    // The next connection binds a new endpoint and opens a new tunnel; the
    // port stays the same.
    assert_eq!(echo.local_addr(), port);
    assert_eq!(echo_via(port, b"back").await, b"back");
    assert!(phone.connector.is_bound().await);

    // Going to the background closes both at once; both come back on use.
    phone.connector.close_tunnels().await;
    assert!(!phone.connector.is_bound().await);
    assert_eq!(echo_via(port, b"again").await, b"again");
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_address_fails_over_to_another_entry() {
    let world = World::start(both_relays()).await;
    world.user("alice", false).await;
    // An address nothing listens on, as when the main entry is blocked.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);

    let api = palveni_connect_client::ControlApi::with_alternates(&dead, &[world.url()]).unwrap();
    assert_eq!(api.current_url(), dead);
    // A write (sign-in) moves on because no connection was made, then a read.
    api.login("alice", PASSWORD).await.unwrap();
    assert_eq!(api.current_url(), world.url().trim_end_matches('/'));
    assert_eq!(api.me().await.unwrap().username, "alice");
    // The address that answered stays first.
    assert_eq!(api.current_url(), world.url().trim_end_matches('/'));

    // With no alternate, the error is reported as before.
    let alone = palveni_connect_client::ControlApi::new(&dead).unwrap();
    assert!(matches!(alone.info().await, Err(ClientError::Transport(_))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn primuse_ai_tickets_sign_people_in_over_http() {
    use palveni_connect_proto::ticket::TicketClaims;
    use palveni_connect_proto::time::unix_now;
    use palveni_connect_server::config::{ApiConfig, Config, IdentityProvider};

    init_tracing();
    let dir = tempfile::tempdir().unwrap();
    let provider_key = SecretIdentity::generate().unwrap();
    let config = Config {
        data_dir: dir.path().to_owned(),
        api: ApiConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            admin: false,
            web: false,
            client_ip_header: None,
            trusted_proxies: Vec::new(),
        },
        relay: RelaysConfig::default(),
        identity_providers: vec![IdentityProvider {
            id: "primuse-ai".into(),
            public_key: provider_key.public(),
            issuer: None,
            audience: "palveni-connect".into(),
            allow_signup: true,
            relay_from_ticket: true,
            channel: None,
            app_channels: Default::default(),
        }],
        internal: None,
    };
    let server = palveni_connect_server::ConnectServer::start(config)
        .await
        .unwrap();
    let ticket = |key: &SecretIdentity, jti: &str| {
        let now = unix_now();
        TicketClaims {
            iss: "primuse-ai".into(),
            aud: "palveni-connect".into(),
            sub: "3f0c9a1e-account".into(),
            iat: now,
            exp: now + 300,
            jti: jti.into(),
            app: Some("primuse".into()),
            plan: Some("pro".into()),
            tier: Some(200),
            relay: Some(true),
        }
        .sign(key, Some("1"))
        .unwrap()
    };

    let api = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    let session = api
        .exchange("primuse-ai", &ticket(&provider_key, "first"))
        .await
        .unwrap();
    assert!(!session.user.data_relay, "the operator switch is still off");
    assert_eq!(api.me().await.unwrap().id, session.user.id);
    let identities = api.identities().await.unwrap();
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].provider, "primuse-ai");

    // The same person on another device lands in the same account.
    let other_device = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    let again = other_device
        .exchange("primuse-ai", &ticket(&provider_key, "second"))
        .await
        .unwrap();
    assert_eq!(again.user.id, session.user.id);

    // Replays, forgeries and unknown providers get nowhere.
    let fresh = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    assert!(matches!(
        fresh
            .exchange("primuse-ai", &ticket(&provider_key, "second"))
            .await,
        Err(ClientError::Unauthorized)
    ));
    let forger = SecretIdentity::generate().unwrap();
    assert!(matches!(
        fresh
            .exchange("primuse-ai", &ticket(&forger, "third"))
            .await,
        Err(ClientError::Unauthorized)
    ));
    assert!(matches!(
        fresh
            .exchange("someone-else", &ticket(&provider_key, "fourth"))
            .await,
        Err(ClientError::NotFound)
    ));

    // An account made through the provider has no password: its only way in
    // cannot be unlinked.
    assert!(matches!(
        api.unlink_identity("primuse-ai").await,
        Err(ClientError::Api { status: 400, .. })
    ));

    // A password account links another person's identity at the provider,
    // can see it, and unlink it again.
    let hash = palveni_connect_server::auth::hash_password(PASSWORD.to_owned())
        .await
        .unwrap();
    server
        .store()
        .call_blocking(|c| {
            palveni_connect_server::store::users::insert(c, "carol", &hash, false, unix_now())
        })
        .unwrap();
    let carol = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    carol.login("carol", PASSWORD).await.unwrap();
    assert!(carol.identities().await.unwrap().is_empty());
    let other_person = |jti: &str| {
        let now = unix_now();
        TicketClaims {
            iss: "primuse-ai".into(),
            aud: "palveni-connect".into(),
            sub: "7b21d0c4-carol".into(),
            iat: now,
            exp: now + 300,
            jti: jti.into(),
            app: Some("primuse".into()),
            plan: None,
            tier: None,
            relay: None,
        }
        .sign(&provider_key, Some("1"))
        .unwrap()
    };
    carol
        .link_identity("primuse-ai", &other_person("link"))
        .await
        .unwrap();
    // Linking again is harmless.
    carol
        .link_identity("primuse-ai", &other_person("link-again"))
        .await
        .unwrap();
    let linked = carol.identities().await.unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].provider, "primuse-ai");
    // Signing in with that identity now lands in Carol's account.
    let carol_elsewhere = palveni_connect_client::ControlApi::new(&server.api_url()).unwrap();
    let session = carol_elsewhere
        .exchange("primuse-ai", &other_person("sign-in"))
        .await
        .unwrap();
    assert_eq!(session.user.username, "carol");
    // The first person's identity already signs into its own account.
    assert!(matches!(
        carol
            .link_identity("primuse-ai", &ticket(&provider_key, "steal"))
            .await,
        Err(ClientError::Api { status: 409, .. })
    ));
    carol.unlink_identity("primuse-ai").await.unwrap();
    assert!(carol.identities().await.unwrap().is_empty());

    // Deleting the account signs out every device of it and lets go of the
    // identity: its next sign-in starts a new, empty account.
    api.delete_account().await.unwrap();
    assert!(api.session_token().is_none());
    assert!(matches!(
        other_device.me().await,
        Err(ClientError::Unauthorized)
    ));
    let fresh_start = api
        .exchange("primuse-ai", &ticket(&provider_key, "after-deletion"))
        .await
        .unwrap();
    assert_ne!(fresh_start.user.id, again.user.id);
    assert!(api.devices().await.unwrap().is_empty());
    assert!(api.nodes().await.unwrap().is_empty());
    assert_eq!(api.identities().await.unwrap().len(), 1);
    // Carol, who linked an identity at the same provider, is untouched.
    assert_eq!(carol.me().await.unwrap().username, "carol");
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_an_account_ends_its_sessions_nodes_and_tunnels() {
    /// Sends `message` to the echo service through `tunnel` (over a direct
    /// path: without a relay allowance the node serves no other).
    async fn echo(tunnel: &palveni_connect_client::Tunnel, message: &[u8]) -> Vec<u8> {
        let (mut send, mut recv) = tunnel.open_stream("echo").await.unwrap();
        send.write_all(message).await.unwrap();
        send.finish().unwrap();
        within("echo", recv.read_to_end(1024)).await.unwrap()
    }

    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let alice_home = home_node(&world, &alice, vec![echo_service().await]).await;
    let bob_home = home_node(&world, &bob, vec![echo_service().await]).await;
    let alice_phone = device(&alice, ConnectorOptions::default()).await;
    let bob_phone = device(&bob, ConnectorOptions::default()).await;
    let share_all = |username: &str| ShareRequest {
        username: username.into(),
        services: ServiceScope::all(),
        expires_at: None,
    };
    alice
        .share(&alice_home.id, &share_all("bob"))
        .await
        .unwrap();
    bob.share(&bob_home.id, &share_all("alice")).await.unwrap();
    // Sharing revokes the grantee's earlier grants, in whole seconds: nodes
    // refuse grants from that same second, so open the tunnels in the next.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let alice_to_bob = within("open", alice_phone.connector.open(&bob_home.id, None))
        .await
        .unwrap();
    let bob_to_alice = within("open", bob_phone.connector.open(&alice_home.id, None))
        .await
        .unwrap();
    let bob_to_own = within("open", bob_phone.connector.open(&bob_home.id, None))
        .await
        .unwrap();
    // In use, as tunnels are when the account goes.
    assert_eq!(echo(&alice_to_bob, b"to bob").await, b"to bob");
    assert_eq!(echo(&bob_to_alice, b"to alice").await, b"to alice");

    // Another copy of Alice's session, as a second device of hers would hold.
    let elsewhere = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    elsewhere.set_session_token(alice.session_token());
    alice.delete_account().await.unwrap();
    assert!(alice.session_token().is_none());
    assert!(matches!(
        elsewhere.me().await,
        Err(ClientError::Unauthorized)
    ));
    assert!(matches!(
        elsewhere.delete_account().await,
        Err(ClientError::Unauthorized)
    ));

    // Bob's node drops Alice's phone at its next sync; Alice's node is
    // refused at its next sync and drops every tunnel, Bob's included.
    // Alice's phone and node are cut from the relay at once, so the other end
    // of such a tunnel may learn of it only when it next uses it: what counts
    // is that the nodes serve them no more.
    bob_home
        .wait_for("Bob's node drops the deleted account's phone", |status| {
            status.tunnels == 1
        })
        .await;
    alice_home
        .wait_for("the deleted account's node stops serving", |status| {
            status.suspended && status.tunnels == 0
        })
        .await;

    // Bob keeps his account, his node and his own tunnel; the share Alice
    // gave him and the one he gave her are gone.
    let nodes = bob.nodes().await.unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, bob_home.id);
    assert!(bob.shares(&bob_home.id).await.unwrap().is_empty());
    assert!(matches!(
        bob_phone.connector.open(&alice_home.id, None).await,
        Err(ClientError::NotFound)
    ));
    assert!(!bob_home.node.status().suspended);
    assert_eq!(echo(&bob_to_own, b"still here").await, b"still here");

    // The server keeps an administrator: the last one cannot delete itself.
    let root = world.user("root", true).await;
    assert!(matches!(
        root.delete_account().await,
        Err(ClientError::Api { status: 409, .. })
    ));
    assert_eq!(root.me().await.unwrap().username, "root");
    alice_home.node.shutdown().await;
    bob_home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invite_codes_sign_people_up_and_channels_steer_the_data_relay() {
    let world = World::start(both_relays()).await;
    let root = world.user("root", true).await;
    let alice = palveni_connect_client::ControlApi::new(&world.url()).unwrap();

    // Registration is closed and no channel takes sign-ups yet.
    assert!(!alice.info().await.unwrap().invites);
    assert!(matches!(
        alice.sign_up("alice", PASSWORD, None).await,
        Err(ClientError::Forbidden(_))
    ));

    root.admin_create_channel(&ChannelCreate {
        name: "early".into(),
        note: Some("first testers".into()),
        data_relay: false,
        max_accounts: Some(10),
    })
    .await
    .unwrap();
    let created = root
        .admin_create_invite(
            "early",
            &InviteCreate {
                max_uses: Some(1),
                valid_days: Some(7),
            },
        )
        .await
        .unwrap();
    assert!(alice.info().await.unwrap().invites);

    // A wrong code, then the right one typed carelessly.
    let Err(ClientError::Forbidden(wrong)) = alice
        .sign_up("alice", PASSWORD, Some("0000-0000-0000"))
        .await
    else {
        panic!("a wrong code was accepted");
    };
    let typed = created.code.to_lowercase().replace('-', " ");
    let session = alice
        .sign_up("alice", PASSWORD, Some(&typed))
        .await
        .unwrap();
    assert!(!session.user.data_relay);
    // Used up: the same answer as a wrong code.
    let bob = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let Err(ClientError::Forbidden(used_up)) =
        bob.sign_up("bob", PASSWORD, Some(&created.code)).await
    else {
        panic!("a used-up code was accepted");
    };
    assert_eq!(used_up, wrong);
    let invites = root.admin_channel_invites("early").await.unwrap();
    assert_eq!(
        (invites[0].uses, invites[0].state),
        (1, InviteState::UsedUp)
    );
    let account = root
        .admin_users()
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.username == "alice")
        .unwrap();
    assert_eq!(account.channel.as_deref(), Some("early"));
    assert_eq!(account.data_relay_mode, DataRelayMode::Inherit);

    // Alice's node and phone.
    let home = home_node(&world, &alice, vec![echo_service().await]).await;
    let phone = alice
        .register_device(&SecretIdentity::generate().unwrap(), "phone", Some("test"))
        .await
        .unwrap();
    let relay_flag = || async {
        let request = GrantRequest {
            device_id: phone.id.clone(),
            services: None,
        };
        alice.grant(&home.id, &request).await.unwrap().relay
    };
    let data_url = world.server.relays().data[0].url.clone();
    let signal_url = world.server.relays().signal[0].url.clone();

    // The operator switch is on, but the channel does not grant it.
    root.admin_update_settings(&SettingsPatch {
        data_relay_enabled: Some(true),
        ..SettingsPatch::default()
    })
    .await
    .unwrap();
    assert!(!relay_flag().await);
    assert!(!alice.me().await.unwrap().data_relay);

    // The channel grants it: grants carry the flag and the node moves.
    let channel_relay = |on: bool| ChannelPatch {
        data_relay: Some(on),
        ..ChannelPatch::default()
    };
    root.admin_update_channel("early", &channel_relay(true))
        .await
        .unwrap();
    assert!(relay_flag().await);
    assert!(alice.me().await.unwrap().data_relay);
    home.wait_for("node homes on the data relay", |status| {
        status.home_relay.as_deref() == Some(data_url.as_str())
    })
    .await;

    // The account's own setting wins over its channel.
    let mode = |mode| AdminUserPatch {
        data_relay_mode: Some(mode),
        ..AdminUserPatch::default()
    };
    root.admin_update_user(&account.id, &mode(DataRelayMode::Off))
        .await
        .unwrap();
    assert!(!relay_flag().await);
    home.wait_for("node back on the signal relay", |status| {
        status.home_relay.as_deref() == Some(signal_url.as_str())
    })
    .await;
    root.admin_update_user(&account.id, &mode(DataRelayMode::Inherit))
        .await
        .unwrap();
    assert!(relay_flag().await);

    // The channel takes it back.
    root.admin_update_channel("early", &channel_relay(false))
        .await
        .unwrap();
    assert!(!relay_flag().await);
    home.wait_for("node leaves the data relay", |status| {
        status.home_relay.as_deref() == Some(signal_url.as_str())
    })
    .await;

    // A revoked code stops working; so does every code of a disabled
    // channel, while its members keep signing in.
    let spare = root
        .admin_create_invite("early", &InviteCreate::default())
        .await
        .unwrap();
    let fresh = root
        .admin_create_invite("early", &InviteCreate::default())
        .await
        .unwrap();
    root.admin_revoke_invite(&spare.invite.id).await.unwrap();
    assert!(matches!(
        bob.sign_up("bob", PASSWORD, Some(&spare.code)).await,
        Err(ClientError::Forbidden(message)) if message == wrong
    ));
    root.admin_update_channel(
        "early",
        &ChannelPatch {
            disabled: Some(true),
            ..ChannelPatch::default()
        },
    )
    .await
    .unwrap();
    assert!(!bob.info().await.unwrap().invites);
    assert!(matches!(
        bob.sign_up("bob", PASSWORD, Some(&fresh.code)).await,
        Err(ClientError::Forbidden(message)) if message == wrong
    ));
    let again = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    again.login("alice", PASSWORD).await.unwrap();
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipelined_streams_handle_half_close_server_first_and_dead_tunnel_replay() {
    use palveni_connect_node::ServiceConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    let world = World::start(both_relays()).await;
    let alice = world.user("alice", false).await;

    // 1) Client-speaks-first HTTP-like service that reads until client EOF
    //    and answers with a 256 KiB payload (exercising 0-RTT open prefetch,
    //    half-close propagation, and 64 KiB buffered copy).
    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_addr = http_listener.local_addr().unwrap();
    let payload_body: Vec<u8> = (0..(256 * 1024))
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let expected_body = payload_body.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = http_listener.accept().await {
            let body = payload_body.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                socket.read_to_end(&mut req).await.unwrap();
                assert!(req.starts_with(b"GET /media.flac HTTP/1.1\r\n"));
                socket.write_all(&body).await.unwrap();
                socket.shutdown().await.unwrap();
            });
        }
    });

    // 2) Server-speaks-first service: writes a greeting banner before the
    //    client sends anything, verifying pipelined open never deadlocks.
    let banner_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let banner_addr = banner_listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = banner_listener.accept().await {
            tokio::spawn(async move {
                socket.write_all(b"220 READY\r\n").await.unwrap();
                let mut cmd = [0u8; 4];
                socket.read_exact(&mut cmd).await.unwrap();
                assert_eq!(&cmd, b"QUIT");
                socket.write_all(b"221 BYE\r\n").await.unwrap();
            });
        }
    });

    let services = vec![
        ServiceConfig {
            id: "media".into(),
            name: Some("Media".into()),
            kind: "http".into(),
            target: http_addr.to_string(),
        },
        ServiceConfig {
            id: "banner".into(),
            name: Some("Banner".into()),
            kind: "tcp".into(),
            target: banner_addr.to_string(),
        },
    ];
    let home = home_node(&world, &alice, services).await;
    let phone = device(&alice, ConnectorOptions::default()).await;

    let media_ep = phone
        .connector
        .serve(&home.id, "media", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let banner_ep = phone
        .connector
        .serve(&home.id, "banner", "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();

    within("warm up media endpoint", media_ep.warm_up())
        .await
        .unwrap();

    // Immediate write + half-close over already-direct shared tunnel.
    let download_once = |addr| async move {
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET /media.flac HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        client.shutdown().await.unwrap();
        let mut received = Vec::new();
        client.read_to_end(&mut received).await.unwrap();
        received
    };

    let got = within(
        "pipelined half-close GET",
        download_once(media_ep.local_addr()),
    )
    .await;
    assert_eq!(got, expected_body);

    // Server-speaks-first round trip.
    within("server-speaks-first", async {
        let mut client = TcpStream::connect(banner_ep.local_addr()).await.unwrap();
        let mut greeting = [0u8; 11];
        client.read_exact(&mut greeting).await.unwrap();
        assert_eq!(&greeting, b"220 READY\r\n");
        client.write_all(b"QUIT").await.unwrap();
        let mut bye = [0u8; 9];
        client.read_exact(&mut bye).await.unwrap();
        assert_eq!(&bye, b"221 BYE\r\n");
    })
    .await;

    // Simulate a dead shared tunnel without dropping it from the connector map:
    // closing the underlying QUIC handle forces `open_stream_for_tcp` to hit
    // `Closed` and replay the already-prefetched idempotent `GET` on a fresh tunnel.
    let old_tunnel = phone.connector.tunnel(&home.id).await.unwrap();
    old_tunnel.close();
    let got_after_reconnect = within(
        "idempotent GET replay after dead tunnel",
        download_once(media_ep.local_addr()),
    )
    .await;
    assert_eq!(got_after_reconnect, expected_body);

    media_ep.stop();
    banner_ep.stop();
    home.node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_signal_homes_survive_an_unreachable_first_path() {
    use palveni_connect_client::{Connector, ControlApi};
    let world = World::start(both_relays()).await;
    let owner = world.user("alice", true).await;
    let invite = owner
        .admin_invite_edge(&EdgeInvite {
            name: "second".into(),
            region: None,
        })
        .await
        .unwrap();
    let edge = EdgeServer::start_with(
        EdgeConfig {
            data_dir: world.dir.path().join("backup"),
            control_url: world.url(),
            relay: RelaysConfig {
                signal: Some(fixed_relay()),
                ..RelaysConfig::default()
            },
        },
        Some(invite.join_token),
        Duration::from_millis(200),
    )
    .await
    .unwrap();
    let home = home_node(&world, &owner, vec![echo_service().await]).await;
    let identity = SecretIdentity::generate().unwrap();
    let phone = owner
        .register_device(&identity, "test", None)
        .await
        .unwrap();
    let req = GrantRequest {
        device_id: phone.id.clone(),
        services: None,
    };
    let grant = within("two live homes", async {
        loop {
            let reply = owner.grant(&home.id, &req).await.unwrap();
            if reply.node.backup_relay_url.is_some() {
                break reply;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_ne!(grant.node.relay_url, grant.node.backup_relay_url);
    // Only the caller sees the outage. The node keeps both real relay
    // connections, so simply refreshing the same grant cannot help.
    let blocked = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled = format!("http://{}/", blocked.local_addr().unwrap());
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = calls.clone();
    let (issuer, id) = (owner.clone(), home.id.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = ControlApi::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let mock = tokio::spawn(async move {
        let router = axum::Router::new().route(
            "/v1/nodes/{id}/grants",
            axum::routing::post(move || async move {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut fresh = issuer.grant(&id, &req).await.unwrap();
                fresh.node.relay_url = Some(stalled);
                axum::Json(fresh)
            }),
        );
        axum::serve(listener, router).await.unwrap();
    });
    let connector = Connector::bind(
        &identity,
        api,
        &phone.id,
        &owner.info().await.unwrap().relays,
        ConnectorOptions {
            relay_only: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let tunnel = within("standby signal", connector.open(&home.id, None))
        .await
        .unwrap();
    assert!(!tunnel.relay_allowed());
    assert_eq!(
        refused(tunnel.open_stream("echo").await),
        RefusalCode::DirectPathRequired
    );
    tunnel.close();
    connector.close_tunnels().await;
    // A fresh endpoint cannot rely on iroh's cached path to skip a stalled
    // primary. The connector remembers the confirmed alternate for this node.
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    let second = within("preferred standby", connector.open(&home.id, None))
        .await
        .unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    second.close();
    connector.close().await;
    mock.abort();
    home.node.shutdown().await;
    edge.shutdown().await;
}

#[tokio::test]
async fn failed_reads_switch_but_writes_and_permission_failures_do_not_replay() {
    use axum::{Router, http::StatusCode};
    use palveni_connect_client::ControlApi;
    let world = World::start(both_relays()).await;
    world.user("alice", false).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary = format!("http://{}", listener.local_addr().unwrap());
    let api = ControlApi::with_alternates(&primary, &[world.url()]).unwrap();
    let router = Router::new()
        .route(
            "/v1/me",
            axum::routing::get(|| async { StatusCode::UNAUTHORIZED }),
        )
        .fallback(|| async { StatusCode::SERVICE_UNAVAILABLE });
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    assert!(matches!(
        api.login("alice", PASSWORD).await,
        Err(ClientError::Api { status: 503, .. })
    ));
    assert!(matches!(api.me().await, Err(ClientError::Unauthorized)));
    assert_eq!(api.current_url(), primary);
    assert_eq!(
        api.info().await.unwrap().server_key,
        world.server.server_key()
    );
    assert_eq!(api.current_url(), world.url().trim_end_matches('/'));
    assert_eq!(api.base_url(), primary);
    server.abort();
}
