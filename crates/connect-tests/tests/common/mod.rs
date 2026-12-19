//! A whole deployment in one process: control server, home nodes, apps.

#![allow(dead_code, clippy::unwrap_used, clippy::panic)]

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use iroh::{EndpointAddr, EndpointId};
use palveni_connect_client::{Connector, ConnectorOptions, ControlApi};
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::{Node, NodeOptions, NodeStatus, ServiceConfig, enroll};
use palveni_connect_proto::api::NodeDial;
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{self, ClientFrame, NodeFrame};
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use palveni_connect_server::config::{ApiConfig, Config, RelayListener, RelaysConfig};
use palveni_connect_server::store::users;
use palveni_connect_server::{ConnectServer, auth};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const PASSWORD: &str = "correct horse battery";
pub const WAIT: Duration = Duration::from_secs(30);

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "off".into()),
        )
        .with_test_writer()
        .try_init();
}

pub async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    match tokio::time::timeout(WAIT, future).await {
        Ok(value) => value,
        Err(_) => panic!("timed out: {what}"),
    }
}

pub fn local_relay() -> RelayListener {
    RelayListener {
        http_bind: "127.0.0.1:0".parse().unwrap(),
        https_bind: None,
        quic_bind: None,
        public_url: None,
        bytes_per_second: None,
        burst_bytes: None,
    }
}

pub fn both_relays() -> RelaysConfig {
    RelaysConfig {
        signal: Some(local_relay()),
        data: Some(local_relay()),
        ..RelaysConfig::default()
    }
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub server: ConnectServer,
}

impl World {
    /// A control server with the administration API on, and the given relays.
    pub async fn start(relays: RelaysConfig) -> Self {
        Self::start_with(relays, None).await
    }

    /// As if behind a reverse proxy: a request's client address is the last
    /// entry of its `X-Forwarded-For`, or the peer without one.
    pub async fn behind_proxy(relays: RelaysConfig) -> Self {
        Self::start_with(relays, Some("X-Forwarded-For".to_owned())).await
    }

    async fn start_with(relays: RelaysConfig, client_ip_header: Option<String>) -> Self {
        init_tracing();
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: dir.path().join("server"),
            api: ApiConfig {
                bind: "127.0.0.1:0".parse().unwrap(),
                admin: true,
                web: false,
                client_ip_header,
                trusted_proxies: Vec::new(),
            },
            relay: relays,
            identity_providers: Vec::new(),
            internal: None,
        };
        let server = ConnectServer::start(config).await.unwrap();
        Self { dir, server }
    }

    pub fn url(&self) -> String {
        self.server.api_url()
    }

    /// Creates an account and signs it in.
    pub async fn user(&self, name: &str, admin: bool) -> ControlApi {
        let hash = auth::hash_password(PASSWORD.to_owned()).await.unwrap();
        self.server
            .store()
            .call_blocking(|c| users::insert(c, name, &hash, admin, unix_now()))
            .unwrap();
        let api = ControlApi::new(&self.url()).unwrap();
        api.login(name, PASSWORD).await.unwrap();
        api
    }
}

pub struct Device {
    pub identity: SecretIdentity,
    pub id: String,
    pub connector: Connector,
}

/// Registers a new app install under the signed-in account.
pub async fn device(api: &ControlApi, options: ConnectorOptions) -> Device {
    let identity = SecretIdentity::generate().unwrap();
    let view = api
        .register_device(&identity, "phone", Some("test"))
        .await
        .unwrap();
    let info = api.info().await.unwrap();
    let connector = Connector::bind(&identity, api.clone(), &view.id, &info.relays, options)
        .await
        .unwrap();
    Device {
        identity,
        id: view.id,
        connector,
    }
}

pub fn fast_node_options() -> NodeOptions {
    NodeOptions {
        sync_every: Duration::from_millis(200),
        suspended_retry: Duration::from_millis(500),
        direct_grace: Duration::from_millis(1500),
        relay_cutoff: Duration::from_secs(2),
        ..NodeOptions::default()
    }
}

pub struct HomeNode {
    pub token: String,
    pub node: Node,
    pub id: String,
    pub key: EndpointKey,
}

impl HomeNode {
    pub async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&NodeStatus) -> bool,
    ) -> NodeStatus {
        within(what, self.node.wait_for(condition)).await
    }
}

/// Enrolls a node into `owner`'s account with a one-time key and starts it.
pub async fn home_node(
    world: &World,
    owner: &ControlApi,
    services: Vec<ServiceConfig>,
) -> HomeNode {
    home_node_with(world, owner, services, fast_node_options()).await
}

pub async fn home_node_with(
    world: &World,
    owner: &ControlApi,
    services: Vec<ServiceConfig>,
    options: NodeOptions,
) -> HomeNode {
    let key = owner.create_enroll_key().await.unwrap();
    let identity = SecretIdentity::generate().unwrap();
    let control = ControlClient::new(&world.url()).unwrap();
    let credentials = enroll::with_key(&control, &identity, "home", &key.key)
        .await
        .unwrap();
    let id = credentials.device_id.clone();
    let token = credentials.token.clone();
    let key = identity.public();
    let node = Node::start(identity, &world.url(), credentials, services, options).unwrap();
    let home = HomeNode {
        node,
        id,
        key,
        token,
    };
    // Reachable through a relay only once the control server knows its home relay.
    home.wait_for("node published its home relay", |status| {
        status.synced && status.home_relay.is_some()
    })
    .await;
    home
}

/// A relay listener on a fixed free port, so a restarted relay keeps its URL.
pub fn fixed_relay() -> RelayListener {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    RelayListener {
        http_bind: SocketAddr::from(([127, 0, 0, 1], port)),
        ..local_relay()
    }
}

/// A TCP service that echoes what it receives.
pub async fn echo_service() -> ServiceConfig {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    service("echo", addr)
}

/// A TCP service that sends `bytes` bytes to every connection, then closes.
pub async fn bulk_service(bytes: usize) -> ServiceConfig {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let chunk = vec![7u8; 64 * 1024];
                let mut left = bytes;
                while left > 0 {
                    let n = left.min(chunk.len());
                    if socket.write_all(&chunk[..n]).await.is_err() {
                        return;
                    }
                    left -= n;
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    service("bulk", addr)
}

pub fn service(id: &str, addr: SocketAddr) -> ServiceConfig {
    ServiceConfig {
        id: id.to_owned(),
        name: None,
        kind: "tcp".to_owned(),
        target: addr.to_string(),
    }
}

/// Sends `message` through a loopback forward and returns the echo.
pub async fn echo_via(addr: SocketAddr, message: &[u8]) -> Vec<u8> {
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(message).await.unwrap();
    socket.shutdown().await.unwrap();
    let mut echoed = Vec::new();
    within("echo", socket.read_to_end(&mut echoed))
        .await
        .unwrap();
    echoed
}

/// Dials a node and presents `grant` by hand, returning the node's answer.
pub async fn raw_hello(endpoint: &iroh::Endpoint, node: &NodeDial, grant: &str) -> NodeFrame {
    let id = EndpointId::from_bytes(node.endpoint_id.as_bytes()).unwrap();
    let mut addr = EndpointAddr::new(id);
    if let Some(url) = node.relay_url.as_deref() {
        addr = addr.with_relay_url(url.parse().unwrap());
    }
    for direct in &node.direct_addrs {
        addr = addr.with_ip_addr(direct.parse().unwrap());
    }
    let connection = within("dial", endpoint.connect(addr, wire::ALPN))
        .await
        .unwrap();
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    let hello = ClientFrame::Hello {
        grant: grant.to_owned(),
        version: "test".to_owned(),
        certificates: Vec::new(),
    };
    wire::write_frame(&mut send, &hello).await.unwrap();
    within("answer", wire::read_frame(&mut recv)).await.unwrap()
}
