//! The web console: absent unless configured, locked down when present, and
//! the administration views it reads.

#![allow(clippy::unwrap_used, clippy::panic)]

use palveni_connect_proto::time::unix_now;
use palveni_connect_server::config::{ApiConfig, Config, RelaysConfig};
use palveni_connect_server::store::{settings, users};
use palveni_connect_server::{ConnectServer, auth, ops};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery";

fn config(dir: &tempfile::TempDir, admin: bool, web: bool) -> Config {
    Config {
        data_dir: dir.path().join("server"),
        api: ApiConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            admin,
            web,
            client_ip_header: None,
            trusted_proxies: Vec::new(),
        },
        relay: RelaysConfig::default(),
        identity_providers: Vec::new(),
        internal: None,
    }
}

async fn server(admin: bool, web: bool) -> (tempfile::TempDir, ConnectServer) {
    let dir = tempfile::tempdir().unwrap();
    let server = ConnectServer::start(config(&dir, admin, web))
        .await
        .unwrap();
    (dir, server)
}

/// Creates an account and returns a session token for it.
async fn session(server: &ConnectServer, name: &str, admin: bool) -> String {
    let hash = auth::hash_password(PASSWORD.to_owned()).await.unwrap();
    server
        .store()
        .call_blocking(|c| users::insert(c, name, &hash, admin, unix_now()))
        .unwrap();
    let reply: Value = reqwest::Client::new()
        .post(format!("{}/v1/auth/login", server.api_url()))
        .json(&json!({ "username": name, "password": PASSWORD }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    reply["token"].as_str().unwrap().to_owned()
}

/// Opens the web console for an hour, as the terminal console would.
fn open_web_console(server: &ConnectServer) {
    server
        .store()
        .call_blocking(|c| ops::web_console::open(c, None, 3600, unix_now()))
        .unwrap();
}

async fn get(server: &ConnectServer, path: &str, token: Option<&str>) -> reqwest::Response {
    let mut request = reqwest::Client::new().get(format!("{}{path}", server.api_url()));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn the_web_console_does_not_exist_by_default() {
    let (_dir, server) = server(true, false).await;
    for path in [
        "/admin",
        "/admin/",
        "/admin/app.js",
        "/admin/app.css",
        "/admin/icon.svg",
    ] {
        assert_eq!(get(&server, path, None).await.status(), 404, "{path}");
    }
    server.shutdown().await;
}

#[tokio::test]
async fn the_web_console_needs_the_admin_api() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        ConnectServer::start(config(&dir, false, true))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_web_console_follows_its_opening_hours() {
    let (_dir, server) = server(true, true).await;
    let root = session(&server, "root", true).await;
    let reachable = |server: &ConnectServer, root: &str| {
        let (url, root) = (server.api_url(), root.to_owned());
        async move {
            let client = reqwest::Client::new();
            let page = client.get(format!("{url}/admin")).send().await.unwrap();
            let api = client
                .get(format!("{url}/v1/admin/overview"))
                .bearer_auth(&root)
                .send()
                .await
                .unwrap();
            (page.status().as_u16(), api.status().as_u16())
        }
    };
    // Allowed by the configuration, but closed until the operator opens it:
    // the page and the administration API do not exist, even for root.
    assert_eq!(reachable(&server, &root).await, (404, 404));
    let anonymous = get(&server, "/v1/admin/overview", None).await;
    assert_eq!(anonymous.status(), 404, "no hint that it exists");
    open_web_console(&server);
    assert_eq!(reachable(&server, &root).await, (200, 200));
    // Closed early from the terminal console.
    server
        .store()
        .call_blocking(|c| ops::web_console::close(c, None, unix_now()))
        .unwrap();
    assert_eq!(reachable(&server, &root).await, (404, 404));
    // An opening that ran out closes by itself, and is recorded once.
    server
        .store()
        .call_blocking(|c| settings::set_web_console_until(c, Some(unix_now() - 1)))
        .unwrap();
    assert_eq!(reachable(&server, &root).await, (404, 404));
    let audit = server
        .store()
        .call_blocking(|c| {
            ops::web_console::expire(c, unix_now())?;
            palveni_connect_server::store::recent_audit(c, 10)
        })
        .unwrap();
    let actions: Vec<&str> = audit.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "web_console.expire",
            "web_console.close",
            "web_console.open"
        ]
    );
    // The API cannot open it: the setting is not part of a settings patch.
    open_web_console(&server);
    let patched = reqwest::Client::new()
        .patch(format!("{}/v1/admin/settings", server.api_url()))
        .bearer_auth(&root)
        .json(&json!({ "webConsoleUntil": unix_now() + 999_999 }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let until = server
        .store()
        .call_blocking(|c| settings::web_console_until(c))
        .unwrap()
        .unwrap();
    assert!(until <= unix_now() + 3600);
    server.shutdown().await;
}

#[tokio::test]
async fn when_on_it_is_served_locked_down() {
    let (_dir, server) = server(true, true).await;
    open_web_console(&server);
    let index = get(&server, "/admin", None).await;
    assert_eq!(index.status(), 200);
    let headers = index.headers().clone();
    let header = |name: &str| headers.get(name).unwrap().to_str().unwrap().to_owned();
    assert_eq!(
        header("content-security-policy"),
        palveni_connect_server::web::CONTENT_SECURITY_POLICY
    );
    assert!(header("content-type").starts_with("text/html"));
    assert_eq!(header("x-frame-options"), "DENY");
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert_eq!(header("referrer-policy"), "no-referrer");
    assert_eq!(header("cache-control"), "no-store");
    assert_eq!(header("cross-origin-opener-policy"), "same-origin");
    let html = index.text().await.unwrap();
    // No inline code: every script is loaded from this origin.
    assert_eq!(
        html.matches("<script").count(),
        html.matches("<script src=\"/admin/").count()
    );
    assert!(!html.contains("style="));

    let script = get(&server, "/admin/app.js", None).await;
    assert!(
        script.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    let script = script.text().await.unwrap();
    // Server data is only ever inserted as text.
    for forbidden in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
    ] {
        assert!(!script.contains(forbidden), "app.js uses {forbidden}");
    }
    assert_eq!(get(&server, "/admin/app.css", None).await.status(), 200);
    assert_eq!(get(&server, "/admin/icon.svg", None).await.status(), 200);
    server.shutdown().await;
}

#[tokio::test]
async fn administration_views_answer_administrators_only() {
    // Admin API off: the views do not exist, even for an administrator.
    let (_dir, closed) = server(false, false).await;
    let root = session(&closed, "root", true).await;
    for path in [
        "/v1/admin/overview",
        "/v1/admin/nodes",
        "/v1/admin/audit",
        "/v1/admin/channels",
    ] {
        assert_eq!(
            get(&closed, path, Some(&root)).await.status(),
            404,
            "{path}"
        );
    }
    closed.shutdown().await;

    let (_dir, server) = server(true, false).await;
    let root = session(&server, "root", true).await;
    let member = session(&server, "member", false).await;
    for path in [
        "/v1/admin/overview",
        "/v1/admin/nodes",
        "/v1/admin/audit",
        "/v1/admin/channels",
    ] {
        assert_eq!(get(&server, path, None).await.status(), 401, "{path}");
        assert_eq!(
            get(&server, path, Some(&member)).await.status(),
            403,
            "{path}"
        );
        assert_eq!(
            get(&server, path, Some(&root)).await.status(),
            200,
            "{path}"
        );
    }
    let overview: Value = get(&server, "/v1/admin/overview", Some(&root))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(overview["accounts"]["total"], 2);
    assert_eq!(overview["accounts"]["admins"], 1);
    assert_eq!(overview["nodes"]["total"], 0);
    assert_eq!(overview["settings"]["dataRelayEnabled"], false);
    assert!(overview["serverKey"].as_str().unwrap().len() == 64);
    let nodes: Value = get(&server, "/v1/admin/nodes", Some(&root))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(nodes, json!([]));
    let audit: Value = get(&server, "/v1/admin/audit?limit=100000", Some(&root))
        .await
        .json()
        .await
        .unwrap();
    assert!(audit.as_array().unwrap().len() <= palveni_connect_server::admin_api::MAX_AUDIT);
    server.shutdown().await;
}

/// Writes README screenshots of the demo mode when `PALVENI_WEB_SCREENSHOTS`
/// names a directory (needs a headless Chromium; see `PALVENI_CHROMIUM`).
#[tokio::test]
async fn screenshots_of_the_demo_when_asked() {
    let Some(dir) = std::env::var_os("PALVENI_WEB_SCREENSHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let chromium = std::env::var("PALVENI_CHROMIUM").unwrap_or_else(|_| {
        format!(
            "{}/.cache/ms-playwright/chromium_headless_shell-1148/chrome-linux/headless_shell",
            std::env::var("HOME").unwrap()
        )
    });
    let (_dir, server) = server(true, true).await;
    open_web_console(&server);
    let shots = [
        ("web-login", "#demo/login?theme=dark", (1440, 900)),
        ("web-overview", "#demo/overview?theme=dark", (1440, 1280)),
        (
            "web-overview-light",
            "#demo/overview?theme=light",
            (1440, 1280),
        ),
        ("web-accounts", "#demo/accounts?theme=dark", (1440, 760)),
        ("web-channels", "#demo/channels?theme=dark", (1440, 860)),
        ("web-edges", "#demo/edges?theme=dark", (1440, 700)),
        ("web-invite", "#demo/edges?theme=dark&token", (1440, 760)),
        ("web-settings", "#demo/settings?theme=dark", (1440, 860)),
        ("web-mobile", "#demo/overview?theme=dark", (390, 1300)),
    ];
    for (name, fragment, (width, height)) in shots {
        let output = dir.join(format!("{name}.png"));
        let (program, url) = (
            chromium.clone(),
            format!("{}/admin/{fragment}", server.api_url()),
        );
        let target = output.clone();
        // A blocking child process, off the runtime thread that serves the page.
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new(program)
                .args([
                    "--no-sandbox".to_owned(),
                    "--hide-scrollbars".to_owned(),
                    "--lang=en-US".to_owned(),
                    "--force-device-scale-factor=1".to_owned(),
                    "--virtual-time-budget=4000".to_owned(),
                    // Still pictures: no entrance animations.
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
    server.shutdown().await;
}
