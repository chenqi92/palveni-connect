//! The internal API for the operator's own systems, and the per-connection
//! limit of the data relay.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use palveni_connect_client::{ClientError, ConnectorOptions};
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::api::{
    AdminUserPatch, ChannelCreate, EdgeInvite, RelayTier, SettingsPatch,
};
use palveni_connect_proto::ticket::TicketClaims;
use palveni_connect_proto::time::unix_now;
use palveni_connect_server::config::{
    ApiConfig, Config, EdgeConfig, IdentityProvider, InternalConfig, RateLimit, RelayRate,
    RelaysConfig,
};
use palveni_connect_server::edge::EdgeServer;
use palveni_connect_server::store::recent_audit;
use palveni_connect_server::{ConnectServer, ops};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PROVIDER: &str = "palveni-site";

fn internal(allow: &[&str]) -> InternalConfig {
    InternalConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        allow: allow.iter().map(|range| range.parse().unwrap()).collect(),
    }
}

/// A site whose tickets never touch the relay mode, as recommended.
fn site_provider(key: &SecretIdentity) -> IdentityProvider {
    IdentityProvider {
        id: PROVIDER.into(),
        public_key: key.public(),
        issuer: None,
        audience: "palveni-connect".into(),
        allow_signup: true,
        relay_from_ticket: false,
        channel: Some("site".into()),
        app_channels: Default::default(),
    }
}

async fn start(
    internal: Option<InternalConfig>,
    providers: Vec<IdentityProvider>,
    relay: RelaysConfig,
) -> World {
    init_tracing();
    let dir = tempfile::tempdir().unwrap();
    let config = Config {
        data_dir: dir.path().join("server"),
        api: ApiConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            admin: false,
            web: false,
            client_ip_header: None,
            trusted_proxies: Vec::new(),
        },
        relay,
        identity_providers: providers,
        internal,
    };
    let server = ConnectServer::start(config).await.unwrap();
    World { dir, server }
}

/// Creates a service token as `palveni-connect internal-token create` does.
fn token(server: &ConnectServer, label: &str) -> String {
    server
        .store()
        .call_blocking(|c| ops::internal::create_token(c, label, unix_now()))
        .unwrap()
        .1
}

fn ticket(key: &SecretIdentity, subject: &str, jti: &str, relay: Option<bool>) -> String {
    let now = unix_now();
    TicketClaims {
        iss: PROVIDER.into(),
        aud: "palveni-connect".into(),
        sub: subject.into(),
        iat: now,
        exp: now + 300,
        jti: jti.into(),
        app: None,
        plan: None,
        tier: None,
        relay,
    }
    .sign(key, None)
    .unwrap()
}

/// The operator's website calling the internal API.
struct Site {
    base: String,
    token: String,
    client: reqwest::Client,
}

impl Site {
    fn new(server: &ConnectServer, token: &str) -> Self {
        Self {
            base: format!("http://{}", server.internal_addr().unwrap()),
            token: token.to_owned(),
            client: reqwest::Client::new(),
        }
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> (StatusCode, Value) {
        let response = request.send().await.unwrap();
        let status = response.status();
        let body = response.json().await.unwrap_or(Value::Null);
        (status, body)
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .request(method, path)
            .header("X-Palveni-Actor", "admin-42");
        if let Some(body) = body {
            request = request.json(&body);
        }
        self.send(request).await
    }
}

fn identity(subject: &str) -> String {
    format!("/internal/v1/identities/{PROVIDER}/{subject}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn there_is_no_internal_api_without_its_section() {
    let world = start(None, Vec::new(), RelaysConfig::default()).await;
    assert_eq!(world.server.internal_addr(), None);
    // Nor do its paths exist on the public API, whatever token comes along.
    let secret = token(&world.server, "palveni-site");
    for path in ["/internal/v1/stats", "/internal/v1/settings"] {
        let response = reqwest::Client::new()
            .get(format!("{}{path}", world.url()))
            .bearer_auth(&secret)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn addresses_outside_the_allow_list_get_nothing() {
    // Listening on loopback, but only a private range elsewhere is allowed.
    let world = start(
        Some(internal(&["10.0.0.0/24"])),
        Vec::new(),
        RelaysConfig::default(),
    )
    .await;
    let addr = world.server.internal_addr().unwrap();
    let secret = token(&world.server, "palveni-site");
    // The connection is reset before a byte of it is read: no answer at all
    // (on loopback the reset may even beat the end of the handshake).
    if let Ok(mut socket) = tokio::net::TcpStream::connect(addr).await {
        let request = format!(
            "GET /internal/v1/stats HTTP/1.1\r\nHost: {addr}\r\n\
             Authorization: Bearer {secret}\r\nX-Forwarded-For: 10.0.0.5\r\n\r\n"
        );
        let _ = socket.write_all(request.as_bytes()).await;
        let mut answer = Vec::new();
        let read = within("closed connection", socket.read_to_end(&mut answer)).await;
        assert!(read.is_err() || answer.is_empty(), "{answer:?}");
    }
    // An HTTP client sees a failed request, never a status.
    let attempt = reqwest::Client::new()
        .get(format!("http://{addr}/internal/v1/stats"))
        .bearer_auth(&secret)
        .header("X-Forwarded-For", "10.0.0.5")
        .send()
        .await;
    assert!(attempt.is_err(), "{attempt:?}");
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tokens_are_required_and_requests_are_checked() {
    let world = start(
        Some(internal(&["127.0.0.0/8"])),
        Vec::new(),
        RelaysConfig::default(),
    )
    .await;
    let secret = token(&world.server, "palveni-site");
    let site = Site::new(&world.server, &secret);

    // No token, a wrong one, or another kind of token: 401.
    let anonymous = Site::new(&world.server, "");
    for bearer in ["", "pci_not-a-token", "pcs_a-session-token"] {
        let caller = Site {
            token: bearer.to_owned(),
            ..Site::new(&world.server, "")
        };
        let (status, body) = caller.call(Method::GET, "/internal/v1/stats", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{bearer}");
        assert_eq!(body["error"], "unauthorized");
    }
    let response = anonymous
        .client
        .get(format!("{}/internal/v1/stats", anonymous.base))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // A valid token works; answers are JSON and never cached.
    let response = site
        .request(Method::GET, "/internal/v1/settings")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({ "dataRelayEnabled": false, "dataRelayOpenToAll": false })
    );

    // Browsers are turned away, token or not.
    let (status, _) = site
        .send(
            site.request(Method::GET, "/internal/v1/stats")
                .header("Origin", "https://palveni.com"),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let preflight = site
        .client
        .request(Method::OPTIONS, format!("{}/internal/v1/stats", site.base))
        .header("Origin", "https://palveni.com")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert!(!preflight.status().is_success());
    assert!(
        preflight
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    // JSON only, known fields only, the switch only, small bodies only.
    let (status, _) = site
        .send(
            site.request(Method::PATCH, "/internal/v1/settings")
                .header("Content-Type", "text/plain")
                .body(r#"{"dataRelayEnabled":true}"#),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for body in [
        json!({ "registration": "open" }),
        json!({ "webConsoleUntil": 4_000_000_000_u64 }),
        json!({ "dataRelayEnabled": "yes" }),
    ] {
        let (status, answer) = site
            .call(Method::PATCH, "/internal/v1/settings", Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(answer["error"], "invalid");
    }
    let huge = json!({ "dataRelayEnabled": true, "padding": "x".repeat(20 * 1024) });
    let (status, answer) = site
        .call(Method::PATCH, "/internal/v1/settings", Some(huge))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        answer["message"].as_str().unwrap().contains("length limit"),
        "{answer}"
    );
    let (status, body) = site
        .call(Method::DELETE, "/internal/v1/settings", None)
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(body["error"], "method_not_allowed");
    let (status, body) = site.call(Method::GET, "/internal/v1/nothing", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "not_found");
    // Only configured identity providers.
    let (status, body) = site
        .call(Method::GET, "/internal/v1/identities/elsewhere/42", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid");

    // A revoked token stops working at once.
    world
        .server
        .store()
        .call_blocking(|c| ops::internal::revoke_token(c, "palveni-site", unix_now()))
        .unwrap();
    let (status, _) = site.call(Method::GET, "/internal/v1/settings", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Parallel requests of a busy site all get through.
    let busy = Site::new(&world.server, &token(&world.server, "busy"));
    let mut parallel = tokio::task::JoinSet::new();
    for _ in 0..40 {
        let request = busy.request(Method::GET, "/internal/v1/stats");
        parallel.spawn(async move { request.send().await.unwrap().status() });
    }
    while let Some(status) = parallel.join_next().await {
        assert_eq!(status.unwrap(), StatusCode::OK);
    }
    // Each token has a request budget per minute.
    for _ in 40..palveni_connect_server::internal_api::REQUESTS_PER_MINUTE {
        let (status, _) = busy.call(Method::GET, "/internal/v1/settings", None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = busy.call(Method::GET, "/internal/v1/settings", None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"], "rate_limited");

    // An address that keeps presenting bad tokens waits, whatever it sends.
    let guesser = Site {
        token: "pci_guess".to_owned(),
        ..Site::new(&world.server, "")
    };
    let mut refused = 0;
    for _ in 0..40 {
        let (status, _) = guesser.call(Method::GET, "/internal/v1/stats", None).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            refused += 1;
        }
    }
    assert!(refused > 0);
    let patient = Site::new(&world.server, &token(&world.server, "patient"));
    let (status, _) = patient.call(Method::GET, "/internal/v1/stats", None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_site_provisions_looks_up_and_changes_accounts() {
    let provider_key = SecretIdentity::generate().unwrap();
    let world = start(
        Some(internal(&["127.0.0.0/8", "::1"])),
        vec![site_provider(&provider_key)],
        both_relays(),
    )
    .await;
    let store = world.server.store().clone();
    store
        .call_blocking(|c| {
            let request = ChannelCreate {
                name: "site".into(),
                note: None,
                data_relay: false,
                max_accounts: None,
            };
            ops::channels::create(c, None, &request, unix_now())
        })
        .unwrap();
    let site = Site::new(&world.server, &token(&world.server, "palveni-site"));

    // Nobody yet.
    let (status, body) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "not_found");

    // Provisioned ahead of the first sign-in: 201, then 200 for the same.
    let (status, created) = site.call(Method::PUT, &identity("42"), None).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let user_id = created["userId"].as_str().unwrap().to_owned();
    assert!(
        created["username"]
            .as_str()
            .unwrap()
            .starts_with("palveni-site-")
    );
    assert_eq!(created["provider"], PROVIDER);
    assert_eq!(created["subject"], "42");
    assert_eq!(created["channel"], "site");
    assert_eq!(created["dataRelayMode"], "inherit");
    assert_eq!(created["dataRelayEffective"], false);
    assert_eq!(created["disabled"], false);
    assert_eq!(created["lastSignInAt"], Value::Null);
    assert_eq!(created["devices"], json!([]));
    assert_eq!(created["nodes"], json!([]));
    let (status, again) = site.call(Method::PUT, &identity("42"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again, created);

    // The data relay granted from the site, before the person signs in.
    let (status, granted) = site
        .call(
            Method::PATCH,
            &identity("42"),
            Some(json!({ "dataRelayMode": "on" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    assert_eq!(granted["dataRelayMode"], "on");
    assert_eq!(granted["dataRelayEffective"], false, "switch still off");
    let (status, switch) = site
        .call(
            Method::PATCH,
            "/internal/v1/settings",
            Some(json!({ "dataRelayEnabled": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switch["dataRelayEnabled"], true);
    let (_, looked_up) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(looked_up["dataRelayEffective"], true);
    let (status, _) = site
        .call(
            Method::PATCH,
            &identity("42"),
            Some(json!({ "dataRelayMode": "sometimes" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The person's first sign-in finds that account, and their ticket
    // leaves the mode alone (relay_from_ticket = false).
    let app = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let session = app
        .exchange(PROVIDER, &ticket(&provider_key, "42", "t1", Some(false)))
        .await
        .unwrap();
    assert_eq!(session.user.id, user_id);
    assert!(session.user.data_relay);
    let (_, signed_in) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(signed_in["dataRelayMode"], "on");
    assert!(signed_in["lastSignInAt"].as_u64().is_some());

    // Changes take effect like the consoles' do: the person's home node
    // moves to the data relay and back.
    let home = home_node(&world, &app, vec![echo_service().await]).await;
    let data_url = world.server.relays().data[0].url.clone();
    let signal_url = world.server.relays().signal[0].url.clone();
    home.wait_for("node homes on the data relay", |status| {
        status.home_relay.as_deref() == Some(data_url.as_str())
    })
    .await;
    let (_, with_node) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(with_node["nodes"][0]["name"], "home");
    assert_eq!(with_node["nodes"][0]["online"], true);
    assert_eq!(with_node["nodes"][0]["services"][0]["id"], "echo");
    let text = with_node.to_string();
    for leak in [
        "127.0.0.1",
        "endpoint",
        "relayUrl",
        "pcn_",
        "pcs_",
        &home.key.to_string(),
    ] {
        assert!(!text.contains(leak), "{leak} in {text}");
    }
    let (status, off) = site
        .call(
            Method::PATCH,
            &identity("42"),
            Some(json!({ "dataRelayMode": "off" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(off["dataRelayEffective"], false);
    home.wait_for("node back on the signal relay", |status| {
        status.home_relay.as_deref() == Some(signal_url.as_str())
    })
    .await;
    // A ticket that grants the relay does not lift the site's `off`.
    let other_device = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let session = other_device
        .exchange(PROVIDER, &ticket(&provider_key, "42", "t2", Some(true)))
        .await
        .unwrap();
    assert!(!session.user.data_relay);
    let (_, still_off) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(still_off["dataRelayMode"], "off");

    // Disabling from the site ends the sessions.
    let (status, disabled) = site
        .call(
            Method::PATCH,
            &identity("42"),
            Some(json!({ "disabled": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disabled["disabled"], true);
    assert!(app.me().await.is_err());

    // Live figures, as on the consoles' overview.
    let (status, stats) = site.call(Method::GET, "/internal/v1/stats", None).await;
    assert_eq!(status, StatusCode::OK, "{stats}");
    assert_eq!(stats["dataRelayEnabled"], true);
    assert_eq!(stats["accounts"]["total"], 1);
    assert_eq!(stats["nodes"]["total"], 1);
    let local = &stats["relays"][0];
    assert_eq!(local["kind"], "local");
    assert_eq!(local["online"], true);
    let tiers: Vec<&str> = local["tiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tier| tier["tier"].as_str().unwrap())
        .collect();
    assert_eq!(tiers, ["signal", "data"]);
    assert!(local["heartbeatAgeSecs"].as_u64().is_some());
    assert_eq!(local["version"], env!("CARGO_PKG_VERSION"));

    // Every change is in the audit log under the token and the site's user.
    let audit = store.call_blocking(|c| recent_audit(c, 100)).unwrap();
    for action in ["identity.provision", "user.patch", "settings.update"] {
        let entry = audit.iter().find(|entry| entry.action == action).unwrap();
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-42"),
            "{action}"
        );
    }
    home.node.shutdown().await;
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_site_removes_the_accounts_of_people_it_deleted() {
    let provider_key = SecretIdentity::generate().unwrap();
    let world = start(
        Some(internal(&["127.0.0.0/8", "::1"])),
        vec![site_provider(&provider_key)],
        both_relays(),
    )
    .await;
    let store = world.server.store().clone();
    store
        .call_blocking(|c| {
            let request = ChannelCreate {
                name: "site".into(),
                note: None,
                data_relay: false,
                max_accounts: None,
            };
            ops::channels::create(c, None, &request, unix_now())
        })
        .unwrap();
    let site = Site::new(&world.server, &token(&world.server, "palveni-site"));

    // Someone who signed up through the site, with a home node.
    let app = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let session = app
        .exchange(PROVIDER, &ticket(&provider_key, "42", "t1", None))
        .await
        .unwrap();
    let home = home_node(&world, &app, vec![echo_service().await]).await;
    // Someone registered here with a password, who linked the site later.
    let alice = world.user("alice", false).await;
    alice
        .link_identity(PROVIDER, &ticket(&provider_key, "43", "t2", None))
        .await
        .unwrap();

    // The site was the only way into the first account: it goes, and its
    // node stops serving.
    let (status, body) = site.call(Method::DELETE, &identity("42"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "provider": PROVIDER,
            "subject": "42",
            "userId": session.user.id,
            "removed": "account",
        })
    );
    assert!(matches!(app.me().await, Err(ClientError::Unauthorized)));
    home.wait_for("the deleted account's node stops serving", |status| {
        status.suspended && status.tunnels == 0
    })
    .await;
    let (status, _) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Asked again, as after an answer that got lost: nothing is left.
    let (status, body) = site.call(Method::DELETE, &identity("42"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "not_found");

    // Alice keeps her account and her password; only the link goes.
    let (status, body) = site.call(Method::DELETE, &identity("43"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["removed"], "link");
    assert_eq!(alice.me().await.unwrap().username, "alice");
    assert!(alice.identities().await.unwrap().is_empty());

    // Administrator accounts are changed on the server only.
    let root = world.user("root", true).await;
    root.link_identity(PROVIDER, &ticket(&provider_key, "44", "t3", None))
        .await
        .unwrap();
    let (status, body) = site.call(Method::DELETE, &identity("44"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");
    assert_eq!(root.identities().await.unwrap().len(), 1);

    // Both changes are in the audit log under the token and the site's user.
    let audit = store.call_blocking(|c| recent_audit(c, 100)).unwrap();
    for action in ["user.delete", "identity.unlink"] {
        let entry = audit.iter().find(|entry| entry.action == action).unwrap();
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-42"),
            "{action}"
        );
    }
    home.node.shutdown().await;
    world.server.shutdown().await;
}

/// The provider of the apps' own accounts: each app's new accounts join
/// its channel.
fn app_provider(key: &SecretIdentity) -> IdentityProvider {
    IdentityProvider {
        id: "primuse-ai".into(),
        public_key: key.public(),
        issuer: None,
        audience: "palveni-connect".into(),
        allow_signup: true,
        relay_from_ticket: false,
        channel: Some("primuse".into()),
        app_channels: [("viozi", "viozi"), ("lineby", "lineby")]
            .into_iter()
            .map(|(app, channel)| (app.to_owned(), channel.to_owned()))
            .collect(),
    }
}

fn app_ticket(key: &SecretIdentity, subject: &str, jti: &str, app: &str) -> String {
    let now = unix_now();
    TicketClaims {
        iss: "primuse-ai".into(),
        aud: "palveni-connect".into(),
        sub: subject.into(),
        iat: now,
        exp: now + 300,
        jti: jti.into(),
        app: Some(app.into()),
        plan: Some("basic".into()),
        tier: Some(0),
        relay: None,
    }
    .sign(key, None)
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_site_lists_changes_and_deletes_accounts_by_id() {
    let site_key = SecretIdentity::generate().unwrap();
    let app_key = SecretIdentity::generate().unwrap();
    let world = start(
        Some(internal(&["127.0.0.0/8", "::1"])),
        vec![site_provider(&site_key), app_provider(&app_key)],
        both_relays(),
    )
    .await;
    let store = world.server.store().clone();
    for name in ["site", "primuse", "viozi"] {
        store
            .call_blocking(|c| {
                let request = ChannelCreate {
                    name: name.into(),
                    note: None,
                    data_relay: false,
                    max_accounts: None,
                };
                ops::channels::create(c, None, &request, unix_now())
            })
            .unwrap();
    }
    let site = Site::new(&world.server, &token(&world.server, "palveni-site"));

    // People signing in from two apps, and one prepared by the site.
    let primuse_app = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let primuse = primuse_app
        .exchange(
            "primuse-ai",
            &app_ticket(&app_key, "acct-1", "t1", "primuse"),
        )
        .await
        .unwrap();
    let viozi_app = palveni_connect_client::ControlApi::new(&world.url()).unwrap();
    let viozi = viozi_app
        .exchange("primuse-ai", &app_ticket(&app_key, "acct-2", "t2", "viozi"))
        .await
        .unwrap();
    let home = home_node(&world, &viozi_app, vec![echo_service().await]).await;
    let (status, prepared) = site.call(Method::PUT, &identity("42"), None).await;
    assert_eq!(status, StatusCode::CREATED);
    // Not reachable from here: a password account of the server.
    let alice = world.user("alice", false).await;

    let (status, page) = site.call(Method::GET, "/internal/v1/accounts", None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["nextCursor"], Value::Null);
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{page}");
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&alice.me().await.unwrap().id.as_str()));
    let viozi_item = items
        .iter()
        .find(|item| item["id"] == viozi.user.id.as_str())
        .unwrap();
    let mut keys: Vec<&str> = viozi_item
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "channel",
            "createdAt",
            "dataRelayEffective",
            "dataRelayMode",
            "devices",
            "disabled",
            "id",
            "identities",
            "isAdmin",
            "lastSeenAt",
            "nodes",
            "username",
        ]
    );
    assert_eq!(viozi_item["username"], viozi.user.username.as_str());
    assert_eq!(viozi_item["channel"], "viozi");
    assert_eq!(viozi_item["dataRelayMode"], "inherit");
    assert_eq!(viozi_item["dataRelayEffective"], false);
    assert_eq!(viozi_item["disabled"], false);
    assert_eq!(viozi_item["isAdmin"], false);
    assert_eq!(viozi_item["nodes"], 1);
    assert_eq!(viozi_item["devices"], 0);
    assert!(viozi_item["lastSeenAt"].as_u64().is_some());
    assert!(viozi_item["createdAt"].as_u64().is_some());
    assert_eq!(
        viozi_item["identities"],
        json!([{ "provider": "primuse-ai", "subject": "acct-2" }])
    );
    let prepared_item = items
        .iter()
        .find(|item| item["id"] == prepared["userId"])
        .unwrap();
    assert_eq!(prepared_item["channel"], "site");
    assert_eq!(prepared_item["lastSeenAt"], Value::Null);

    // By channel, by text, a page at a time.
    let (_, by_channel) = site
        .call(Method::GET, "/internal/v1/accounts?channel=viozi", None)
        .await;
    assert_eq!(by_channel["items"].as_array().unwrap().len(), 1);
    assert_eq!(by_channel["items"][0]["id"], viozi.user.id.as_str());
    let (_, by_subject) = site
        .call(Method::GET, "/internal/v1/accounts?q=acct-1", None)
        .await;
    assert_eq!(by_subject["items"][0]["id"], primuse.user.id.as_str());
    let (status, first) = site
        .call(Method::GET, "/internal/v1/accounts?limit=2", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let cursor = first["nextCursor"].as_str().unwrap().to_owned();
    let (_, second) = site
        .call(
            Method::GET,
            &format!("/internal/v1/accounts?limit=2&cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["nextCursor"], Value::Null);
    for bad in [
        "?limit=0",
        "?limit=201",
        "?limit=many",
        "?cursor=nonsense",
        "?provider=primuse-ai",
    ] {
        let (status, body) = site
            .call(Method::GET, &format!("/internal/v1/accounts{bad}"), None)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
        assert_eq!(body["error"], "invalid", "{bad}");
    }
    // Answers need a token like everything else here.
    let stranger = Site {
        token: String::new(),
        ..Site::new(&world.server, "")
    };
    let (status, _) = stranger
        .call(Method::GET, "/internal/v1/accounts", None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // One account, changed by id like through its identity.
    let account = |id: &str| format!("/internal/v1/accounts/{id}");
    let (status, one) = site.call(Method::GET, &account(&viozi.user.id), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&one, viozi_item);
    let (status, granted) = site
        .call(
            Method::PATCH,
            &account(&viozi.user.id),
            Some(json!({ "dataRelayMode": "on" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    assert_eq!(granted["dataRelayMode"], "on");
    for body in [
        json!({ "dataRelayMode": "sometimes" }),
        json!({ "dataRelay": "on" }),
        json!({ "channel": "site" }),
    ] {
        let (status, answer) = site
            .call(Method::PATCH, &account(&viozi.user.id), Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(answer["error"], "invalid");
    }
    let (status, disabled) = site
        .call(
            Method::PATCH,
            &account(&primuse.user.id),
            Some(json!({ "disabled": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disabled["disabled"], true);
    assert!(primuse_app.me().await.is_err());
    let alice_id = alice.me().await.unwrap().id;
    for id in ["u_nobody", alice_id.as_str()] {
        for method in [Method::GET, Method::PATCH, Method::DELETE] {
            let body = (method == Method::PATCH).then(|| json!({ "disabled": true }));
            let (status, answer) = site.call(method.clone(), &account(id), body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {id}");
            assert_eq!(answer["error"], "not_found");
        }
    }
    assert!(alice.me().await.is_ok());

    // Administrators are listed, and changed on the server only.
    let root = world.user("root", true).await;
    root.link_identity(PROVIDER, &ticket(&site_key, "44", "t3", None))
        .await
        .unwrap();
    let root_id = root.me().await.unwrap().id;
    let (_, listed_root) = site.call(Method::GET, &account(&root_id), None).await;
    assert_eq!(listed_root["isAdmin"], true);
    let (status, body) = site
        .call(
            Method::PATCH,
            &account(&root_id),
            Some(json!({ "disabled": true })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");
    let (status, _) = site.call(Method::DELETE, &account(&root_id), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(root.me().await.is_ok());

    // Deleting takes the account and everything in it; its node stops.
    let (status, removal) = site
        .call(Method::DELETE, &account(&viozi.user.id), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{removal}");
    assert_eq!(
        removal,
        json!({
            "id": viozi.user.id,
            "username": viozi.user.username,
            "removed": "account",
        })
    );
    assert!(matches!(
        viozi_app.me().await,
        Err(ClientError::Unauthorized)
    ));
    home.wait_for("the deleted account's node stops serving", |status| {
        status.suspended && status.tunnels == 0
    })
    .await;
    let (status, _) = site
        .call(Method::DELETE, &account(&viozi.user.id), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = site.call(Method::GET, &identity("42"), None).await;
    assert_eq!(status, StatusCode::OK, "other accounts stay");

    // Every change is in the audit log under the token and the site's user.
    let audit = store.call_blocking(|c| recent_audit(c, 100)).unwrap();
    for action in ["user.patch", "user.delete"] {
        let entry = audit.iter().find(|entry| entry.action == action).unwrap();
        assert_eq!(
            entry.actor.as_deref(),
            Some("internal:palveni-site/admin-42"),
            "{action}"
        );
    }
    home.node.shutdown().await;
    world.server.shutdown().await;
}

async fn allow_data_relay(api: &palveni_connect_client::ControlApi, username: &str) {
    api.admin_update_settings(&SettingsPatch {
        data_relay_enabled: Some(true),
        ..SettingsPatch::default()
    })
    .await
    .unwrap();
    let user = api
        .admin_users()
        .await
        .unwrap()
        .into_iter()
        .find(|user| user.username == username)
        .unwrap();
    api.admin_update_user(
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
async fn the_data_relay_limits_each_connection() {
    // By default: 50 Mbit/s per connection on the data relay, the signal
    // relay's 8 KiB/s unchanged.
    let defaults = World::start(both_relays()).await;
    assert_eq!(
        defaults.server.relay_rate_limits(),
        [
            (
                RelayTier::Signal,
                Some(RateLimit {
                    bytes_per_second: 8 * 1024,
                    burst_bytes: 128 * 1024
                })
            ),
            (
                RelayTier::Data,
                Some(RateLimit {
                    bytes_per_second: 6_250_000,
                    burst_bytes: 25_000_000
                })
            ),
        ]
    );
    defaults.server.shutdown().await;

    // A low configured rate shows on a real transfer through the data relay.
    const RATE: u32 = 64 * 1024;
    let mut relays = both_relays();
    let data = relays.data.as_mut().unwrap();
    data.bytes_per_second = Some(RelayRate::BytesPerSecond(RATE));
    data.burst_bytes = Some(RATE);
    let world = World::start(relays).await;
    assert_eq!(
        world.server.relay_rate_limits()[1],
        (
            RelayTier::Data,
            Some(RateLimit {
                bytes_per_second: RATE,
                burst_bytes: RATE
            })
        )
    );
    let alice = world.user("alice", true).await;
    const BULK: usize = 256 * 1024;
    let home = home_node(&world, &alice, vec![bulk_service(BULK).await]).await;
    let phone = device(
        &alice,
        ConnectorOptions {
            relay_only: true,
            ..ConnectorOptions::default()
        },
    )
    .await;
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
    let started = Instant::now();
    let (_send, mut recv) = tunnel.open_stream("bulk").await.unwrap();
    let received = within("bulk download", recv.read_to_end(BULK + 1))
        .await
        .unwrap();
    let took = started.elapsed();
    assert_eq!(received.len(), BULK);
    // The node sends at most 64 KiB/s after its 64 KiB burst: three seconds
    // at least for 256 KiB (and overhead on top).
    assert!(took >= Duration::from_millis(2_500), "took {took:?}");
    tunnel.close();
    home.node.shutdown().await;

    // An edge's data relay takes the same setting.
    let join_token = world
        .server
        .store()
        .call_blocking(|c| {
            let invite = EdgeInvite {
                name: "east-1".into(),
                region: Some("east".into()),
            };
            ops::edges::invite(c, None, &invite, unix_now())
        })
        .unwrap()
        .join_token;
    let mut edge_data = fixed_relay();
    edge_data.bytes_per_second = Some(RelayRate::BytesPerSecond(2_500_000));
    let edge = EdgeServer::start_with(
        EdgeConfig {
            data_dir: world.dir.path().join("edge"),
            control_url: world.url(),
            relay: RelaysConfig {
                data: Some(edge_data),
                ..RelaysConfig::default()
            },
        },
        Some(join_token),
        Duration::from_millis(200),
    )
    .await
    .unwrap();
    assert_eq!(
        edge.rate_limits(),
        [(
            RelayTier::Data,
            Some(RateLimit {
                bytes_per_second: 2_500_000,
                burst_bytes: 10_000_000
            })
        )]
    );
    edge.shutdown().await;
    world.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn family_website_is_delegated_management_without_sign_in_or_ownership_transfer() {
    use palveni_connect_proto::ServiceScope;
    use palveni_connect_proto::api::ShareRequest;
    use palveni_connect_proto::family::{Approval, ClaimRequest, InviteKind, InviteRequest};
    let key = SecretIdentity::generate().unwrap();
    let world = start(
        Some(internal(&["127.0.0.1/32"])),
        vec![site_provider(&key)],
        both_relays(),
    )
    .await;
    let site = Site::new(&world.server, &token(&world.server, "website"));
    let path = format!("/internal/v1/family/{PROVIDER}/42");
    let other = format!("/internal/v1/family/{PROVIDER}/43");
    let owner = world.user("alice", false).await;
    let guest = world.user("bob", false).await;
    let phone = device(&guest, ConnectorOptions::default()).await;
    let home = home_node(&world, &owner, vec![echo_service().await]).await;
    let make = InviteRequest {
        kind: InviteKind::Web,
        node_id: None,
        services: vec![],
        access_until: None,
    };
    let code = owner.invite(&make).await.unwrap();
    let link = json!({"code":code.code,"displayName":"Alice"});
    let status = site
        .call(Method::POST, &format!("{path}/claim"), Some(link.clone()))
        .await
        .0;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        site.call(Method::POST, &format!("{other}/claim"), Some(link))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (status, before) = site.call(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["accounts"], json!([]));
    let approval = Approval { certificate: None };
    owner.approve_invite(&code.id, &approval).await.unwrap();
    let second = guest.invite(&make).await.unwrap();
    site.call(
        Method::POST,
        &format!("{path}/claim"),
        Some(json!({"code":second.code,"displayName":"Alice"})),
    )
    .await;
    guest.approve_invite(&second.id, &approval).await.unwrap();
    assert!(owner.identities().await.unwrap().is_empty());
    let view = site.call(Method::GET, &path, None).await.1;
    assert_eq!(view["accounts"].as_array().unwrap().len(), 2);
    let owner_id = owner.me().await.unwrap().id;
    let account = view["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == owner_id)
        .unwrap();
    assert_eq!(account["nodes"][0]["id"], home.id);
    assert_eq!(account["direct"], false);
    // A delegated manager must choose the owner and prove possession of
    // the complete code. Short LAN enrollment is never allowed on the web.
    let client = palveni_connect_node::control::ControlClient::new(&world.url()).unwrap();
    let challenge = client.enroll_challenge().await.unwrap().challenge;
    let nas = SecretIdentity::generate().unwrap();
    use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
    let started = client
        .enroll_start(&palveni_connect_proto::api::EnrollStart {
            endpoint_id: nas.public(),
            name: "second".into(),
            platform: None,
            signature: sign_proof(&nas, ProofPurpose::EnrollNode, &challenge),
            challenge,
        })
        .await
        .unwrap();
    let enroll = format!("{path}/{owner_id}/enroll");
    let short = started.user_code.chars().take(9).collect::<String>();
    assert_eq!(
        site.call(Method::POST, &enroll, Some(json!({"code":short})))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (status, added) = site
        .call(
            Method::POST,
            &enroll,
            Some(json!({"code":started.user_code})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        owner
            .nodes()
            .await
            .unwrap()
            .iter()
            .any(|node| node.id == added["id"])
    );
    assert!(guest.nodes().await.unwrap().is_empty());
    let payload = json!({"kind":"member","nodeId":home.id,"services":["echo"]});
    assert_eq!(
        site.call(
            Method::POST,
            &format!("{other}/{owner_id}/invites"),
            Some(payload.clone())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, invite) = site
        .call(
            Method::POST,
            &format!("{path}/{owner_id}/invites"),
            Some(payload),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    guest
        .claim_invite(&ClaimRequest {
            device_id: phone.id,
            code: invite["code"].as_str().unwrap().into(),
        })
        .await
        .unwrap();
    let invite_id = invite["id"].as_str().unwrap();
    let view = site.call(Method::GET, &path, None).await.1;
    let owner_view = view["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == owner_id)
        .unwrap();
    let item = &owner_view["invites"][0];
    assert_eq!(item["approvalMode"], "website");
    assert_eq!(
        item["deviceFingerprint"],
        palveni_connect_proto::lock::fingerprint(&phone.identity.public())
    );
    assert!(item["deviceKey"].is_null());
    assert!(item["deviceName"].is_string());
    assert!(owner.approve_invite(invite_id, &approval).await.is_err());
    for (prefix, want) in [
        (&other, StatusCode::NOT_FOUND),
        (&path, StatusCode::NO_CONTENT),
        (&path, StatusCode::NOT_FOUND),
    ] {
        let url = format!("{prefix}/{owner_id}/invites/{invite_id}/approve");
        assert_eq!(site.call(Method::POST, &url, Some(json!({}))).await.0, want);
    }
    let share = owner.family(None).await.unwrap().shares.remove(0);
    let guest_id = guest.me().await.unwrap().id;
    let view = site.call(Method::GET, &path, None).await.1;
    let received = |id: &str| {
        &view["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()["received"]
    };
    assert_eq!(received(&owner_id), &json!([]));
    assert_eq!(
        received(&guest_id),
        &json!([{
            "id":share.id, "ownerName":"alice", "nodeName":"home", "services":["echo"]
        }])
    );
    assert_eq!(
        site.call(
            Method::DELETE,
            &format!("{other}/{owner_id}/shares/{}", share.id),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        site.call(
            Method::DELETE,
            &format!("{path}/{guest_id}/shares/{}", share.id),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert!(guest.nodes().await.unwrap().is_empty());
    assert!(owner.family(None).await.unwrap().shares.is_empty());
    let share = owner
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
    assert_eq!(
        site.call(
            Method::DELETE,
            &format!("{path}/{owner_id}/shares/{}", share.id),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert!(guest.nodes().await.unwrap().is_empty());
    guest.unlink_website().await.unwrap();
    assert!(!guest.family(None).await.unwrap().web_linked);
    assert_eq!(
        site.call(Method::DELETE, &identity("42"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        site.call(Method::GET, &path, None).await.1["accounts"],
        json!([])
    );
    assert_eq!(owner.nodes().await.unwrap().len(), 2);
    assert!(!owner.family(None).await.unwrap().web_linked);
    phone.connector.close().await;
    home.node.shutdown().await;
    world.server.shutdown().await;
}
