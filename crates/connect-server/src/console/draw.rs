//! Drawing the console.

use palveni_connect_proto::api::{RegistrationMode, RelayTier};
use palveni_connect_proto::time::unix_now;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Padding, Paragraph, Row, Table, Wrap};

use super::text::{Lang, ago, date, tr};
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
            Tab::Settings => &[("enter", "toggle", "切换")],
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
            Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)])
                .areas(bottom);
        self.draw_edge_summary(frame, left);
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
            });
        let columns = Layout::horizontal([Constraint::Ratio(1, 4); 4]).split(area);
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
            tr(lang, "open to every account", "对所有账号开放").to_owned()
        } else {
            match lang {
                Lang::En => format!("{} accounts allowed", counts.data_relay_allowed),
                Lang::Zh => format!("{} 个账号有额度", counts.data_relay_allowed),
            }
        };
        let cards: [Card; 4] = [
            Card(
                tr(lang, "ACCOUNTS", "账号"),
                vec![
                    Span::styled(
                        counts.users.to_string(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    muted(match lang {
                        Lang::En => {
                            format!("  {} admin · {} disabled", counts.admins, counts.disabled)
                        }
                        Lang::Zh => {
                            format!("  管理员 {} · 停用 {}", counts.admins, counts.disabled)
                        }
                    }),
                ],
                (
                    counts.users - counts.disabled.min(counts.users),
                    counts.users,
                    GOOD,
                ),
                match (lang, counts.clients) {
                    (Lang::En, 1) => "1 app device".to_owned(),
                    (Lang::En, n) => format!("{n} app devices"),
                    (Lang::Zh, n) => format!("客户端设备 {n} 台"),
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
                    muted(format!("  {}", tr(lang, "full bandwidth", "全速转发"))),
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

    fn draw_edge_summary(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let mut lines = Vec::new();
        for edge in &self.snapshot.edges {
            let (label, color) = edge_state(edge, lang);
            let mut spans = vec![Span::styled(
                format!("{:<12}", edge.name),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            )];
            spans.push(muted(format!(
                "{:<8}",
                edge.region.clone().unwrap_or_default()
            )));
            spans.extend(pill(format!("{label:<8}"), color));
            spans.push(muted(format!(" {:<16}", tiers(edge, lang))));
            spans.push(muted(
                edge.last_seen_at
                    .map_or("—".to_owned(), |t| ago(lang, now, t)),
            ));
            lines.push(Line::from(spans));
        }
        if lines.is_empty() {
            lines.push(Line::from(muted(tr(
                lang,
                "No edge relays yet. Press 5, then i, to invite one in another region.",
                "还没有边缘中转。按 5 再按 i，在其他地区邀请一个。",
            ))));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(tr(lang, "Edge relays", "边缘中转"))),
            area,
        );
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
                Line::from(vec![
                    muted(format!("{:<10}", ago(lang, now, entry.at))),
                    Span::styled(
                        format!(
                            "{:<15}",
                            truncate(
                                &actor(
                                    entry.actor_name.as_deref(),
                                    entry.actor_id.as_deref(),
                                    lang
                                ),
                                14
                            )
                        ),
                        Style::default().fg(TEXT),
                    ),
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

    fn draw_edges(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let rows = self
            .snapshot
            .edges
            .iter()
            .map(|edge| {
                let (label, color) = edge_state(edge, lang);
                Row::new(vec![
                    Cell::from(Span::styled(
                        edge.name.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    Cell::from(edge.region.clone().unwrap_or_default()),
                    spans_cell(pill(label, color)),
                    Cell::from(muted(tiers(edge, lang))),
                    Cell::from(muted(
                        edge.last_seen_at
                            .map_or("—".to_owned(), |t| ago(lang, now, t)),
                    )),
                    Cell::from(muted(
                        edge.relays
                            .first()
                            .map(|relay| relay.url.clone())
                            .unwrap_or_default(),
                    )),
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(14),
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Length(14),
            Constraint::Length(12),
            Constraint::Min(20),
        ];
        let header = match lang {
            Lang::En => header_row(&["Edge", "Region", "Status", "Relays", "Heartbeat", "Address"]),
            Lang::Zh => header_row(&["边缘", "地区", "状态", "中转", "最近心跳", "地址"]),
        };
        let title = match lang {
            Lang::En => format!("Edge relays ({})", self.snapshot.edges.len()),
            Lang::Zh => format!("边缘中转（{}）", self.snapshot.edges.len()),
        };
        let table = table(title, header, rows, &widths);
        frame.render_stateful_widget(table, area, &mut self.tables[Tab::Edges.index()]);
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
                    "Relays traffic at full speed when no direct path exists; uses this server's bandwidth.",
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
        ];
        let widths = [
            Constraint::Length(24),
            Constraint::Length(8),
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
        frame.render_stateful_widget(table, area, &mut self.tables[Tab::Settings.index()]);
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

fn edge_state(edge: &palveni_connect_proto::api::EdgeView, lang: Lang) -> (&'static str, Color) {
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

fn tiers(edge: &palveni_connect_proto::api::EdgeView, lang: Lang) -> String {
    let names: Vec<&str> = edge
        .relays
        .iter()
        .map(|relay| match relay.tier {
            RelayTier::Signal => tr(lang, "signal", "信令"),
            RelayTier::Data => tr(lang, "data", "数据"),
        })
        .collect();
    if names.is_empty() {
        "—".to_owned()
    } else {
        names.join(" + ")
    }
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
