//! `paln` (`palveni-node console`): the node's terminal console.
//!
//! It talks to the running node over its control socket; while the node
//! is stopped it works on the node's files instead (services, joining an
//! account). Same look and keys as the control server's console.

mod backend;
mod draw;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use backend::{Backend, DemoBackend, LiveBackend, Snapshot};
use palveni_connect_ui::text::{Lang, tr};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::TableState;

use crate::config::NodeConfig;
use crate::logs::LogLine;
use crate::probe::Found;
use crate::services::{NewService, ServicePatch, Source};
use crate::update::UpdateView;

const REFRESH_EVERY: Duration = Duration::from_secs(2);
const KEPT_LOG_LINES: usize = 2000;

pub struct ConsoleSetup {
    pub config_path: Option<PathBuf>,
    pub config: NodeConfig,
    /// `None` follows the locale.
    pub lang: Option<Lang>,
}

/// Runs the console until the user quits.
pub fn run(setup: ConsoleSetup) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let lang = setup.lang.unwrap_or_else(Lang::from_env);
    let backend = LiveBackend::new(runtime.handle().clone(), setup.config_path, setup.config);
    let mut app = App::new(Box::new(backend), lang);
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Services,
    Account,
    Logs,
    Web,
}

const TABS: [Tab; 5] = [
    Tab::Overview,
    Tab::Services,
    Tab::Account,
    Tab::Logs,
    Tab::Web,
];

impl Tab {
    fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Overview => tr(lang, "Overview", "概览"),
            Self::Services => tr(lang, "Services", "服务"),
            Self::Account => tr(lang, "Account", "账号"),
            Self::Logs => tr(lang, "Log", "日志"),
            Self::Web => tr(lang, "Web page", "网页"),
        }
    }

    fn index(self) -> usize {
        TABS.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

/// What a form is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FormKind {
    AddService,
    Rename(String),
    Edit(String),
    EnrollKey,
}

#[derive(Debug, Clone)]
struct Field {
    label: (&'static str, &'static str),
    value: String,
    secret: bool,
}

#[derive(Debug, Clone)]
struct Form {
    kind: FormKind,
    fields: Vec<Field>,
    focus: usize,
}

impl Form {
    fn field(label: (&'static str, &'static str), value: &str) -> Field {
        Field {
            label,
            value: value.to_owned(),
            secret: false,
        }
    }

    fn add_service(name: &str, target: &str, kind: &str) -> Self {
        Self {
            kind: FormKind::AddService,
            fields: vec![
                Self::field(("Name", "名称"), name),
                Self::field(("Target host:port", "目标 主机:端口"), target),
                Self::field(("Kind (optional)", "类型（可不填）"), kind),
            ],
            focus: 0,
        }
    }

    fn value(&self, index: usize) -> String {
        self.fields
            .get(index)
            .map(|field| field.value.trim().to_owned())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
enum Modal {
    Form(Form),
    ConfirmRemove {
        id: String,
        name: String,
    },
    /// Open the web page for 1 or 4 hours, or close it.
    WebOpen {
        choice: usize,
    },
    ConfirmResetPassword,
    /// A setup code, shown once.
    SetupCode {
        code: String,
        expires_at: u64,
    },
    Probe {
        found: Vec<Found>,
        selected: usize,
    },
    Update(UpdateView),
}

struct App {
    backend: Box<dyn Backend>,
    lang: Lang,
    tab: Tab,
    snapshot: Option<Snapshot>,
    services: TableState,
    logs: Vec<LogLine>,
    /// Lines up from the newest; 0 follows the log.
    log_scroll: usize,
    warnings_only: bool,
    modal: Option<Modal>,
    message: Option<(String, bool, Instant)>,
    quit: bool,
}

impl App {
    fn new(backend: Box<dyn Backend>, lang: Lang) -> Self {
        Self {
            backend,
            lang,
            tab: Tab::Overview,
            snapshot: None,
            services: TableState::default(),
            logs: Vec::new(),
            log_scroll: 0,
            warnings_only: false,
            modal: None,
            message: None,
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
        match self.backend.refresh() {
            Ok(snapshot) => {
                let count = snapshot.services.len();
                self.snapshot = Some(snapshot);
                clamp(&mut self.services, count);
            }
            Err(error) => self.say(error, false),
        }
        let after = self.logs.last().map_or(0, |line| line.seq);
        let mut fresh = self.backend.logs(after);
        if fresh.first().is_some_and(|line| line.seq <= after) {
            // The node restarted: its numbering began again.
            self.logs.clear();
        }
        self.logs.append(&mut fresh);
        let excess = self.logs.len().saturating_sub(KEPT_LOG_LINES);
        self.logs.drain(..excess);
    }

    fn say(&mut self, message: impl Into<String>, ok: bool) {
        self.message = Some((message.into(), ok, Instant::now()));
    }

    fn selected_service(&self) -> Option<&crate::services::ListedService> {
        let snapshot = self.snapshot.as_ref()?;
        self.services
            .selected()
            .and_then(|index| snapshot.services.get(index))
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
            KeyCode::Tab | KeyCode::Right => {
                self.tab = TABS[(self.tab.index() + 1) % TABS.len()];
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.tab = TABS[(self.tab.index() + TABS.len() - 1) % TABS.len()];
            }
            KeyCode::Char(c @ '1'..='5') => {
                let index = usize::from(c as u8 - b'1');
                self.tab = TABS[index];
            }
            KeyCode::Char('L') => {
                self.lang = match self.lang {
                    Lang::En => Lang::Zh,
                    Lang::Zh => Lang::En,
                };
            }
            _ => match self.tab {
                Tab::Services => self.on_services_key(key),
                Tab::Account => self.on_account_key(key),
                Tab::Logs => self.on_logs_key(key),
                Tab::Web => self.on_web_key(key),
                Tab::Overview => self.on_overview_key(key),
            },
        }
    }

    fn on_overview_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('u') {
            match self.backend.check_update() {
                Ok(view) => {
                    self.refresh();
                    if view.update_available {
                        self.modal = Some(Modal::Update(view));
                    } else if let Some(pending) = &view.pending_restart_version {
                        self.say(
                            match self.lang {
                                Lang::En => format!("Updated to v{pending}; restart pending."),
                                Lang::Zh => format!("已更新到 v{pending}，等待重启生效。"),
                            },
                            true,
                        );
                    } else {
                        self.say(
                            match self.lang {
                                Lang::En => format!("Up to date (v{}).", view.current_version),
                                Lang::Zh => format!("已是最新版本（v{}）。", view.current_version),
                            },
                            true,
                        );
                    }
                }
                Err(error) => self.say(error, false),
            }
        }
    }

    fn on_services_key(&mut self, key: KeyEvent) {
        let count = self.snapshot.as_ref().map_or(0, |s| s.services.len());
        let lang = self.lang;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => step(&mut self.services, count, -1),
            KeyCode::Down | KeyCode::Char('j') => step(&mut self.services, count, 1),
            KeyCode::Char('a') => self.modal = Some(Modal::Form(Form::add_service("", "", ""))),
            KeyCode::Char('p') => {
                self.say(tr(lang, "Looking on this machine…", "正在本机查找…"), true);
                match self.backend.probe() {
                    Ok(found) if found.is_empty() => self.say(
                        tr(
                            lang,
                            "Found no common services on this machine that are not added yet.",
                            "本机没有找到尚未添加的常见服务。",
                        ),
                        true,
                    ),
                    Ok(found) => self.modal = Some(Modal::Probe { found, selected: 0 }),
                    Err(error) => self.say(error, false),
                }
            }
            KeyCode::Char('r' | 'e' | 'd') => {
                let Some(service) = self.selected_service().cloned() else {
                    return;
                };
                if service.source == Source::Config {
                    self.say(
                        tr(
                            lang,
                            "This service is written in node.toml; change it there.",
                            "这个服务写在 node.toml 里，请改那个文件。",
                        ),
                        false,
                    );
                    return;
                }
                self.modal = Some(match key.code {
                    KeyCode::Char('r') => Modal::Form(Form {
                        kind: FormKind::Rename(service.id.clone()),
                        fields: vec![Form::field(("New name", "新名称"), &service.name)],
                        focus: 0,
                    }),
                    KeyCode::Char('e') => Modal::Form(Form {
                        kind: FormKind::Edit(service.id.clone()),
                        fields: vec![
                            Form::field(("Target host:port", "目标 主机:端口"), &service.target),
                            Form::field(("Kind", "类型"), &service.kind),
                        ],
                        focus: 0,
                    }),
                    _ => Modal::ConfirmRemove {
                        id: service.id.clone(),
                        name: service.name.clone(),
                    },
                });
            }
            _ => {}
        }
    }

    fn on_account_key(&mut self, key: KeyEvent) {
        let joined = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.status.account.is_some());
        match key.code {
            KeyCode::Char('c') if !joined => match self.backend.start_code() {
                Ok(()) => {
                    self.say(
                        tr(
                            self.lang,
                            "Asking the control server for a code…",
                            "正在向控制端申请代码…",
                        ),
                        true,
                    );
                    self.refresh();
                }
                Err(error) => self.say(error, false),
            },
            KeyCode::Char('x') if !joined => {
                self.backend.cancel_code();
                self.refresh();
            }
            KeyCode::Char('k') if !joined => {
                self.modal = Some(Modal::Form(Form {
                    kind: FormKind::EnrollKey,
                    fields: vec![Field {
                        label: ("Enrollment key (pck_…)", "加入密钥（pck_…）"),
                        value: String::new(),
                        secret: true,
                    }],
                    focus: 0,
                }));
            }
            _ => {}
        }
    }

    fn on_logs_key(&mut self, key: KeyEvent) {
        let shown = self.visible_logs().len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.log_scroll = (self.log_scroll + 1).min(shown.saturating_sub(1));
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.log_scroll = self.log_scroll.saturating_sub(1)
            }
            KeyCode::PageUp => {
                self.log_scroll = (self.log_scroll + 20).min(shown.saturating_sub(1))
            }
            KeyCode::PageDown => self.log_scroll = self.log_scroll.saturating_sub(20),
            KeyCode::End | KeyCode::Char('G') => self.log_scroll = 0,
            KeyCode::Char('w') => {
                self.warnings_only = !self.warnings_only;
                self.log_scroll = 0;
            }
            _ => {}
        }
    }

    fn on_web_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('o') => self.modal = Some(Modal::WebOpen { choice: 0 }),
            KeyCode::Char('x') => self.open_web(0),
            KeyCode::Char('s') => match self.backend.web_setup_code() {
                Ok((code, expires_at)) => self.modal = Some(Modal::SetupCode { code, expires_at }),
                Err(error) => self.say(error, false),
            },
            KeyCode::Char('P') => self.modal = Some(Modal::ConfirmResetPassword),
            _ => {}
        }
    }

    fn open_web(&mut self, secs: u64) {
        let lang = self.lang;
        match self.backend.web_open(secs) {
            Ok(Some(until)) => {
                let minutes = until.saturating_sub(palveni_connect_proto::time::unix_now()) / 60;
                self.say(
                    match lang {
                        Lang::En => format!(
                            "The web page is open for {minutes} minutes; it closes by itself."
                        ),
                        Lang::Zh => format!("网页已开放 {minutes} 分钟，到点自动关闭。"),
                    },
                    true,
                );
            }
            Ok(None) => self.say(tr(lang, "The web page is closed.", "网页已关闭。"), true),
            Err(error) => self.say(error, false),
        }
        self.refresh();
    }

    fn visible_logs(&self) -> Vec<&LogLine> {
        self.logs
            .iter()
            .filter(|line| {
                !self.warnings_only || line.line.contains("WARN") || line.line.contains("ERROR")
            })
            .collect()
    }

    fn on_modal_key(&mut self, modal: Modal, key: KeyEvent) {
        match modal {
            Modal::WebOpen { choice } => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::WebOpen {
                        choice: choice.saturating_sub(1),
                    });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal = Some(Modal::WebOpen {
                        choice: (choice + 1).min(2),
                    });
                }
                KeyCode::Char('1') => self.open_web(3600),
                KeyCode::Char('4') => self.open_web(4 * 3600),
                KeyCode::Char('c') => self.open_web(0),
                KeyCode::Enter => self.open_web([3600, 4 * 3600, 0][choice.min(2)]),
                _ => {}
            },
            Modal::ConfirmResetPassword => {
                if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter) {
                    match self.backend.web_reset_password() {
                        Ok(()) => self.say(
                            tr(
                                self.lang,
                                "Password forgotten; everyone signed out. The page asks for a setup code.",
                                "密码已清除，所有人已退出。网页会要求输入设置码。",
                            ),
                            true,
                        ),
                        Err(error) => self.say(error, false),
                    }
                    self.refresh();
                }
            }
            Modal::SetupCode { .. } => {}
            Modal::Update(view) => {
                if view.can_self_update
                    && matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
                {
                    match self.backend.apply_update() {
                        Ok(applied) => {
                            let ver = applied
                                .pending_restart_version
                                .or(applied.latest_version)
                                .unwrap_or(applied.current_version);
                            self.say(
                                match self.lang {
                                    Lang::En => format!("Updated to v{ver}; restarting service…"),
                                    Lang::Zh => format!("已更新到 v{ver}，正在重启服务…"),
                                },
                                true,
                            );
                            self.refresh();
                        }
                        Err(error) => self.say(error, false),
                    }
                }
            }
            Modal::ConfirmRemove { id, name } => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => match self.backend.remove(&id) {
                    Ok(_) => {
                        self.say(
                            match self.lang {
                                Lang::En => format!("Removed {name}; streams to it end."),
                                Lang::Zh => format!("已删除「{name}」，正在用它的连接已断开。"),
                            },
                            true,
                        );
                        self.refresh();
                    }
                    Err(error) => self.say(error, false),
                },
                _ => {}
            },
            Modal::Probe { found, selected } => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::Probe {
                        selected: selected.saturating_sub(1),
                        found,
                    });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let last = found.len().saturating_sub(1);
                    self.modal = Some(Modal::Probe {
                        selected: (selected + 1).min(last),
                        found,
                    });
                }
                KeyCode::Enter => {
                    if let Some(service) = found.get(selected) {
                        // Let the user name it before adding.
                        self.modal = Some(Modal::Form(Form::add_service(
                            &service.name,
                            &service.target,
                            &service.kind,
                        )));
                    }
                }
                _ => {}
            },
            Modal::Form(mut form) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Tab | KeyCode::Down => {
                    form.focus = (form.focus + 1) % form.fields.len();
                    self.modal = Some(Modal::Form(form));
                }
                KeyCode::BackTab | KeyCode::Up => {
                    form.focus = (form.focus + form.fields.len() - 1) % form.fields.len();
                    self.modal = Some(Modal::Form(form));
                }
                KeyCode::Backspace => {
                    if let Some(field) = form.fields.get_mut(form.focus) {
                        field.value.pop();
                    }
                    self.modal = Some(Modal::Form(form));
                }
                KeyCode::Enter => self.submit(form),
                KeyCode::Char(c) => {
                    if let Some(field) = form.fields.get_mut(form.focus)
                        && field.value.chars().count() < 256
                    {
                        field.value.push(c);
                    }
                    self.modal = Some(Modal::Form(form));
                }
                _ => self.modal = Some(Modal::Form(form)),
            },
        }
    }

    /// Sends a form; on a refusal the form stays open with the reason.
    fn submit(&mut self, form: Form) {
        let lang = self.lang;
        let result = match &form.kind {
            FormKind::AddService => {
                let kind = form.value(2);
                self.backend
                    .add(NewService {
                        name: form.value(0),
                        target: form.value(1),
                        kind: (!kind.is_empty()).then_some(kind),
                        id: None,
                    })
                    .map(|id| match lang {
                        Lang::En => format!("Added, id {id}. Apps see it within seconds."),
                        Lang::Zh => format!("已添加，id 为 {id}。App 几秒内就能看到。"),
                    })
            }
            FormKind::Rename(id) => self
                .backend
                .update(
                    id,
                    ServicePatch {
                        name: Some(form.value(0)),
                        ..ServicePatch::default()
                    },
                )
                .map(|_| {
                    tr(
                        lang,
                        "Renamed; its id and shares stay.",
                        "已改名；id 和分享不变。",
                    )
                    .to_owned()
                }),
            FormKind::Edit(id) => self
                .backend
                .update(
                    id,
                    ServicePatch {
                        target: Some(form.value(0)),
                        kind: Some(form.value(1)),
                        ..ServicePatch::default()
                    },
                )
                .map(|_| tr(lang, "Saved.", "已保存。").to_owned()),
            FormKind::EnrollKey => {
                self.backend
                    .join_with_key(&form.value(0))
                    .map(|owner| match lang {
                        Lang::En => format!("Joined the account of {owner}."),
                        Lang::Zh => format!("已加入 {owner} 的账号。"),
                    })
            }
        };
        match result {
            Ok(message) => {
                self.say(message, true);
                self.refresh();
            }
            Err(error) => {
                self.say(error, false);
                self.modal = Some(Modal::Form(form));
            }
        }
    }
}

fn clamp(table: &mut TableState, len: usize) {
    match (table.selected(), len) {
        (_, 0) => table.select(None),
        (None, _) => table.select(Some(0)),
        (Some(index), len) if index >= len => table.select(Some(len - 1)),
        _ => {}
    }
}

fn step(table: &mut TableState, len: usize, delta: isize) {
    if len == 0 {
        return;
    }
    let current = table.selected().unwrap_or(0);
    let next = current.saturating_add_signed(delta).min(len - 1);
    table.select(Some(next));
}
