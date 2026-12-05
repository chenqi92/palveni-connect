//! `palveni-connect console`: the operator's terminal interface.
//!
//! It runs on the server itself (over SSH) and works on the database
//! directly, so administering the server needs no network endpoint at all:
//! there is no web front end whose bugs could let anyone in. Changes reach a
//! running server at its next relay check (within 15 seconds) and edges
//! within one heartbeat. Where the configuration allows the web console, it
//! is opened here for an hour or four, and closes by itself.

mod channels;
mod draw;
mod relays;

use palveni_connect_ui::theme;
pub use palveni_connect_ui::{svg, text};

use std::time::{Duration, Instant};

use palveni_connect_proto::api::{
    AdminUserPatch, ChannelView, DataRelayMode, EdgeInvite, EdgePatch, EdgeView, InviteView,
    RegistrationMode, Settings, SettingsPatch,
};
use palveni_connect_proto::time::unix_now;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::TableState;

use crate::error::{Error, Result};
use crate::ops;
use crate::store::relay_status::{self, RelayStatus};
use crate::store::users::{self, User};
use crate::store::views::{self, AuditRow, Counts, NodeRow};
use crate::store::{Store, settings};
pub use text::Lang;
use text::tr;

const REFRESH_EVERY: Duration = Duration::from_secs(2);
const AUDIT_ROWS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Users,
    Channels,
    Nodes,
    Edges,
    Settings,
    Audit,
}

const TABS: [Tab; 7] = [
    Tab::Overview,
    Tab::Users,
    Tab::Channels,
    Tab::Nodes,
    Tab::Edges,
    Tab::Settings,
    Tab::Audit,
];

impl Tab {
    fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Overview => tr(lang, "Overview", "概览"),
            Self::Users => tr(lang, "Accounts", "账号"),
            Self::Channels => tr(lang, "Channels", "渠道"),
            Self::Nodes => tr(lang, "Nodes", "节点"),
            Self::Edges => tr(lang, "Edge relays", "边缘中转"),
            Self::Settings => tr(lang, "Settings", "设置"),
            Self::Audit => tr(lang, "Audit", "审计"),
        }
    }

    fn index(self) -> usize {
        TABS.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

#[derive(Default)]
struct Snapshot {
    settings: Option<Settings>,
    counts: Counts,
    users: Vec<User>,
    channels: Vec<ChannelView>,
    /// The invites of each channel, in the order of `channels`.
    invites: Vec<Vec<InviteView>>,
    nodes: Vec<NodeRow>,
    edges: Vec<EdgeView>,
    audit: Vec<AuditRow>,
    /// Nodes that synced at or after this time are online.
    online_since: u64,
    /// The running server's own relays, as it last recorded them.
    local: Option<RelayStatus>,
}

#[derive(Debug, Clone)]
enum Action {
    ToggleDisabled(String),
    ToggleAdmin(String),
    /// inherit, then on, then off.
    CycleRelayMode(String),
    ToggleChannelRelay(String),
    ToggleChannelSignup(String),
    ToggleChannelDisabled(String),
    RevokeInvite(String),
    ToggleEdge(String),
    RemoveEdge(String),
    ToggleRegistration,
    ToggleDataRelay,
    ToggleOpenToAll,
    /// Opens the web console for this many seconds.
    OpenWebConsole(u64),
    CloseWebConsole,
}

enum Modal {
    Confirm {
        title: String,
        message: String,
        action: Action,
        danger: bool,
    },
    InviteEdge {
        name: String,
        region: String,
        focus: usize,
    },
    /// The one-time join token of a freshly invited edge.
    Token { edge: String, token: String },
    /// A small form: a new channel or a new invite code.
    Form(channels::Form),
    /// A freshly created invite code, shown this once.
    InviteCode {
        channel: String,
        code: String,
        limits: String,
    },
    /// Open the web console for 1 or 4 hours, or close it.
    WebConsole { choice: usize },
}

/// The choices of [`Modal::WebConsole`], in order.
const WEB_CONSOLE_CHOICES: [Option<u64>; 3] = [Some(3600), Some(4 * 3600), None];

struct App {
    store: Store,
    server_key: String,
    lang: Lang,
    /// The configuration allows the web console (`[api] admin` and `web`).
    web_allowed: bool,
    tab: Tab,
    tables: [TableState; 7],
    /// The selected channel's invites, and whether the arrows move in them.
    invite_table: TableState,
    invite_focus: bool,
    snapshot: Snapshot,
    modal: Option<Modal>,
    status: Option<(String, bool, Instant)>,
    quit: bool,
}

/// Runs the console until the operator quits, in the locale's language.
/// `web_allowed`: the configuration allows the web console.
pub fn run(store: Store, server_key: String, web_allowed: bool) -> anyhow::Result<()> {
    run_in(store, server_key, Lang::from_env(), web_allowed)
}

/// Runs the console in `lang`.
pub fn run_in(
    store: Store,
    server_key: String,
    lang: Lang,
    web_allowed: bool,
) -> anyhow::Result<()> {
    let mut terminal = ratatui::init();
    let mut app = App::new(store, server_key, lang);
    app.web_allowed = web_allowed;
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}

fn load(store: &Store) -> Result<Snapshot> {
    store.call_blocking(|c| {
        let now = unix_now();
        let online_since = now.saturating_sub(ops::ONLINE_WINDOW_SECS);
        let channels = ops::channels::list(c, now)?;
        let invites = channels
            .iter()
            .map(|channel| ops::channels::invites(c, &channel.id, now))
            .collect::<Result<Vec<_>>>()?;
        Ok(Snapshot {
            settings: Some(settings::load(c)?),
            counts: views::counts(c, online_since, now.saturating_sub(ops::ACTIVE_WINDOW_SECS))?,
            users: users::list(c)?,
            channels,
            invites,
            nodes: views::nodes(c)?,
            edges: ops::edges::list(c, now)?,
            audit: views::audit(c, AUDIT_ROWS)?,
            online_since,
            local: relay_status::get(c, relay_status::LOCAL)?,
        })
    })
}

impl App {
    fn new(store: Store, server_key: String, lang: Lang) -> Self {
        Self {
            store,
            server_key,
            lang,
            web_allowed: false,
            tab: Tab::Overview,
            tables: Default::default(),
            invite_table: TableState::default(),
            invite_focus: false,
            snapshot: Snapshot::default(),
            modal: None,
            status: None,
            quit: false,
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> anyhow::Result<()> {
        self.refresh();
        let mut refreshed = Instant::now();
        while !self.quit {
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(250))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.on_key(key);
            }
            if refreshed.elapsed() >= REFRESH_EVERY {
                self.refresh();
                refreshed = Instant::now();
            }
        }
        Ok(())
    }

    fn refresh(&mut self) {
        // Records an opening of the web console that ran out (the server
        // does the same; whoever comes first writes the audit entry).
        let _ = self
            .store
            .call_blocking(|c| ops::web_console::expire(c, unix_now()));
        match load(&self.store) {
            Ok(snapshot) => self.snapshot = snapshot,
            Err(error) => {
                let message = match self.lang {
                    Lang::En => format!("Cannot read the database: {error}"),
                    Lang::Zh => format!("读取数据库失败：{error}"),
                };
                self.say(message, false);
            }
        }
        let lengths = [
            0,
            self.snapshot.users.len(),
            self.snapshot.channels.len(),
            self.snapshot.nodes.len(),
            self.snapshot.edges.len(),
            4,
            self.snapshot.audit.len(),
        ];
        for (table, len) in self.tables.iter_mut().zip(lengths) {
            clamp(table, len);
        }
        let invites = self.selected_invites().len();
        clamp(&mut self.invite_table, invites);
        if invites == 0 {
            self.invite_focus = false;
        }
    }

    fn say(&mut self, message: String, ok: bool) {
        self.status = Some((message, ok, Instant::now()));
    }

    fn selected(&self) -> Option<usize> {
        self.tables[self.tab.index()].selected()
    }

    fn selected_user(&self) -> Option<&User> {
        self.selected().and_then(|i| self.snapshot.users.get(i))
    }

    fn selected_edge(&self) -> Option<&EdgeView> {
        self.selected().and_then(|i| self.snapshot.edges.get(i))
    }

    fn selected_channel(&self) -> Option<&ChannelView> {
        self.tables[Tab::Channels.index()]
            .selected()
            .and_then(|i| self.snapshot.channels.get(i))
    }

    fn selected_invites(&self) -> &[InviteView] {
        self.tables[Tab::Channels.index()]
            .selected()
            .and_then(|i| self.snapshot.invites.get(i))
            .map_or(&[], Vec::as_slice)
    }

    fn selected_invite(&self) -> Option<&InviteView> {
        self.invite_table
            .selected()
            .and_then(|i| self.selected_invites().get(i))
    }

    // ------------------------------------------------------------ keys

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if let Some(modal) = self.modal.take() {
            self.on_modal_key(modal, key);
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.tab = TABS[(self.tab.index() + 1) % TABS.len()];
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.tab = TABS[(self.tab.index() + TABS.len() - 1) % TABS.len()];
            }
            KeyCode::Char(digit @ '1'..='7') => {
                let index = usize::from(u8::try_from(digit).unwrap_or(b'1') - b'1');
                self.tab = TABS[index.min(TABS.len() - 1)];
            }
            KeyCode::Char('L') => {
                self.lang = match self.lang {
                    Lang::En => Lang::Zh,
                    Lang::Zh => Lang::En,
                };
            }
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(true),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(false),
            _ => self.on_tab_key(key.code),
        }
    }

    fn move_selection(&mut self, down: bool) {
        if self.tab == Tab::Channels && self.invite_focus {
            if down {
                self.invite_table.select_next();
            } else {
                self.invite_table.select_previous();
            }
            let invites = self.selected_invites().len();
            clamp(&mut self.invite_table, invites);
            return;
        }
        let table = &mut self.tables[self.tab.index()];
        let before = table.selected();
        if down {
            table.select_next();
        } else {
            table.select_previous();
        }
        if self.tab == Tab::Channels && self.tables[self.tab.index()].selected() != before {
            self.invite_table.select(None);
            let invites = self.selected_invites().len();
            clamp(&mut self.invite_table, invites);
        }
    }

    fn confirm(&mut self, title: String, message: String, action: Action, danger: bool) {
        self.modal = Some(Modal::Confirm {
            title,
            message,
            action,
            danger,
        });
    }

    fn on_tab_key(&mut self, code: KeyCode) {
        let lang = self.lang;
        match (self.tab, code) {
            (Tab::Users, KeyCode::Char('d')) => {
                if let Some(user) = self.selected_user() {
                    let (id, name, disabled) =
                        (user.id.clone(), user.username.clone(), user.disabled);
                    let (title, message) = match (lang, disabled) {
                        (Lang::En, true) => (format!("Enable {name}?"), "The account can sign in again.".to_owned()),
                        (Lang::En, false) => (
                            format!("Disable {name}?"),
                            "Ends its sign-ins and closes every tunnel to and from its devices and nodes, right away.".to_owned(),
                        ),
                        (Lang::Zh, true) => (format!("启用账号 {name}？"), "该账号可以重新登录。".to_owned()),
                        (Lang::Zh, false) => (
                            format!("停用账号 {name}？"),
                            "立即结束其登录，并关闭进出其设备和节点的全部隧道。".to_owned(),
                        ),
                    };
                    self.confirm(title, message, Action::ToggleDisabled(id), !disabled);
                }
            }
            (Tab::Users, KeyCode::Char('a')) => {
                if let Some(user) = self.selected_user() {
                    let (id, name, admin) = (user.id.clone(), user.username.clone(), user.is_admin);
                    let title = match (lang, admin) {
                        (Lang::En, true) => format!("Remove {name} as administrator?"),
                        (Lang::En, false) => format!("Make {name} an administrator?"),
                        (Lang::Zh, true) => format!("取消 {name} 的管理员身份？"),
                        (Lang::Zh, false) => format!("授予 {name} 管理员身份？"),
                    };
                    let message = tr(
                        lang,
                        "Administrators manage accounts, relays and settings.",
                        "管理员可以管理账号、中转和设置。",
                    )
                    .to_owned();
                    self.confirm(title, message, Action::ToggleAdmin(id), admin);
                }
            }
            (Tab::Users, KeyCode::Char('r')) => {
                if let Some(user) = self.selected_user() {
                    let action = Action::CycleRelayMode(user.id.clone());
                    self.apply(action);
                }
            }
            (Tab::Channels, code) => self.on_channels_key(code),
            (Tab::Edges, KeyCode::Char('i')) => {
                self.modal = Some(Modal::InviteEdge {
                    name: String::new(),
                    region: String::new(),
                    focus: 0,
                });
            }
            (Tab::Edges, KeyCode::Char('e')) => {
                if let Some(edge) = self.selected_edge() {
                    let action = Action::ToggleEdge(edge.id.clone());
                    self.apply(action);
                }
            }
            (Tab::Edges, KeyCode::Char('x')) => {
                if let Some(edge) = self.selected_edge() {
                    let (id, name) = (edge.id.clone(), edge.name.clone());
                    let title = match lang {
                        Lang::En => format!("Remove edge relay {name}?"),
                        Lang::Zh => format!("移除边缘中转 {name}？"),
                    };
                    let message = tr(
                        lang,
                        "Its token stops working at once; nodes move to other relays.",
                        "它的令牌立即作废，节点会转到其他中转。",
                    )
                    .to_owned();
                    self.confirm(title, message, Action::RemoveEdge(id), true);
                }
            }
            (Tab::Settings, KeyCode::Enter | KeyCode::Char(' ')) => match self.selected() {
                Some(0) => self.apply(Action::ToggleRegistration),
                Some(1) => {
                    let on = self
                        .snapshot
                        .settings
                        .as_ref()
                        .is_some_and(|s| s.data_relay_enabled);
                    let (title, message) = if on {
                        (
                            tr(lang, "Switch the data relay off?", "关闭数据中转？"),
                            tr(
                                lang,
                                "Tunnels relayed through it drop at once; only direct connections keep working.",
                                "正在经它传输的隧道会立即断开，只剩直连可用。",
                            ),
                        )
                    } else {
                        (
                            tr(lang, "Switch the data relay on?", "打开数据中转？"),
                            tr(
                                lang,
                                "Accounts with an allowance will relay their traffic through this server, using its bandwidth.",
                                "有额度的账号的流量将经由本服务器转发，消耗服务器带宽。",
                            ),
                        )
                    };
                    self.confirm(
                        title.to_owned(),
                        message.to_owned(),
                        Action::ToggleDataRelay,
                        !on,
                    );
                }
                Some(2) => self.apply(Action::ToggleOpenToAll),
                Some(3) if self.web_allowed => {
                    self.modal = Some(Modal::WebConsole { choice: 0 });
                }
                Some(3) => self.say(
                    tr(
                        lang,
                        "The web console is off in connect.toml: set admin = true and web = true under [api] and restart first.",
                        "网页控制台在 connect.toml 里是关闭的：先在 [api] 下设 admin = true 和 web = true 并重启服务。",
                    )
                    .to_owned(),
                    false,
                ),
                _ => {}
            },
            _ => {}
        }
    }

    fn on_modal_key(&mut self, modal: Modal, key: KeyEvent) {
        match modal {
            Modal::Token { .. } | Modal::InviteCode { .. } => {}
            Modal::Form(form) => self.on_form_key(form, key),
            Modal::WebConsole { mut choice } => {
                let count = WEB_CONSOLE_CHOICES.len();
                let chosen = match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => return,
                    KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                        choice = (choice + 1) % count;
                        None
                    }
                    KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => {
                        choice = (choice + count - 1) % count;
                        None
                    }
                    KeyCode::Char('1') => Some(0),
                    KeyCode::Char('4') => Some(1),
                    KeyCode::Char('c' | '0') => Some(2),
                    KeyCode::Enter | KeyCode::Char(' ') => Some(choice),
                    _ => None,
                };
                match chosen.and_then(|index| WEB_CONSOLE_CHOICES.get(index)) {
                    Some(Some(secs)) => self.apply(Action::OpenWebConsole(*secs)),
                    Some(None) => self.apply(Action::CloseWebConsole),
                    None => self.modal = Some(Modal::WebConsole { choice }),
                }
            }
            Modal::Confirm {
                title,
                message,
                action,
                danger,
            } => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.apply(action),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                _ => {
                    self.modal = Some(Modal::Confirm {
                        title,
                        message,
                        action,
                        danger,
                    });
                }
            },
            Modal::InviteEdge {
                mut name,
                mut region,
                mut focus,
            } => {
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Tab | KeyCode::Down | KeyCode::Up | KeyCode::BackTab => {
                        focus = 1 - focus;
                    }
                    KeyCode::Backspace => {
                        if focus == 0 {
                            name.pop();
                        } else {
                            region.pop();
                        }
                    }
                    KeyCode::Enter => {
                        self.invite_edge(name.trim(), region.trim());
                        return;
                    }
                    KeyCode::Char(c) if !c.is_control() => {
                        let field = if focus == 0 { &mut name } else { &mut region };
                        if field.chars().count() < 32 {
                            field.push(c);
                        }
                    }
                    _ => {}
                }
                self.modal = Some(Modal::InviteEdge {
                    name,
                    region,
                    focus,
                });
            }
        }
    }

    fn invite_edge(&mut self, name: &str, region: &str) {
        let request = EdgeInvite {
            name: name.to_owned(),
            region: (!region.is_empty()).then(|| region.to_owned()),
        };
        let now = unix_now();
        match self
            .store
            .call_blocking(|c| ops::edges::invite(c, None, &request, now))
        {
            Ok(reply) => {
                self.modal = Some(Modal::Token {
                    edge: name.to_owned(),
                    token: reply.join_token,
                });
                self.refresh();
            }
            Err(error) => {
                let message = match self.lang {
                    Lang::En => format!("Invitation failed: {error}"),
                    Lang::Zh => format!("邀请失败：{error}"),
                };
                self.say(message, false);
            }
        }
    }

    fn apply(&mut self, action: Action) {
        let now = unix_now();
        let lang = self.lang;
        let settings = self.snapshot.settings.clone();
        let result = self.store.call_blocking(|c| -> Result<String> {
            match &action {
                Action::ToggleDisabled(id)
                | Action::ToggleAdmin(id)
                | Action::CycleRelayMode(id) => {
                    let user = users::by_id(c, id)?.ok_or(Error::NotFound)?;
                    let patch = match action {
                        Action::ToggleDisabled(_) => AdminUserPatch {
                            disabled: Some(!user.disabled),
                            ..AdminUserPatch::default()
                        },
                        Action::ToggleAdmin(_) => AdminUserPatch {
                            is_admin: Some(!user.is_admin),
                            ..AdminUserPatch::default()
                        },
                        _ => AdminUserPatch {
                            data_relay_mode: Some(match user.data_relay_mode {
                                DataRelayMode::Inherit => DataRelayMode::On,
                                DataRelayMode::On => DataRelayMode::Off,
                                DataRelayMode::Off => DataRelayMode::Inherit,
                            }),
                            ..AdminUserPatch::default()
                        },
                    };
                    let after = ops::patch_user(c, None, id, &patch, now)?;
                    Ok(match lang {
                        Lang::En => format!(
                            "{}: {}, {}, data relay {}",
                            after.username,
                            if after.disabled { "disabled" } else { "active" },
                            if after.is_admin {
                                "administrator"
                            } else {
                                "member"
                            },
                            channels::mode_label(lang, &after),
                        ),
                        Lang::Zh => format!(
                            "{}：{}，{}，数据中转{}",
                            after.username,
                            if after.disabled {
                                "已停用"
                            } else {
                                "正常"
                            },
                            if after.is_admin {
                                "管理员"
                            } else {
                                "普通账号"
                            },
                            channels::mode_label(lang, &after),
                        ),
                    })
                }
                Action::ToggleChannelRelay(id)
                | Action::ToggleChannelSignup(id)
                | Action::ToggleChannelDisabled(id)
                | Action::RevokeInvite(id) => channels::apply(c, &action, id, lang, now),
                Action::ToggleEdge(id) => {
                    let edge = ops::edges::list(c, now)?
                        .into_iter()
                        .find(|edge| &edge.id == id)
                        .ok_or(Error::NotFound)?;
                    let patch = EdgePatch {
                        enabled: Some(!edge.enabled),
                    };
                    let after = ops::edges::patch(c, None, id, &patch, now)?;
                    Ok(match (lang, after.enabled) {
                        (Lang::En, true) => format!("{} enabled", after.name),
                        (Lang::En, false) => format!("{} disabled", after.name),
                        (Lang::Zh, true) => format!("{} 已启用", after.name),
                        (Lang::Zh, false) => format!("{} 已停用", after.name),
                    })
                }
                Action::RemoveEdge(id) => {
                    ops::edges::remove(c, None, id, now)?;
                    Ok(tr(lang, "Removed", "已移除").to_owned())
                }
                Action::ToggleRegistration | Action::ToggleDataRelay | Action::ToggleOpenToAll => {
                    let current = settings.clone().ok_or(Error::NotFound)?;
                    let patch = match action {
                        Action::ToggleRegistration => SettingsPatch {
                            registration: Some(match current.registration {
                                RegistrationMode::Open => RegistrationMode::Closed,
                                RegistrationMode::Closed => RegistrationMode::Open,
                            }),
                            ..SettingsPatch::default()
                        },
                        Action::ToggleDataRelay => SettingsPatch {
                            data_relay_enabled: Some(!current.data_relay_enabled),
                            ..SettingsPatch::default()
                        },
                        _ => SettingsPatch {
                            data_relay_open_to_all: Some(!current.data_relay_open_to_all),
                            ..SettingsPatch::default()
                        },
                    };
                    ops::update_settings(c, None, &patch, now)?;
                    Ok(tr(
                        lang,
                        "Saved. A running server applies it within 15 seconds.",
                        "设置已保存，运行中的服务在 15 秒内生效。",
                    )
                    .to_owned())
                }
                Action::OpenWebConsole(secs) => {
                    let until = ops::web_console::open(c, None, *secs, now)?;
                    let time = text::date(until);
                    Ok(match lang {
                        Lang::En => format!(
                            "Web console open until {time} UTC; it closes by itself. Reach it through an SSH tunnel."
                        ),
                        Lang::Zh => format!(
                            "网页控制台开放到 {time}（UTC），到点自动关闭。请通过 SSH 隧道访问。"
                        ),
                    })
                }
                Action::CloseWebConsole => {
                    ops::web_console::close(c, None, now)?;
                    Ok(tr(
                        lang,
                        "Web console closed: /admin and the administration API answer 404.",
                        "网页控制台已关闭：/admin 和管理接口一律返回 404。",
                    )
                    .to_owned())
                }
            }
        });
        match result {
            Ok(message) => self.say(message, true),
            Err(error) => self.say(error.to_string(), false),
        }
        self.refresh();
    }
}

/// Keeps a table's selection on a row that exists.
fn clamp(table: &mut TableState, len: usize) {
    match (table.selected(), len) {
        (_, 0) => table.select(None),
        (None, _) => table.select(Some(0)),
        (Some(selected), len) if selected >= len => table.select(Some(len - 1)),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
