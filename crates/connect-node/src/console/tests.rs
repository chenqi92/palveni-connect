#![allow(clippy::unwrap_used, clippy::panic)]

use palveni_connect_ui::svg;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

use super::*;

fn app(backend: DemoBackend, lang: Lang) -> App {
    let mut app = App::new(Box::new(backend), lang);
    app.refresh();
    app
}

fn screen(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Wide characters take two cells; the test buffer leaves the second empty.
fn squeeze(text: &str) -> String {
    text.chars().filter(|c| *c != ' ').collect()
}

#[test]
fn the_overview_shows_state_relays_and_the_lock() {
    let mut app = app(DemoBackend::joined(), Lang::Zh);
    let shown = squeeze(&screen(&mut app));
    for expected in [
        "在线",
        "alice",
        "relay-east.example.net:3341",
        "18ms",
        "1把锁密钥",
        "家",
    ] {
        assert!(shown.contains(&squeeze(expected)), "{expected}\n{shown}");
    }
    let mut app = self::app(DemoBackend::joined(), Lang::En);
    let shown = screen(&mut app);
    assert!(shown.contains("online") && shown.contains("Relays"));
}

#[test]
fn services_are_added_renamed_and_removed_from_the_keyboard() {
    let mut app = app(DemoBackend::joined(), Lang::En);
    press(&mut app, KeyCode::Char('2'));
    assert!(squeeze(&screen(&mut app)).contains("家里的音乐"));

    // A target is needed: the form stays open with the reason.
    press(&mut app, KeyCode::Char('a'));
    type_text(&mut app, "照片");
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.modal, Some(Modal::Form(_))));
    assert!(!app.message.as_ref().unwrap().1);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "192.168.1.10:2342");
    press(&mut app, KeyCode::Enter);
    assert!(app.modal.is_none());
    let added = app
        .snapshot
        .as_ref()
        .unwrap()
        .services
        .last()
        .unwrap()
        .clone();
    assert_eq!((added.name.as_str(), added.id.as_str()), ("照片", "tcp"));

    // node.toml's services cannot be changed here.
    app.services.select(Some(0));
    press(&mut app, KeyCode::Char('r'));
    assert!(app.modal.is_none());
    assert!(app.message.as_ref().unwrap().0.contains("node.toml"));

    // Rename the second one, then remove it.
    app.services.select(Some(1));
    press(&mut app, KeyCode::Char('r'));
    for _ in 0..10 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "客厅的音乐");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.snapshot.as_ref().unwrap().services[1].name,
        "客厅的音乐"
    );
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Char('y'));
    assert!(
        !app.snapshot
            .as_ref()
            .unwrap()
            .services
            .iter()
            .any(|s| s.id == "subsonic")
    );
}

#[test]
fn found_services_open_a_filled_in_form() {
    let mut app = app(DemoBackend::joined(), Lang::Zh);
    press(&mut app, KeyCode::Char('2'));
    press(&mut app, KeyCode::Char('p'));
    let shown = squeeze(&screen(&mut app));
    assert!(
        shown.contains("Plex") && shown.contains("127.0.0.1:32400"),
        "{shown}"
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    match &app.modal {
        Some(Modal::Form(form)) => {
            assert_eq!(form.value(0), "Audiobookshelf");
            assert_eq!(form.value(1), "127.0.0.1:13378");
        }
        other => panic!("expected the add form, got {other:?}"),
    }
}

#[test]
fn a_waiting_node_shows_both_codes_and_joins_with_a_key() {
    let mut app = app(DemoBackend::waiting(), Lang::Zh);
    press(&mut app, KeyCode::Char('3'));
    let shown = squeeze(&screen(&mut app));
    assert!(shown.contains("KX7M-4QPD-9WTH-C3NB"), "{shown}");
    assert!(
        shown.contains(&squeeze("和节点在同一网络时：KX7M-4QPD")),
        "{shown}"
    );
    press(&mut app, KeyCode::Char('k'));
    type_text(&mut app, "pck_secret");
    // The key is not shown as typed.
    assert!(!screen(&mut app).contains("pck_secret"));
    press(&mut app, KeyCode::Enter);
    assert!(app.message.as_ref().unwrap().1);
}

#[test]
fn the_log_scrolls_and_filters() {
    let mut app = app(DemoBackend::joined(), Lang::En);
    press(&mut app, KeyCode::Char('4'));
    assert!(screen(&mut app).contains("service unreachable"));
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.visible_logs().len(), 1);
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.log_scroll, 1);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(app.log_scroll, 0);
    // Language and pages.
    press(&mut app, KeyCode::Char('L'));
    assert_eq!(app.lang, Lang::Zh);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.tab, Tab::Web);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.tab, Tab::Overview);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
}

#[test]
fn the_web_page_opens_for_a_while_and_hands_out_a_setup_code() {
    let mut app = app(DemoBackend::joined(), Lang::En);
    press(&mut app, KeyCode::Char('5'));
    assert!(screen(&mut app).contains("closed"));
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Enter);
    assert!(
        app.message.as_ref().unwrap().0.contains("60 minutes")
            || app.message.as_ref().unwrap().0.contains("59 minutes")
    );
    assert!(screen(&mut app).contains("127.0.0.1:7272"));
    press(&mut app, KeyCode::Char('s'));
    assert!(screen(&mut app).contains("7KQM-X2PD-HT"));
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('P'));
    press(&mut app, KeyCode::Char('y'));
    assert!(!app.snapshot.as_ref().unwrap().status.web.password_set);
    press(&mut app, KeyCode::Char('x'));
    assert!(
        app.snapshot
            .as_ref()
            .unwrap()
            .status
            .web
            .listening
            .is_empty()
    );
}

#[test]
fn overview_checks_and_applies_update_from_keyboard() {
    let mut app = app(DemoBackend::joined(), Lang::Zh);
    press(&mut app, KeyCode::Char('u'));
    assert!(matches!(app.modal, Some(Modal::Update(_))));
    let shown = squeeze(&screen(&mut app));
    assert!(shown.contains("v9.9.9"), "{shown}");
    press(&mut app, KeyCode::Char('y'));
    assert!(app.modal.is_none());
    assert_eq!(app.snapshot.as_ref().unwrap().status.version, "9.9.9");
}

/// Writes the README pictures when `PALVENI_PALN_SVG_DIR` is set.
#[test]
fn renders_svg_screenshots_when_asked() {
    let Some(dir) = std::env::var_os("PALVENI_PALN_SVG_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (lang, suffix) in [(Lang::En, ""), (Lang::Zh, "-zh")] {
        type Shot = (&'static str, fn() -> DemoBackend, Tab, Option<char>);
        let shots: [Shot; 6] = [
            ("overview", DemoBackend::joined, Tab::Overview, None),
            ("services", DemoBackend::joined, Tab::Services, None),
            ("probe", DemoBackend::joined, Tab::Services, Some('p')),
            ("join", DemoBackend::waiting, Tab::Account, None),
            ("log", DemoBackend::joined, Tab::Logs, None),
            ("web", DemoBackend::joined, Tab::Web, Some('s')),
        ];
        for (name, demo, tab, key) in shots {
            let mut app = app(demo(), lang);
            app.tab = tab;
            if tab == Tab::Services {
                app.services.select(Some(1));
            }
            if let Some(key) = key {
                press(&mut app, KeyCode::Char(key));
                app.message = None;
            }
            let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let picture = svg::buffer_to_svg(terminal.backend().buffer(), "paln");
            std::fs::write(dir.join(format!("paln-{name}{suffix}.svg")), picture).unwrap();
        }
    }
}
