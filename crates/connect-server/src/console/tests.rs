use palveni_connect_proto::api::{
    DeviceKind, DialInfo, EdgeRelay, RelayTier, ServiceInfo, ShareRequest,
};
use palveni_connect_proto::{SecretIdentity, ServiceScope};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::text::{ago, date};
use super::theme::{banner, banner_width, gradient};
use super::*;
use crate::store::{devices, edges};

fn service(id: &str, name: &str, kind: &str) -> ServiceInfo {
    ServiceInfo {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    }
}

/// A server with a few months of history: accounts, nodes, shares, edges.
fn sample_store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store
        .call_blocking(|c| {
            let now = unix_now();
            let day = 86_400;
            let mut people = Vec::new();
            for (name, admin, age) in [
                ("alice", true, 120),
                ("bob", false, 64),
                ("carol", false, 40),
                ("dave", false, 21),
                ("erin", false, 9),
                ("frank", false, 2),
            ] {
                people.push(users::insert(
                    c,
                    name,
                    "$argon2id$demo",
                    admin,
                    now - age * day,
                )?);
            }
            let allow = AdminUserPatch {
                data_relay_allowed: Some(true),
                ..AdminUserPatch::default()
            };
            ops::patch_user(c, None, &people[0].id, &allow, now - 30 * day)?;
            ops::patch_user(c, None, &people[3].id, &allow, now - 12 * day)?;
            let disable = AdminUserPatch {
                disabled: Some(true),
                ..AdminUserPatch::default()
            };
            ops::patch_user(c, None, &people[2].id, &disable, now - 3 * day)?;

            let mut seed = 10u8;
            let mut key = || {
                seed += 1;
                SecretIdentity::from_secret_bytes(&[seed; 32]).public()
            };
            let relay = DialInfo {
                relay_url: Some("https://hk1.relay.example.com/".into()),
                direct_addrs: Vec::new(),
            };
            let nodes = [
                (
                    0,
                    "home-nas",
                    vec![
                        service("navidrome", "Navidrome", "http"),
                        service("smb", "Music share", "smb"),
                        service("webdav", "WebDAV", "webdav"),
                    ],
                    20,
                ),
                (
                    0,
                    "studio-mini",
                    vec![service("jellyfin", "Jellyfin", "http")],
                    2 * day,
                ),
                (
                    1,
                    "bob-synology",
                    vec![
                        service("navidrome", "Navidrome", "http"),
                        service("audiostation", "Audio Station", "http"),
                    ],
                    35,
                ),
                (
                    3,
                    "dave-fnos",
                    vec![service("navidrome", "Navidrome", "http")],
                    8,
                ),
                (
                    4,
                    "erin-qnap",
                    vec![service("webdav", "WebDAV", "webdav")],
                    50,
                ),
            ];
            let mut first_node = None;
            for (owner, name, services, seen_ago) in nodes {
                let node = devices::insert(
                    c,
                    &people[owner].id,
                    DeviceKind::Node,
                    &key(),
                    name,
                    Some("linux-x86_64"),
                    None,
                    now - 20 * day,
                )?;
                devices::record_sync(c, &node.id, &relay, &services, now - seen_ago)?;
                first_node.get_or_insert(node.id);
            }
            for (owner, device) in [
                (0, "iPhone"),
                (0, "MacBook"),
                (1, "iPad"),
                (3, "Apple TV"),
                (4, "iPhone"),
                (5, "Pixel"),
            ] {
                devices::insert(
                    c,
                    &people[owner].id,
                    DeviceKind::Client,
                    &key(),
                    device,
                    Some("ios"),
                    None,
                    now - day,
                )?;
            }
            if let Some(node) = first_node {
                let share = ShareRequest {
                    username: "bob".into(),
                    services: ServiceScope::only(["navidrome"]),
                    expires_at: None,
                };
                ops::share_node(c, &people[0], &node, &share, now - 6 * day)?;
            }

            let relays = |host: &str| {
                vec![
                    EdgeRelay {
                        tier: RelayTier::Signal,
                        url: format!("https://{host}:3341/"),
                    },
                    EdgeRelay {
                        tier: RelayTier::Data,
                        url: format!("https://{host}:3351/"),
                    },
                ]
            };
            for (name, region, host, seen_ago) in [
                ("east-1", "east", "east1.relay.example.com", Some(6)),
                ("west-1", "west", "west1.relay.example.com", Some(3 * 3600)),
                ("south-1", "south", "", None),
            ] {
                let (_, token, _) = edges::invite(c, name, Some(region), now - 5 * day)?;
                if let Some(seen_ago) = seen_ago {
                    let (edge, _) =
                        edges::join(c, &token, &relays(host), "0.1.0", now - 5 * day + 600)?;
                    edges::heartbeat(c, &edge.id, "0.1.0", now - seen_ago)?;
                }
            }
            let on = SettingsPatch {
                data_relay_enabled: Some(true),
                ..SettingsPatch::default()
            };
            ops::update_settings(c, None, &on, now - 2 * day)?;
            Ok(())
        })
        .unwrap();
    store
}

fn app(lang: Lang) -> App {
    let mut app = App::new(
        sample_store(),
        "7aa95f00ab307937e2086d7a1f4e3c87".into(),
        lang,
    );
    app.refresh();
    app
}

fn modals(lang: Lang) -> Vec<Modal> {
    vec![
        Modal::Confirm {
            title: tr(lang, "Switch the data relay on?", "打开数据中转？").into(),
            message: tr(
                lang,
                "Accounts with an allowance will relay their traffic.",
                "有额度的账号将经由本服务器转发。",
            )
            .into(),
            action: Action::ToggleDataRelay,
            danger: false,
        },
        Modal::InviteEdge {
            name: "sg-1".into(),
            region: "sg".into(),
            focus: 1,
        },
        Modal::Token {
            edge: "sg-1".into(),
            token: "pcj_3tq2v6hYp0Jm7cR1kq8sXo4dZbN9uL5eWfGaTy2iHc".into(),
        },
    ]
}

/// Every page and dialog draws in both languages, in a roomy and a cramped
/// terminal, without panicking.
#[test]
fn every_page_and_dialog_draws() {
    for lang in [Lang::En, Lang::Zh] {
        let mut app = app(lang);
        assert!(app.snapshot.users.len() >= 6 && !app.snapshot.edges.is_empty());
        for (width, height) in [(120, 34), (60, 14), (24, 6)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for tab in TABS {
                app.tab = tab;
                terminal.draw(|frame| app.draw(frame)).unwrap();
            }
            for modal in modals(lang) {
                app.modal = Some(modal);
                terminal.draw(|frame| app.draw(frame)).unwrap();
            }
            app.modal = None;
        }
    }
}

#[test]
fn the_overview_shows_the_banner_and_live_counts() {
    let mut app = app(Lang::En);
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(screen.contains('▀') || screen.contains('█'), "banner drawn");
    assert!(screen.contains("HOME NODES"));
    assert!(screen.contains("east-1"));
    // 4 of 5 nodes synced recently.
    assert_eq!(app.snapshot.counts.nodes_online, 4);
}

#[test]
fn language_follows_the_locale() {
    assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Lang::Zh);
    assert_eq!(Lang::from_locale("en_US.UTF-8"), Lang::En);
    assert_eq!(Lang::from_locale("C.UTF-8"), Lang::En);
    assert_eq!(Lang::parse("zh-TW"), Some(Lang::Zh));
    assert_eq!(Lang::parse("EN"), Some(Lang::En));
    assert_eq!(Lang::parse("fr"), None);
}

#[test]
fn banner_and_gradient() {
    let lines = banner("PALVENI CONNECT");
    assert_eq!(lines.len(), 3);
    assert!(
        lines
            .iter()
            .all(|line| line.width() == banner_width("PALVENI CONNECT"))
    );
    assert_eq!(gradient(0, 10), ratatui::style::Color::Rgb(240, 163, 94));
    assert_eq!(gradient(9, 10), ratatui::style::Color::Rgb(123, 140, 222));
}

#[test]
fn dates_and_ages() {
    assert_eq!(date(0), "1970-01-01 00:00");
    assert_eq!(date(1_800_000_000), "2027-01-15 08:00");
    assert_eq!(date(951_782_400), "2000-02-29 00:00");
    assert_eq!(ago(Lang::Zh, 1000, 990), "刚刚");
    assert_eq!(ago(Lang::En, 10_000, 2_800), "2 h ago");
}

/// Writes the README pictures when `PALVENI_CONSOLE_SVG_DIR` is set.
#[test]
fn renders_svg_screenshots_when_asked() {
    let Some(dir) = std::env::var_os("PALVENI_CONSOLE_SVG_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (lang, suffix) in [(Lang::En, ""), (Lang::Zh, "-zh")] {
        let mut app = app(lang);
        let shots: [(&str, Tab, Option<Modal>, Option<usize>); 6] = [
            ("overview", Tab::Overview, None, None),
            ("accounts", Tab::Users, None, Some(0)),
            ("nodes", Tab::Nodes, None, Some(0)),
            ("edges", Tab::Edges, None, Some(0)),
            (
                "invite",
                Tab::Edges,
                modals(lang).into_iter().nth(2),
                Some(0),
            ),
            ("settings", Tab::Settings, None, Some(1)),
        ];
        for (name, tab, modal, selected) in shots {
            let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
            app.tab = tab;
            app.modal = modal;
            if let Some(selected) = selected {
                app.tables[tab.index()].select(Some(selected));
            }
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let picture =
                svg::buffer_to_svg(terminal.backend().buffer(), "palveni-connect console");
            std::fs::write(dir.join(format!("console-{name}{suffix}.svg")), picture).unwrap();
        }
    }
}
