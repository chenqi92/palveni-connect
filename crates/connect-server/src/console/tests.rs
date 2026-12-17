use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, DeviceKind, EdgeRelay, InviteCreate, InviteState, RelayTier,
    ServiceInfo, ShareRequest,
};
use palveni_connect_proto::{SecretIdentity, ServiceScope};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::channels::Form;
use super::text::{age, ago, date, duration};
use super::theme::{banner, banner_width, gradient};
use super::*;
use crate::store::relay_status::{self, RelayStatus};
use crate::store::{channels as channel_store, devices, edges};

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
                data_relay_mode: Some(DataRelayMode::On),
                ..AdminUserPatch::default()
            };
            ops::patch_user(c, None, &people[0].id, &allow, now - 30 * day)?;

            // Registration channels: early testers get the data relay,
            // friends do not (one of them is switched off by hand).
            for (name, note, relay, max, age) in [
                ("early-access", Some("First testers"), true, Some(50), 90),
                ("friends", Some("Friends and family"), false, Some(20), 70),
                ("partners", None, false, None, 30),
            ] {
                let request = ChannelCreate {
                    name: name.into(),
                    note: note.map(str::to_owned),
                    data_relay: relay,
                    max_accounts: max,
                };
                ops::channels::create(c, None, &request, now - age * day)?;
            }
            let disable_channel = ChannelPatch {
                disabled: Some(true),
                ..ChannelPatch::default()
            };
            ops::channels::patch(c, None, "partners", &disable_channel, now - 4 * day)?;
            for (person, channel) in [
                (3, "early-access"),
                (4, "early-access"),
                (1, "friends"),
                (5, "friends"),
            ] {
                let join = AdminUserPatch {
                    channel: Some(Some(channel.into())),
                    ..AdminUserPatch::default()
                };
                ops::patch_user(c, None, &people[person].id, &join, now - 10 * day)?;
            }
            let off = AdminUserPatch {
                data_relay_mode: Some(DataRelayMode::Off),
                ..AdminUserPatch::default()
            };
            ops::patch_user(c, None, &people[5].id, &off, now - day)?;
            for (channel, uses, max_uses, days, age, revoke) in [
                ("early-access", 3, Some(10), Some(30), 2, false),
                ("early-access", 5, Some(5), None, 40, false),
                ("early-access", 0, None, Some(30), 45, false),
                ("early-access", 1, Some(20), None, 60, true),
                ("friends", 2, None, None, 20, false),
            ] {
                let request = InviteCreate {
                    max_uses,
                    valid_days: days,
                };
                let created =
                    ops::channels::create_invite(c, None, channel, &request, now - age * day)?;
                for _ in 0..uses {
                    channel_store::use_invite(c, &created.invite.id, now - age * day + 60)?;
                }
                if revoke {
                    ops::channels::revoke_invite(c, None, &created.invite.id, now - 3 * day)?;
                }
            }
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
            let relay = Some("https://east1.relay.example.com/");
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
                devices::record_sync(c, &node.id, relay, None, &services, now - seen_ago)?;
                first_node.get_or_insert(node.id);
            }
            // Most of them were issued a grant a few minutes ago.
            for (owner, device, granted_ago) in [
                (0, "iPhone", Some(120)),
                (0, "MacBook", Some(3 * 3600)),
                (1, "iPad", Some(300)),
                (3, "Apple TV", Some(40)),
                (4, "iPhone", Some(600)),
                (5, "Pixel", None),
            ] {
                let device = devices::insert(
                    c,
                    &people[owner].id,
                    DeviceKind::Client,
                    &key(),
                    device,
                    Some("ios"),
                    None,
                    now - day,
                )?;
                if let Some(ago) = granted_ago {
                    devices::touch(c, &device.id, now - ago)?;
                }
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
            for (name, region, host, seen_ago, clients, rtt) in [
                (
                    "east-1",
                    "east",
                    "east1.relay.example.com",
                    Some(6),
                    (9, 2),
                    38,
                ),
                (
                    "west-1",
                    "west",
                    "west1.relay.example.com",
                    Some(3 * 3600),
                    (4, 0),
                    112,
                ),
                ("south-1", "south", "", None, (0, 0), 0),
            ] {
                let (_, token, _) = edges::invite(c, name, Some(region), now - 5 * day)?;
                if let Some(seen_ago) = seen_ago {
                    let (edge, _) =
                        edges::join(c, &token, &relays(host), "0.1.0", now - 5 * day + 600)?;
                    edges::heartbeat(c, &edge.id, "0.1.0", now - seen_ago)?;
                    relay_status::record(
                        c,
                        &RelayStatus {
                            source: edge.id,
                            version: Some("0.1.0".into()),
                            started_at: Some(now - 2 * day - 4 * 3600),
                            reported_at: now - seen_ago,
                            signal_clients: Some(clients.0),
                            data_clients: Some(clients.1),
                            control_rtt_ms: Some(rtt),
                        },
                    )?;
                }
            }
            // The control server's own relays, as the running server records them.
            relay_status::record(
                c,
                &RelayStatus {
                    source: relay_status::LOCAL.into(),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                    started_at: Some(now - 3 * day - 5 * 3600),
                    reported_at: now - 4,
                    signal_clients: Some(14),
                    data_clients: Some(3),
                    control_rtt_ms: None,
                },
            )?;
            let on = SettingsPatch {
                data_relay_enabled: Some(true),
                ..SettingsPatch::default()
            };
            ops::update_settings(c, None, &on, now - 2 * day)?;
            // The history above was written out of order; a real server
            // writes it as it happens.
            c.execute_batch(
                "CREATE TEMP TABLE history AS SELECT at, user_id, action, detail FROM audit
                    ORDER BY at, seq;
                 DELETE FROM audit;
                 INSERT INTO audit (at, user_id, action, detail)
                    SELECT at, user_id, action, detail FROM history ORDER BY rowid;
                 DROP TABLE history;",
            )?;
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
    app.web_allowed = true;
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
            name: "south-2".into(),
            region: "south".into(),
            focus: 1,
        },
        Modal::Token {
            edge: "south-2".into(),
            token: "pcj_3tq2v6hYp0Jm7cR1kq8sXo4dZbN9uL5eWfGaTy2iHc".into(),
        },
        Modal::Form({
            let mut form = Form::add_channel();
            form.fields[0].value = "spring-beta".into();
            form.fields[2].value = "100".into();
            form
        }),
        Modal::Form(Form::create_invite("early-access")),
        Modal::InviteCode {
            channel: "early-access".into(),
            code: "7QK2-M9XD-4TPA".into(),
            limits: tr(
                lang,
                "10 sign-ups  ·  valid 30 days",
                "可注册 10 次  ·  30 天内有效",
            )
            .into(),
        },
        Modal::WebConsole { choice: 1 },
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
            app.tab = Tab::Channels;
            app.invite_focus = true;
            terminal.draw(|frame| app.draw(frame)).unwrap();
            app.invite_focus = false;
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
    // 4 of 5 nodes synced recently; 4 of 6 app devices were issued a grant
    // within the window.
    assert_eq!(app.snapshot.counts.nodes_online, 4);
    assert_eq!(
        (
            app.snapshot.counts.clients_active,
            app.snapshot.counts.clients
        ),
        (4, 6)
    );
    // The relay panel: this server's clients and the edge's round trip.
    assert!(screen.contains("this server"));
    assert!(screen.contains("38 ms"));
    assert!(screen.contains("APP DEVICES"));
}

#[test]
fn the_edges_page_shows_live_figures_per_relay() {
    let mut app = app(Lang::En);
    app.tab = Tab::Edges;
    app.tables[Tab::Edges.index()].select(Some(0));
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    for text in [
        "14 clients",
        "3 clients",
        "running",
        "east-1",
        "38 ms",
        "2 d 4 h",
        "https://east1.relay.example.com:3341/",
    ] {
        assert!(screen.contains(text), "{text}");
    }
    // An edge that went quiet shows no stale client count or round trip.
    let west = app
        .snapshot
        .edges
        .iter()
        .find(|edge| edge.name == "west-1")
        .unwrap();
    assert!(!west.online);
    assert!(!screen.contains("112 ms"));
}

#[test]
fn the_web_console_opens_from_the_settings_page() {
    let mut app = app(Lang::En);
    app.tab = Tab::Settings;
    app.tables[Tab::Settings.index()].select(Some(3));
    // Enter opens the chooser; 4 opens it for four hours.
    press(&mut app, "\n");
    assert!(matches!(app.modal, Some(Modal::WebConsole { .. })));
    press(&mut app, "4");
    assert!(app.modal.is_none());
    let until = app.snapshot.settings.as_ref().unwrap().web_console_until;
    let now = unix_now();
    assert!(until.is_some_and(|until| until > now + 4 * 3600 - 60 && until <= now + 4 * 3600));
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(screen.contains("left"), "shows the time left");
    // Down to the last choice and close it.
    press(&mut app, "\njj\n");
    assert_eq!(
        app.snapshot.settings.as_ref().unwrap().web_console_until,
        None
    );
    // Not allowed by the configuration: it explains instead.
    app.web_allowed = false;
    press(&mut app, "\n");
    assert!(app.modal.is_none());
    let (message, ok, _) = app.status.clone().unwrap();
    assert!(!ok && message.contains("connect.toml"), "{message}");
    let audit = app
        .store
        .call_blocking(|c| crate::store::recent_audit(c, 5))
        .unwrap();
    assert_eq!(audit[0].action, "web_console.close");
    assert_eq!(audit[1].action, "web_console.open");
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
    assert_eq!(age(Lang::En, 1000, 992), "8 s ago");
    assert_eq!(age(Lang::Zh, 1000, 992), "8 秒前");
    assert_eq!(age(Lang::En, 10_000, 2_800), "2 h ago");
    assert_eq!(duration(Lang::En, 45), "45 s");
    assert_eq!(duration(Lang::En, 3600), "1 h");
    assert_eq!(duration(Lang::En, 3 * 3600 + 300), "3 h 5 min");
    assert_eq!(duration(Lang::Zh, 4 * 86_400 + 7200), "4 天 2 小时");
    assert_eq!(duration(Lang::Zh, 86_400), "1 天");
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
        let shots: [(&str, Tab, Option<Modal>, Option<usize>); 7] = [
            ("overview", Tab::Overview, None, None),
            ("accounts", Tab::Users, None, Some(0)),
            ("channels", Tab::Channels, None, Some(0)),
            ("nodes", Tab::Nodes, None, Some(0)),
            ("edges", Tab::Edges, None, Some(0)),
            (
                "invite",
                Tab::Edges,
                modals(lang).into_iter().nth(2),
                Some(0),
            ),
            ("settings", Tab::Settings, None, Some(3)),
        ];
        for (name, tab, modal, selected) in shots {
            let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
            if name == "settings" {
                // As it looks once the operator opened the web console for an hour.
                app.store
                    .call_blocking(|c| ops::web_console::open(c, None, 3600, unix_now()))
                    .unwrap();
                app.refresh();
            }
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

#[test]
fn the_channels_page_lists_channels_and_their_codes() {
    let mut app = app(Lang::En);
    let names: Vec<&str> = app
        .snapshot
        .channels
        .iter()
        .map(|channel| channel.name.as_str())
        .collect();
    assert_eq!(names, ["early-access", "friends", "partners"]);
    let early = &app.snapshot.channels[0];
    assert_eq!((early.accounts, early.active_invites), (2, 1));
    let states: Vec<InviteState> = app.snapshot.invites[0]
        .iter()
        .map(|invite| invite.state)
        .collect();
    assert_eq!(
        states,
        [
            InviteState::Active,
            InviteState::UsedUp,
            InviteState::Expired,
            InviteState::Revoked
        ]
    );
    app.tab = Tab::Channels;
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    for text in [
        "early-access",
        "First testers",
        "2 / 50",
        "used up",
        "revoked",
    ] {
        assert!(screen.contains(text), "{text}");
    }
    // Accounts show their channel and relay mode.
    app.tab = Tab::Users;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(screen.contains("friends") && screen.contains("inherit"));
}

fn press(app: &mut App, keys: &str) {
    for c in keys.chars() {
        let code = match c {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            c => KeyCode::Char(c),
        };
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

#[test]
fn channels_and_codes_are_managed_from_the_keyboard() {
    let mut app = app(Lang::Zh);
    app.tab = Tab::Channels;
    // A new channel with a limit, typed into the form.
    press(&mut app, "nspring-beta\t\t25\n");
    assert!(app.modal.is_none(), "{:?}", app.status);
    let created = app.selected_channel().unwrap().clone();
    assert_eq!(created.name, "spring-beta");
    assert_eq!(created.max_accounts, Some(25));
    // Letters are not accepted in a number field.
    press(&mut app, "i3x\tq7\n");
    let (code, channel) = match &app.modal {
        Some(Modal::InviteCode { code, channel, .. }) => (code.clone(), channel.clone()),
        _ => (String::new(), String::new()),
    };
    assert!(!code.is_empty(), "no code shown: {:?}", app.status);
    assert_eq!(channel, "spring-beta");
    assert!(channel_store::normalize_code(&code).is_some());
    let invite = app
        .store
        .call_blocking(|c| channel_store::invite_by_code(c, &code))
        .unwrap()
        .unwrap();
    assert_eq!(invite.max_uses, Some(3));
    assert!(invite.expires_at.is_some());
    press(&mut app, " ");
    assert!(app.modal.is_none());
    // Sign-up off and on, relay on after confirming.
    press(&mut app, "s");
    assert!(!app.selected_channel().unwrap().signup_enabled);
    press(&mut app, "s");
    press(&mut app, "ry");
    assert!(app.selected_channel().unwrap().data_relay);
    // Into the codes, revoke the new one after confirming.
    press(&mut app, "\nxy");
    assert_eq!(app.selected_invites()[0].state, InviteState::Revoked);
    // Back to the channels; disabling asks first and can be cancelled.
    press(&mut app, "\ndn");
    assert!(!app.selected_channel().unwrap().disabled);
    press(&mut app, "dy");
    assert!(app.selected_channel().unwrap().disabled);
    // The audit log has all of it, and never the code.
    let audit = app
        .store
        .call_blocking(|c| crate::store::recent_audit(c, 50))
        .unwrap();
    let bare = code.replace('-', "");
    assert!(
        audit
            .iter()
            .all(|entry| { !entry.detail.clone().unwrap_or_default().contains(&bare) })
    );
    for action in [
        "channel.create",
        "channel.invite.create",
        "channel.patch",
        "channel.invite.revoke",
    ] {
        assert!(audit.iter().any(|entry| entry.action == action), "{action}");
    }
}

#[test]
fn the_relay_key_cycles_an_accounts_mode() {
    let mut app = app(Lang::En);
    app.tab = Tab::Users;
    // bob: inherit, then on, off and inherit again.
    app.tables[Tab::Users.index()].select(Some(1));
    for expected in [
        DataRelayMode::On,
        DataRelayMode::Off,
        DataRelayMode::Inherit,
    ] {
        press(&mut app, "r");
        assert_eq!(app.selected_user().unwrap().data_relay_mode, expected);
    }
}
