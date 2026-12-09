//! The node's web page: who gets in, and from where.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use hyper::StatusCode;
use palveni_connect_node::config::NodeConfig;
use palveni_connect_node::host::{HostConfig, HostStatus, NodeHost};
use palveni_connect_node::logs::LogTail;
use palveni_connect_node::{web, webserver};
use palveni_connect_proto::SecretIdentity;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

struct Page {
    host: NodeHost,
    data_dir: PathBuf,
    stop: CancellationToken,
    _dir: tempfile::TempDir,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn short_tempdir(prefix: &str) -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        builder.tempdir_in("/tmp").unwrap()
    }
    #[cfg(not(unix))]
    {
        builder.tempdir().unwrap()
    }
}

async fn start(world: &World, web: &str, gateway: Option<&Path>) -> Page {
    let dir = short_tempdir("pw");
    let data_dir = dir.path().join("d");
    let config: NodeConfig = toml::from_str(&format!(
        "control_url = {:?}\ndata_dir = {:?}\n[web]\n{web}\n",
        world.url(),
        data_dir
    ))
    .unwrap();
    config.validate().unwrap();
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
    tokio::spawn(webserver::supervise(
        host.clone(),
        stop.clone(),
        gateway.is_some(),
    ));
    if let Some(socket) = gateway {
        tokio::spawn(webserver::serve_gateway(
            host.clone(),
            socket.to_owned(),
            "/app/palveninode".into(),
            stop.clone(),
        ));
    }
    let running = host.clone();
    let until = stop.clone();
    tokio::spawn(async move { running.run(until).await });
    Page {
        host,
        data_dir,
        stop,
        _dir: dir,
    }
}

async fn listening(host: &NodeHost) -> String {
    within("the page opens", async {
        loop {
            let status: HostStatus = host.status();
            if let Some(addr) = status.web.listening.first() {
                return format!("http://{addr}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_tcp_page_needs_a_setup_code_a_password_and_this_page() {
    let world = World::start(both_relays()).await;
    let page = start(&world, "enabled = true\nlisten = [\"127.0.0.1:0\"]", None).await;
    let base = listening(&page.host).await;
    let http = client();

    // The page itself, locked down.
    let index = http.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(index.status(), StatusCode::OK);
    let csp = index.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'"));
    assert!(index.text().await.unwrap().contains("app.js"));

    // Nothing about the node before signing in.
    let status = http.get(format!("{base}/v1/status")).send().await.unwrap();
    assert_eq!(status.status(), StatusCode::UNAUTHORIZED);
    let session: Value = http
        .get(format!("{base}/v1/session"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(session["setupRequired"], true);
    assert_eq!(session.as_object().unwrap().len(), 4);

    // A name a DNS rebinding attack would use is turned away.
    let rebound = http
        .get(format!("{base}/v1/session"))
        .header("host", "evil.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(rebound.status(), StatusCode::MISDIRECTED_REQUEST);

    // Changes need the page's own header.
    let (code, _) = web::issue_setup_code(&page.data_dir).unwrap();
    let body = json!({ "code": code, "password": "a long enough password" });
    let bare = http
        .post(format!("{base}/v1/setup"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(bare.status(), StatusCode::FORBIDDEN);
    let post = |path: &str| {
        http.post(format!("{base}{path}"))
            .header(webserver::REQUEST_HEADER, "1")
    };
    let wrong = post("/v1/setup")
        .json(&json!({ "code": "0000-0000-00", "password": "a long enough password" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let token: Value = post("/v1/setup")
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = token["token"].as_str().unwrap().to_owned();
    let bearer = format!("Bearer {token}");

    // Signed in: the node's status and services.
    within("the page reports its password", async {
        loop {
            let status: Value = http
                .get(format!("{base}/v1/status"))
                .header("authorization", &bearer)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if status["web"]["passwordSet"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let added = post("/v1/services")
        .header("authorization", &bearer)
        .json(&json!({ "name": "家里的音乐", "target": "127.0.0.1:4533" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::OK);
    // From another site: refused even with a valid token.
    let cross = post("/v1/services")
        .header("authorization", &bearer)
        .header("origin", "http://evil.example.com")
        .json(&json!({ "name": "x", "target": "127.0.0.1:1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross.status(), StatusCode::FORBIDDEN);
    // The page's own port on this machine is never a service.
    let port = base.rsplit_once(':').unwrap().1;
    let itself = post("/v1/services")
        .header("authorization", &bearer)
        .json(&json!({ "name": "管理页", "target": format!("127.0.0.1:{port}") }))
        .send()
        .await
        .unwrap();
    assert_eq!(itself.status(), StatusCode::BAD_REQUEST);

    // Local access only: the lock and the page's own switches.
    let lock = post("/v1/lock")
        .header("authorization", &bearer)
        .json(&json!({ "action": "reset" }))
        .send()
        .await
        .unwrap();
    assert_eq!(lock.status(), StatusCode::METHOD_NOT_ALLOWED);
    for path in ["/v1/web", "/v1/web/setup-code", "/v1/web/reset-password"] {
        let local = post(path)
            .header("authorization", &bearer)
            .json(&json!({ "openSecs": 3600 }))
            .send()
            .await
            .unwrap();
        assert_eq!(local.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // Wrong passwords: five per source, then a pause.
    for _ in 0..web::ATTEMPTS_PER_SOURCE {
        let attempt = post("/v1/session")
            .json(&json!({ "password": "not the password" }))
            .send()
            .await
            .unwrap();
        assert_eq!(attempt.status(), StatusCode::UNAUTHORIZED);
    }
    let blocked = post("/v1/session")
        .json(&json!({ "password": "a long enough password" }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);

    // A reset on this machine signs everyone out.
    web::reset_password(&page.data_dir).unwrap();
    let after = http
        .get(format!("{base}/v1/status"))
        .header("authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_page_opens_for_a_while_and_closes_again() {
    let world = World::start(both_relays()).await;
    let page = start(&world, "listen = [\"127.0.0.1:0\"]", None).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        page.host.status().web.listening.is_empty(),
        "off by default"
    );
    web::open_for(&page.data_dir, 3600).unwrap();
    let base = listening(&page.host).await;
    assert!(client().get(format!("{base}/")).send().await.is_ok());
    web::open_for(&page.data_dir, 0).unwrap();
    within("the page closes", async {
        while !page.host.status().web.listening.is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(client().get(format!("{base}/")).send().await.is_err());
}

/// One request on a Unix socket, as a NAS gateway would send it.
#[cfg(unix)]
async fn gateway_request(
    socket: &Path,
    method: &str,
    path: &str,
    admin: Option<&str>,
) -> (StatusCode, String, hyper::HeaderMap) {
    use http_body_util::{BodyExt as _, Full};
    use hyper::Request;
    use hyper::body::Bytes;
    use hyper_util::rt::TokioIo;
    let stream = tokio::net::UnixStream::connect(socket).await.unwrap();
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(connection);
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "nas.example.com:5666")
        .header("x-trim-username", "admin");
    if let Some(admin) = admin {
        request = request.header("x-trim-isadmin", admin);
    }
    if method != "GET" {
        request = request
            .header(webserver::REQUEST_HEADER, "1")
            .header("content-type", "application/json");
    }
    let body = if method == "GET" {
        Bytes::new()
    } else {
        Bytes::from_static(b"{}")
    };
    let response = sender
        .send_request(request.body(Full::new(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned(), headers)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nas_gateway_lets_administrators_in_without_a_password() {
    let world = World::start(both_relays()).await;
    let dir = short_tempdir("pg");
    let socket = dir.path().join("app.sock");
    let page = start(&world, "", Some(&socket)).await;
    within("the gateway socket", async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    // No TCP page: the gateway is the way in.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let view = page.host.status().web;
    assert!(view.listening.is_empty() && view.gateway);

    let (status, body, headers) =
        gateway_request(&socket, "GET", "/app/palveninode/v1/status", Some("true")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("\"nodeKey\""));
    assert!(
        headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'self'")
    );
    let (status, body, _) =
        gateway_request(&socket, "GET", "/app/palveninode/v1/session", Some("true")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"gateway\"") && body.contains("\"admin\""));
    for refused in [Some("false"), None] {
        let (status, _, _) =
            gateway_request(&socket, "GET", "/app/palveninode/v1/status", refused).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // The page at the bare prefix moves to the prefix with a slash, so its
    // relative links work.
    let (status, _, headers) =
        gateway_request(&socket, "GET", "/app/palveninode", Some("true")).await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(headers["location"], "/app/palveninode/");
    let (status, body, _) =
        gateway_request(&socket, "GET", "/app/palveninode/", Some("true")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("app.js"));
    // No password sign-in through the gateway, and no lock changes.
    let (status, _, _) =
        gateway_request(&socket, "POST", "/app/palveninode/v1/session", Some("true")).await;
    assert_ne!(status, StatusCode::OK);
    let (status, _, _) =
        gateway_request(&socket, "POST", "/app/palveninode/v1/lock", Some("true")).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

/// Writes README pictures of the page's demo mode when
/// `PALVENI_NODE_WEB_SCREENSHOTS` names a directory (needs a headless
/// Chromium; see `PALVENI_CHROMIUM`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screenshots_of_the_node_page_when_asked() {
    let Some(dir) = std::env::var_os("PALVENI_NODE_WEB_SCREENSHOTS") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let chromium = std::env::var("PALVENI_CHROMIUM").unwrap_or_else(|_| {
        format!(
            "{}/.cache/ms-playwright/chromium_headless_shell-1148/chrome-linux/headless_shell",
            std::env::var("HOME").unwrap()
        )
    });
    let world = World::start(both_relays()).await;
    let page = start(&world, "enabled = true\nlisten = [\"127.0.0.1:0\"]", None).await;
    let base = listening(&page.host).await;
    let shots = [
        (
            "node-web-overview",
            "#demo/overview?theme=dark",
            (1440, 1060),
        ),
        (
            "node-web-overview-light",
            "#demo/overview?theme=light",
            (1440, 1060),
        ),
        (
            "node-web-services",
            "#demo/services?theme=dark",
            (1440, 640),
        ),
        (
            "node-web-join",
            "#demo/account?theme=dark&code",
            (1440, 760),
        ),
        (
            "node-web-setup",
            "#demo/overview?theme=dark&setup",
            (1440, 860),
        ),
        ("node-web-mobile", "#demo/overview?theme=dark", (390, 1500)),
    ];
    for (name, fragment, (width, height)) in shots {
        let output = dir.join(format!("{name}.png"));
        let (program, url, target) = (
            chromium.clone(),
            format!("{base}/{fragment}"),
            output.clone(),
        );
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new(program)
                .args([
                    "--no-sandbox".to_owned(),
                    "--hide-scrollbars".to_owned(),
                    "--lang=en-US".to_owned(),
                    "--force-device-scale-factor=1".to_owned(),
                    "--virtual-time-budget=4000".to_owned(),
                    "--force-prefers-reduced-motion".to_owned(),
                    format!("--window-size={width},{height}"),
                    format!("--screenshot={}", target.display()),
                    url,
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
        })
        .await
        .unwrap()
        .unwrap();
        assert!(status.success(), "{name}");
        assert!(output.exists(), "{name}");
    }
}
