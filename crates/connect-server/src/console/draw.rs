//! Drawing the console.

use palveni_connect_proto::api::RegistrationMode;
use palveni_connect_proto::time::unix_now;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Padding, Paragraph, Row, Table, Wrap};

use super::text::{Lang, ago, date, duration, tr};
use super::theme::{
    ACCENT, BAD, DIM, GOOD, INFO, MUTED, ON_ACCENT, SELECTED, TEXT, WARN, banner, banner_width,
    gradient_spans, key, meter, pill,
};
use super::{App, Modal, TABS, Tab};

const BRAND: &str = "PALVENI CONNECT";

pub(super) fn panel(title: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(DIM))
        .padding(Padding::horizontal(1))
        .title(Line::from(vec![
            Span::styled(" ◆ ", Style::default().fg(ACCENT)),
            Span::styled(
                format!("{title} "),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
        ]))
}

pub(super) fn header_row(cells: &[&'static str]) -> Row<'static> {
    Row::new(cells.iter().map(|h| Cell::from(*h)))
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD))
        .bottom_margin(1)
}

pub(super) fn table<'a>(
    title: String,
    header: Row<'a>,
    rows: Vec<Row<'a>>,
    widths: &[Constraint],
) -> Table<'a> {
    Table::new(rows, widths.to_vec())
        .header(header)
        .block(panel(&title))
        .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD))
        .highlight_symbol(Text::from(Line::from(Span::styled(
            "▍ ",
            Style::default().fg(ACCENT),
        ))))
}

pub(super) fn spans_cell(spans: Vec<Span<'static>>) -> Cell<'static> {
    Cell::from(Line::from(spans))
}

pub(super) fn muted(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(MUTED))
}

/// A stat card: label, value, meter (filled, total, colour) and caption.
struct Card(&'static str, Vec<Span<'static>>, (u64, u64, Color), String);

impl App {
    pub(super) fn draw(&mut self, frame: &mut Frame<'_>) {
        let [header, tabs, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        self.draw_header(frame, header);
        self.draw_tabs(frame, tabs);
        match self.tab {
            Tab::Overview => self.draw_overview(frame, body),
            Tab::Users => self.draw_users(frame, body),
            Tab::Channels => self.draw_channels(frame, body),
            Tab::Nodes => self.draw_nodes(frame, body),
            Tab::Edges => self.draw_edges(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
            Tab::Audit => self.draw_audit(frame, body),
        }
        self.draw_footer(frame, footer);
        if let Some(modal) = &self.modal {
            draw_modal(frame, modal, self.lang);
        }
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let mut left = vec![Span::styled("▍", Style::default().fg(ACCENT))];
        left.extend(gradient_spans(BRAND, true));
        left.push(muted(format!("  {}", tr(self.lang, "console", "控制台"))));
        frame.render_widget(Paragraph::new(Line::from(left)), area);
        let key: String = self.server_key.chars().take(12).collect();
        let right = Line::from(vec![
            muted(format!("{} ", tr(self.lang, "signing key", "签名密钥"))),
            Span::styled(format!("{key}…"), Style::default().fg(TEXT)),
            muted(format!("  v{} ", env!("CARGO_PKG_VERSION"))),
        ]);
        frame.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
    }

    fn draw_tabs(&self, frame: &mut Frame<'_>, area: Rect) {
        let mut spans = vec![Span::raw(" ")];
        for (index, tab) in TABS.iter().enumerate() {
            let label = format!(" {} {} ", index + 1, tab.title(self.lang));
            if *tab == self.tab {
                spans.push(Span::styled(
                    label,
                    Style::default()
                        .fg(ON_ACCENT)
                        .bg(ACCENT)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(muted(label));
            }
            spans.push(Span::raw(" "));
        }
        let [line, rule] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
        frame.render_widget(Paragraph::new(Line::from(spans)), line);
        frame.render_widget(
            Paragraph::new(Span::styled(
                "─".repeat(usize::from(rule.width)),
                Style::default().fg(DIM),
            )),
            rule,
        );
    }

    fn draw_footer(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let status = self
            .status
            .as_ref()
            .filter(|(_, _, at)| at.elapsed().as_secs() < 6);
        if let Some((message, ok, _)) = status {
            let color = if *ok { GOOD } else { BAD };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" ● ", Style::default().fg(color)),
                    Span::styled(message.clone(), Style::default().fg(color)),
                ])),
                area,
            );
            return;
        }
        let mut spans = vec![
            Span::raw(" "),
            key("← →"),
            muted(format!(" {}  ", tr(lang, "pages", "切换"))),
            key("↑ ↓"),
            muted(format!(" {}  ", tr(lang, "select", "选择"))),
        ];
        let extra: &[(&str, &str, &str)] = match self.tab {
            Tab::Users => &[
                ("d", "disable", "停用/启用"),
                ("a", "admin", "管理员"),
                ("r", "data relay: inherit/on/off", "数据中转：跟随/开/关"),
            ],
            Tab::Channels if self.invite_focus => &[
                ("x", "revoke code", "作废邀请码"),
                ("enter", "back to channels", "回到渠道"),
            ],
            Tab::Channels => &[
                ("n", "new", "新建"),
                ("i", "code", "新邀请码"),
                ("r", "relay", "中转"),
                ("s", "sign-up", "注册"),
                ("d", "disable", "停用"),
                ("enter", "codes", "邀请码"),
            ],
            Tab::Edges => &[
                ("i", "invite", "邀请"),
                ("e", "enable/disable", "启停"),
                ("x", "remove", "移除"),
            ],
            Tab::Settings => &[("enter", "toggle or choose", "切换或选择")],
            _ => &[],
        };
        for (cap, en, zh) in extra {
            spans.push(key(cap));
            spans.push(muted(format!(" {}  ", tr(lang, en, zh))));
        }
        spans.push(key("L"));
        spans.push(muted(format!(" {}  ", tr(lang, "中文", "English"))));
        spans.push(key("q"));
        spans.push(muted(format!(" {}", tr(lang, "quit", "退出"))));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    // ------------------------------------------------------------ pages

    fn draw_overview(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let wide_enough = usize::from(area.width) >= banner_width(BRAND) + 4;
        let show_banner = area.height >= 22 && wide_enough;
        let [hero, cards, bottom] = Layout::vertical([
            Constraint::Length(if show_banner { 5 } else { 0 }),
            Constraint::Length(6),
            Constraint::Min(3),
        ])
        .areas(area);
        if show_banner {
            let mut lines = vec![Line::raw("")];
            lines.extend(banner(BRAND).into_iter().map(|line| {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(line.spans);
                Line::from(spans)
            }));
            lines.push(Line::from(vec![
                Span::raw("  "),
                muted(tr(
                    lang,
                    "peer-to-peer tunnels and relays for home media  ·  self-hosted  ·  end-to-end encrypted",
                    "家庭媒体的点对点隧道与中转  ·  自托管  ·  端到端加密",
                )),
            ]));
            frame.render_widget(Paragraph::new(lines), hero);
        }
        self.draw_cards(frame, cards);
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
                .areas(bottom);
        self.draw_relay_panel(frame, left);
        self.draw_activity(frame, right);
    }

    fn draw_cards(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let s = &self.snapshot;
        let counts = &s.counts;
        let edges_enabled = s
            .edges
            .iter()
            .filter(|e| e.enabled && !e.relays.is_empty())
            .count();
        let edges_online = s.edges.iter().filter(|e| e.enabled && e.online).count();
        let settings = s
            .settings
            .clone()
            .unwrap_or(palveni_connect_proto::api::Settings {
                registration: RegistrationMode::Closed,
                data_relay_enabled: false,
                data_relay_open_to_all: false,
                web_console_until: None,
            });
        let columns = Layout::horizontal([Constraint::Ratio(1, 5); 5]).split(area);
        let as_u64 = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        let relay_value = if settings.data_relay_enabled {
            Span::styled("ON", Style::default().fg(GOOD).add_modifier(Modifier::BOLD))
        } else {
            Span::styled(
                "OFF",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )
        };
        let relay_caption = if !settings.data_relay_enabled {
            tr(lang, "off by default", "默认关闭").to_owned()
        } else if settings.data_relay_open_to_all {
            tr(lang, "open to all accounts", "对所有账号开放").to_owned()
        } else {
            match lang {
                Lang::En => format!("{} accounts allowed", counts.data_relay_allowed),
                Lang::Zh => format!("{} 个账号有额度", counts.data_relay_allowed),
            }
        };
        let channels = s.channels.len();
        let cards: [Card; 5] = [
            Card(
                tr(lang, "ACCOUNTS", "账号"),
                vec![
                    Span::styled(
                        counts.users.to_string(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    muted(match lang {
                        Lang::En => format!("  {} disabled", counts.disabled),
                        Lang::Zh => format!("  停用 {}", counts.disabled),
                    }),
                ],
                (
                    counts.users - counts.disabled.min(counts.users),
                    counts.users,
                    GOOD,
                ),
                match lang {
                    Lang::En => format!("{} admin · {channels} channels", counts.admins),
                    Lang::Zh => format!("管理员 {} · 渠道 {channels}", counts.admins),
                },
            ),
            Card(
                tr(lang, "HOME NODES", "家庭节点"),
                vec![
                    Span::styled(
                        counts.nodes_online.to_string(),
                        Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
                    ),
                    muted(format!(" / {}", counts.nodes)),
                    muted(format!("  {}", tr(lang, "online", "在线"))),
                ],
                (counts.nodes_online, counts.nodes, GOOD),
                match (lang, counts.shares) {
                    (Lang::En, 1) => "1 share".to_owned(),
                    (Lang::En, n) => format!("{n} shares"),
                    (Lang::Zh, n) => format!("分享 {n} 个"),
                },
            ),
            Card(
                tr(lang, "APP DEVICES", "客户端设备"),
                vec![
                    Span::styled(
                        counts.clients_active.to_string(),
                        Style::default().fg(INFO).add_modifier(Modifier::BOLD),
                    ),
                    muted(format!(" / {}", counts.clients)),
                    muted(format!("  {}", tr(lang, "active", "活跃"))),
                ],
                (counts.clients_active, counts.clients, INFO),
                tr(lang, "grant in last 15 min", "15 分钟内取过授权").to_owned(),
            ),
            Card(
                tr(lang, "EDGE RELAYS", "边缘中转"),
                vec![
                    Span::styled(
                        edges_online.to_string(),
                        Style::default().fg(INFO).add_modifier(Modifier::BOLD),
                    ),
                    muted(format!(" / {edges_enabled}")),
                    muted(format!("  {}", tr(lang, "online", "在线"))),
                ],
                (as_u64(edges_online), as_u64(edges_enabled), INFO),
                tr(lang, "picked by latency", "按实测延迟选最近").to_owned(),
            ),
            Card(
                tr(lang, "DATA RELAY", "数据中转"),
                vec![
                    relay_value,
                    muted(format!("  {}", tr(lang, "full speed", "全速转发"))),
                ],
                (
                    if settings.data_relay_enabled {
                        if settings.data_relay_open_to_all {
                            counts.users
                        } else {
                            counts.data_relay_allowed
                        }
                    } else {
                        0
                    },
                    counts.users,
                    ACCENT,
                ),
                relay_caption,
            ),
        ];
        for (Card(label, value, (filled, total, color), caption), column) in
            cards.into_iter().zip(columns.iter())
        {
            let inner = usize::from(column.width.saturating_sub(4));
            let lines = vec![
                Line::from(Span::styled(
                    label,
                    Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                )),
                Line::from(value),
                Line::from(meter(filled, total, inner, color)),
                Line::from(muted(caption)),
            ];
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::bordered()
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(DIM))
                        .padding(Padding::horizontal(1)),
                ),
                *column,
            );
        }
    }

    fn draw_activity(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let rows = usize::from(area.height.saturating_sub(2));
        let mut lines: Vec<Line<'static>> = self
            .snapshot
            .audit
            .iter()
            .take(rows)
            .map(|entry| {
                let who = actor(entry.actor_name.as_deref(), entry.actor_id.as_deref(), lang);
                Line::from(vec![
                    muted(pad(&ago(lang, now, entry.at), 10)),
                    Span::styled(pad(&truncate(&who, 14), 15), Style::default().fg(TEXT)),
                    Span::styled(entry.action.clone(), Style::default().fg(ACCENT)),
                ])
            })
            .collect();
        if lines.is_empty() {
            lines.push(Line::from(muted(tr(lang, "Nothing yet.", "暂无记录。"))));
        }
        frame.render_widget(
            Paragraph::new(lines).block(panel(tr(lang, "Recent activity", "最近操作"))),
            area,
        );
    }

    fn draw_users(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let rows = self
            .snapshot
            .users
            .iter()
            .map(|user| {
                Row::new(vec![
                    Cell::from(Span::styled(
                        user.username.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    if user.is_admin {
                        Cell::from(Span::styled(
                            tr(lang, "admin", "管理员"),
                            Style::default().fg(ACCENT),
                        ))
                    } else {
                        Cell::from(muted(tr(lang, "member", "成员")))
                    },
                    if user.disabled {
                        spans_cell(pill(tr(lang, "disabled", "已停用"), BAD))
                    } else {
                        spans_cell(pill(tr(lang, "active", "正常"), GOOD))
                    },
                    match &user.channel_name {
                        Some(channel) => {
                            Cell::from(Span::styled(channel.clone(), Style::default().fg(INFO)))
                        }
                        None => Cell::from(Span::styled("—", Style::default().fg(DIM))),
                    },
                    super::channels::mode_cell(lang, user),
                    Cell::from(muted(date(user.created_at))),
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(18),
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Length(16),
            Constraint::Length(16),
            Constraint::Min(17),
        ];
        let header = match lang {
            Lang::En => header_row(&[
                "Username",
                "Role",
                "Status",
                "Channel",
                "Data relay",
                "Created (UTC)",
            ]),
            Lang::Zh => header_row(&[
                "用户名",
                "角色",
                "状态",
                "渠道",
                "数据中转",
                "创建时间 (UTC)",
            ]),
        };
        let title = match lang {
            Lang::En => format!("Accounts ({})", self.snapshot.users.len()),
            Lang::Zh => format!("账号（{}）", self.snapshot.users.len()),
        };
        let table = table(title, header, rows, &widths);
        frame.render_stateful_widget(table, area, &mut self.tables[Tab::Users.index()]);
    }

    fn draw_nodes(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let online_since = self.snapshot.online_since;
        let rows = self
            .snapshot
            .nodes
            .iter()
            .map(|node| {
                let services: Vec<&str> = node.services.iter().map(|s| s.id.as_str()).collect();
                Row::new(vec![
                    Cell::from(Span::styled(
                        node.name.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    Cell::from(node.owner_name.clone()),
                    if node.online(online_since) {
                        spans_cell(pill(tr(lang, "online", "在线"), GOOD))
                    } else {
                        Cell::from(Span::styled(
                            format!("○ {}", tr(lang, "offline", "离线")),
                            Style::default().fg(DIM),
                        ))
                    },
                    Cell::from(muted(
                        node.last_seen_at
                            .map_or("—".to_owned(), |t| ago(lang, now, t)),
                    )),
                    Cell::from(Span::styled(
                        services.join(" · "),
                        Style::default().fg(INFO),
                    )),
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(18),
            Constraint::Length(14),
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Min(20),
        ];
        let header = match lang {
            Lang::En => header_row(&["Node", "Owner", "Status", "Last sync", "Services"]),
            Lang::Zh => header_row(&["节点", "主人", "状态", "最近同步", "服务"]),
        };
        let title = match lang {
            Lang::En => format!("Home nodes ({})", self.snapshot.nodes.len()),
            Lang::Zh => format!("家庭节点（{}）", self.snapshot.nodes.len()),
        };
        let table = table(title, header, rows, &widths);
        frame.render_stateful_widget(table, area, &mut self.tables[Tab::Nodes.index()]);
    }

    fn draw_settings(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(settings) = self.snapshot.settings.clone() else {
            return;
        };
        let state = |on: bool| {
            if on {
                spans_cell(pill(tr(lang, "on", "开"), GOOD))
            } else {
                Cell::from(Span::styled(
                    format!("○ {}", tr(lang, "off", "关")),
                    Style::default().fg(DIM),
                ))
            }
        };
        let rows = vec![
            Row::new(vec![
                Cell::from(tr(lang, "Open registration", "开放注册")),
                state(settings.registration == RegistrationMode::Open),
                Cell::from(muted(tr(
                    lang,
                    "Off: accounts come from administrators and channel invite codes only.",
                    "关闭时只能由管理员建账号，或凭渠道邀请码注册。",
                ))),
            ]),
            Row::new(vec![
                Cell::from(tr(lang, "Data relay", "数据中转")),
                state(settings.data_relay_enabled),
                Cell::from(muted(tr(
                    lang,
                    "Full-speed relaying when no direct path exists; uses this server's bandwidth.",
                    "打不通直连时由服务器全速转发，消耗服务器带宽。",
                ))),
            ]),
            Row::new(vec![
                Cell::from(tr(lang, "Open to every account", "对所有账号开放")),
                state(settings.data_relay_open_to_all),
                Cell::from(muted(tr(
                    lang,
                    "Off: only accounts allowed on their own or by their channel.",
                    "关闭时只给本身开了额度、或所在渠道开了数据中转的账号。",
                ))),
            ]),
            self.web_console_row(settings.web_console_until),
        ];
        let widths = [
            Constraint::Length(24),
            Constraint::Length(10),
            Constraint::Min(20),
        ];
        let header = match lang {
            Lang::En => header_row(&["Setting", "State", "What it does"]),
            Lang::Zh => header_row(&["项目", "状态", "说明"]),
        };
        let table = table(
            tr(lang, "Settings", "设置").to_owned(),
            header,
            rows,
            &widths,
        );
        let [top, notes] =
            Layout::vertical([Constraint::Length(8), Constraint::Min(3)]).areas(area);
        frame.render_stateful_widget(table, top, &mut self.tables[Tab::Settings.index()]);
        let bullet = || Span::styled("▸ ", Style::default().fg(ACCENT));
        let web = if self.web_allowed {
            tr(
                lang,
                "Web console: allowed by connect.toml. Open it here for 1 or 4 hours; it closes by itself. While closed, /admin and /v1/admin/* answer 404 as if switched off.",
                "网页控制台：connect.toml 已允许。在这里开放 1 或 4 小时，到点自动关闭；关闭期间 /admin 和 /v1/admin/* 一律返回 404，如同没有开启。",
            )
        } else {
            tr(
                lang,
                "Web console: off in connect.toml. Set admin = true and web = true under [api] and restart; then it can be opened here for a while.",
                "网页控制台：connect.toml 里未启用。在 [api] 下设 admin = true、web = true 并重启后，才能在这里临时开放。",
            )
        };
        let lines = vec![
            Line::from(vec![
                bullet(),
                muted(tr(
                    lang,
                    "Changes reach a running server within 15 seconds, and edge relays with their next heartbeat.",
                    "变更在 15 秒内对运行中的服务生效，边缘中转在下一次心跳时生效。",
                )),
            ]),
            Line::from(vec![bullet(), muted(web)]),
            Line::from(vec![
                bullet(),
                muted(tr(
                    lang,
                    "Reach the web console only through an SSH tunnel: ssh -L 7270:127.0.0.1:7270 <server>, then http://127.0.0.1:7270/admin",
                    "只通过 SSH 隧道访问网页控制台：ssh -L 7270:127.0.0.1:7270 <服务器>，再打开 http://127.0.0.1:7270/admin",
                )),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(tr(lang, "Notes", "说明"))),
            notes,
        );
    }

    /// The Settings row of the web console: off in the configuration,
    /// closed, or open until a time.
    fn web_console_row(&self, until: Option<u64>) -> Row<'static> {
        let lang = self.lang;
        let now = unix_now();
        let label = Cell::from(tr(lang, "Web console", "网页控制台"));
        if !self.web_allowed {
            return Row::new(vec![
                label,
                Cell::from(Span::styled(
                    format!("○ {}", tr(lang, "off", "关")),
                    Style::default().fg(DIM),
                )),
                Cell::from(muted(tr(
                    lang,
                    "Off in connect.toml: set admin = true and web = true under [api] first.",
                    "connect.toml 里未启用：先在 [api] 下设 admin = true、web = true。",
                ))),
            ]);
        }
        match until.filter(|until| *until > now) {
            Some(until) => {
                let date = date(until);
                let time = date.get(11..).unwrap_or(&date);
                let left = duration(lang, until - now);
                Row::new(vec![
                    label,
                    spans_cell(pill(tr(lang, "open", "开放"), WARN)),
                    Cell::from(Span::styled(
                        match lang {
                            Lang::En => format!(
                                "Until {time} UTC ({left} left), then closes by itself. Enter: change."
                            ),
                            Lang::Zh => format!(
                                "开放到 {time}（UTC，还剩 {left}），到点自动关闭。回车可调整。"
                            ),
                        },
                        Style::default().fg(WARN),
                    )),
                ])
            }
            None => Row::new(vec![
                label,
                Cell::from(Span::styled(
                    format!("○ {}", tr(lang, "closed", "关闭")),
                    Style::default().fg(DIM),
                )),
                Cell::from(muted(tr(
                    lang,
                    "Enter: open it for 1 or 4 hours. Closed, /admin answers 404.",
                    "回车：开放 1 或 4 小时。关闭时 /admin 一律返回 404。",
                ))),
            ]),
        }
    }

    fn draw_audit(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let rows = self
            .snapshot
            .audit
            .iter()
            .map(|entry| {
                Row::new(vec![
                    Cell::from(muted(date(entry.at))),
                    Cell::from(actor(
                        entry.actor_name.as_deref(),
                        entry.actor_id.as_deref(),
                        lang,
                    )),
                    Cell::from(Span::styled(
                        entry.action.clone(),
                        Style::default().fg(ACCENT),
                    )),
                    Cell::from(muted(entry.detail.clone().unwrap_or_default())),
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(17),
            Constraint::Length(14),
            Constraint::Length(16),
            Constraint::Min(20),
        ];
        let header = match lang {
            Lang::En => header_row(&["Time (UTC)", "By", "Action", "Detail"]),
            Lang::Zh => header_row(&["时间 (UTC)", "操作者", "操作", "详情"]),
        };
        let title = match lang {
            Lang::En => format!("Audit log (latest {})", self.snapshot.audit.len()),
            Lang::Zh => format!("审计记录（最近 {} 条）", self.snapshot.audit.len()),
        };
        let table = table(title, header, rows, &widths);
        frame.render_stateful_widget(table, area, &mut self.tables[Tab::Audit.index()]);
    }
}

/// `text` padded with spaces to `width` terminal cells (wide characters,
/// such as Chinese, take two).
fn pad(text: &str, width: usize) -> String {
    let used = Span::raw(text).width();
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}

/// At most `max` characters, with an ellipsis when cut.
fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

fn actor(name: Option<&str>, id: Option<&str>, lang: Lang) -> String {
    match (name, id) {
        (Some(name), _) => name.to_owned(),
        (None, Some(id)) => id.to_owned(),
        (None, None) => tr(lang, "local command", "本机命令").to_owned(),
    }
}

pub(super) fn edge_state(
    edge: &palveni_connect_proto::api::EdgeView,
    lang: Lang,
) -> (&'static str, Color) {
    if !edge.enabled {
        (tr(lang, "disabled", "已停用"), BAD)
    } else if edge.relays.is_empty() {
        (tr(lang, "invited", "待加入"), WARN)
    } else if edge.online {
        (tr(lang, "online", "在线"), GOOD)
    } else {
        (tr(lang, "offline", "离线"), MUTED)
    }
}

/// The dialog that opens the web console for a while, or closes it.
fn web_console_dialog(lang: Lang, choice: usize) -> (String, Vec<Line<'static>>, Color) {
    let options = [
        ("1", tr(lang, "Open for 1 hour", "开放 1 小时")),
        ("4", tr(lang, "Open for 4 hours", "开放 4 小时")),
        ("c", tr(lang, "Close now", "立即关闭")),
    ];
    let mut lines = vec![
        Line::from(muted(tr(
            lang,
            "While open, /admin and the administration API answer; afterwards they answer 404 again.",
            "开放期间 /admin 和管理接口可用；到点后重新一律返回 404。",
        ))),
        Line::from(muted(tr(
            lang,
            "Reach it through an SSH tunnel to a server listening on 127.0.0.1 only.",
            "请通过 SSH 隧道访问只监听 127.0.0.1 的服务。",
        ))),
        Line::raw(""),
    ];
    for (index, (cap, label)) in options.into_iter().enumerate() {
        let active = index == choice;
        let style = if active {
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT)
        };
        let mut spans = vec![Span::styled(
            if active { "▸ " } else { "  " },
            Style::default().fg(ACCENT),
        )];
        spans.push(key(cap));
        spans.push(Span::styled(format!(" {label}"), style));
        lines.push(Line::from(spans));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        key("↑ ↓"),
        muted(format!(" {}    ", tr(lang, "choose", "选择"))),
        key("enter"),
        muted(format!(" {}    ", tr(lang, "apply", "确定"))),
        key("esc"),
        muted(format!(" {}", tr(lang, "cancel", "取消"))),
    ]));
    (
        tr(lang, "Web console", "网页控制台").to_owned(),
        lines,
        WARN,
    )
}

fn draw_modal(frame: &mut Frame<'_>, modal: &Modal, lang: Lang) {
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(86);
    let (title, lines, border): (String, Vec<Line<'static>>, Color) = match modal {
        Modal::Confirm {
            title,
            message,
            danger,
            ..
        } => {
            let lines = vec![
                Line::raw(""),
                Line::from(Span::styled(message.clone(), Style::default().fg(TEXT))),
                Line::raw(""),
                Line::from(vec![
                    key("y"),
                    muted(format!(" {}    ", tr(lang, "confirm", "确认"))),
                    key("n"),
                    muted(format!(" {}", tr(lang, "cancel", "取消"))),
                ]),
            ];
            (title.clone(), lines, if *danger { BAD } else { ACCENT })
        }
        Modal::InviteEdge {
            name,
            region,
            focus,
        } => {
            let field = |label: &'static str, value: &str, active: bool| {
                let style = if active {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(TEXT)
                };
                Line::from(vec![
                    muted(format!("{label:<14}")),
                    Span::styled(
                        if active { "▸ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(format!("{value}{}", if active { "▏" } else { "" }), style),
                ])
            };
            let lines = vec![
                Line::from(muted(tr(
                    lang,
                    "Creates a one-time join token for a relay in another region (valid 24 hours).",
                    "为其他地区的中转生成一次性加入令牌（24 小时内有效）。",
                ))),
                Line::raw(""),
                field(tr(lang, "Name", "名称"), name, *focus == 0),
                field(tr(lang, "Region", "地区"), region, *focus == 1),
                Line::raw(""),
                Line::from(vec![
                    key("tab"),
                    muted(format!(" {}    ", tr(lang, "next field", "切换输入框"))),
                    key("enter"),
                    muted(format!(" {}    ", tr(lang, "create token", "生成令牌"))),
                    key("esc"),
                    muted(format!(" {}", tr(lang, "cancel", "取消"))),
                ]),
            ];
            (
                tr(lang, "Invite an edge relay", "邀请边缘中转").to_owned(),
                lines,
                ACCENT,
            )
        }
        Modal::Form(form) => super::channels::form_dialog(form, lang),
        Modal::WebConsole { choice } => web_console_dialog(lang, *choice),
        Modal::InviteCode {
            channel,
            code,
            limits,
        } => super::channels::code_dialog(lang, channel, code, limits),
        Modal::Token { edge, token } => {
            let code = |text: &str| {
                Line::from(Span::styled(format!("  {text}"), Style::default().fg(INFO)))
            };
            let lines = vec![
                Line::from(muted(tr(
                    lang,
                    "Shown once  ·  valid for 24 hours  ·  works one time",
                    "只显示这一次  ·  24 小时内有效  ·  只能用一次",
                ))),
                Line::raw(""),
                Line::from(Span::styled(
                    token.clone(),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                )),
                Line::raw(""),
                Line::from(Span::styled(
                    tr(
                        lang,
                        "Hand it to the edge in its environment, never on a command line:",
                        "通过环境变量交给边缘，不要写进命令行：",
                    ),
                    Style::default().fg(TEXT),
                )),
                code("read -rs PALVENI_EDGE_JOIN_TOKEN && export PALVENI_EDGE_JOIN_TOKEN"),
                code("palveni-connect relay --edge-config edge.toml"),
                Line::from(muted(tr(
                    lang,
                    "or with Docker Compose, PALVENI_EDGE_JOIN_TOKEN=<token from above> in .env, then",
                    "或用 Docker Compose：在 .env 写 PALVENI_EDGE_JOIN_TOKEN=<上面的令牌>，然后",
                ))),
                code("docker compose --profile edge up -d edge"),
                Line::raw(""),
                Line::from(vec![
                    key(tr(lang, "any key", "任意键")),
                    muted(format!(" {}", tr(lang, "close", "关闭"))),
                ]),
            ];
            let title = match lang {
                Lang::En => format!("Join token for {edge}"),
                Lang::Zh => format!("{edge} 的加入令牌"),
            };
            (title, lines, ACCENT)
        }
    };
    let height = u16::try_from(lines.len())
        .unwrap_or(12)
        .saturating_add(2)
        .min(area.height);
    let popup = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(border))
                .padding(Padding::horizontal(1))
                .title(Line::from(vec![
                    Span::styled(" ◆ ", Style::default().fg(border)),
                    Span::styled(
                        format!("{title} "),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                ])),
        ),
        popup,
    );
}
