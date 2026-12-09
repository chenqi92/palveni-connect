//! Drawing `paln`.

use palveni_connect_ui::text::{Lang, ago, date, duration, pad, tr};
use palveni_connect_ui::theme::{
    ACCENT, BAD, DIM, GOOD, INFO, MUTED, ON_ACCENT, SELECTED, TEXT, WARN, banner, banner_width,
    gradient_spans, key, pill,
};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Padding, Paragraph, Row, Table, Wrap};

use super::{App, Form, FormKind, Modal, TABS, Tab};
use crate::enroll::EnrollMethod;
use crate::host::HostStatus;
use crate::services::Source;

const BRAND: &str = "PALVENI NODE";

fn panel(title: &str) -> Block<'static> {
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

fn muted(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(MUTED))
}

fn bold(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(
        text.into(),
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    )
}

fn header_row(cells: &[&str]) -> Row<'static> {
    Row::new(cells.iter().map(|h| Cell::from((*h).to_owned())))
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD))
        .bottom_margin(1)
}

/// The node's state in one word and a colour.
fn state(status: &HostStatus, live: bool, lang: Lang) -> (&'static str, Color) {
    if !live {
        (tr(lang, "not running", "没在运行"), MUTED)
    } else if status.account.is_none() {
        (tr(lang, "waiting to join", "等待加入"), WARN)
    } else if status.suspended {
        (tr(lang, "refused", "被控制端拒绝"), BAD)
    } else if status.online {
        (tr(lang, "online", "在线"), GOOD)
    } else {
        (tr(lang, "connecting", "连接中"), WARN)
    }
}

fn short_url(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned()
}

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
            Tab::Services => self.draw_services(frame, body),
            Tab::Account => self.draw_account(frame, body),
            Tab::Logs => self.draw_logs(frame, body),
            Tab::Web => self.draw_web(frame, body),
        }
        self.draw_footer(frame, footer);
        if let Some(modal) = &self.modal {
            draw_modal(frame, modal, self.lang);
        }
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let mut left = vec![Span::styled("▍", Style::default().fg(ACCENT))];
        left.extend(gradient_spans(BRAND, true));
        left.push(muted(format!(
            "  {}",
            tr(self.lang, "home node", "家庭节点")
        )));
        frame.render_widget(Paragraph::new(Line::from(left)), area);
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let key: String = snapshot.status.node_key.chars().take(12).collect();
        let mut right_spans = vec![
            muted(format!("{} ", snapshot.status.name)),
            muted(format!("{} ", tr(self.lang, "· key", "· 公钥"))),
            Span::styled(format!("{key}…"), Style::default().fg(TEXT)),
        ];
        if let Some(pending) = &snapshot.status.update.pending_restart_version {
            right_spans.push(bold(
                format!("  v{} ↻ v{pending} ", snapshot.status.version),
                GOOD,
            ));
        } else if snapshot.status.update.update_available
            && let Some(latest) = &snapshot.status.update.latest_version
        {
            right_spans.push(bold(
                format!("  v{} → v{latest} ", snapshot.status.version),
                ACCENT,
            ));
        } else {
            right_spans.push(muted(format!("  v{} ", snapshot.status.version)));
        }
        let right = Line::from(right_spans);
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
        if let Some((message, ok, at)) = &self.message
            && at.elapsed().as_secs() < 6
        {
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
        let joined = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.status.account.is_some());
        let mut spans = vec![
            Span::raw(" "),
            key("← →"),
            muted(format!(" {}  ", tr(lang, "pages", "切换"))),
        ];
        let has_update = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.status.update.update_available);
        let extra: &[(&str, &str, &str)] = match self.tab {
            Tab::Overview if has_update => &[("u", "update now", "立即更新")],
            Tab::Overview => &[("u", "check update", "检查更新")],
            Tab::Services => &[
                ("a", "add", "添加"),
                ("p", "find on this machine", "探测本机"),
                ("r", "rename", "改名"),
                ("e", "target", "改目标"),
                ("d", "remove", "删除"),
            ],
            Tab::Account if !joined => &[
                ("c", "show code", "显示代码"),
                ("k", "enter key", "输入密钥"),
                ("x", "stop", "停止"),
            ],
            Tab::Web => &[
                ("o", "open for a while", "临时开放"),
                ("x", "close", "关闭"),
                ("s", "setup code", "设置码"),
                ("P", "forget password", "清除密码"),
            ],
            Tab::Logs => &[
                ("↑ ↓", "scroll", "滚动"),
                ("w", "warnings", "只看警告"),
                ("G", "newest", "最新"),
            ],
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
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let status = &snapshot.status;
        let wide_enough = usize::from(area.width) >= banner_width(BRAND) + 4;
        let show_banner = area.height >= 22 && wide_enough;
        let [hero, cards, bottom] = Layout::vertical([
            Constraint::Length(if show_banner { 5 } else { 0 }),
            Constraint::Length(5),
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
                    "brings your home services to your own apps  ·  direct when it can  ·  end-to-end encrypted",
                    "把家里的服务交给你自己的 App  ·  能直连就直连  ·  端到端加密",
                )),
            ]));
            frame.render_widget(Paragraph::new(lines), hero);
        }
        let (word, color) = state(status, snapshot.live, lang);
        let account = status.account.as_ref().map_or_else(
            || tr(lang, "not joined", "未加入").to_owned(),
            |account| account.owner_name.clone(),
        );
        let lock = if status.lock.locked {
            match lang {
                Lang::En => format!("{} key(s)", status.lock.keys.len()),
                Lang::Zh => format!("{} 把锁密钥", status.lock.keys.len()),
            }
        } else {
            tr(lang, "off", "未上锁").to_owned()
        };
        let items = [
            (tr(lang, "STATE", "状态"), word.to_owned(), color),
            (tr(lang, "ACCOUNT", "账号"), account, TEXT),
            (
                tr(lang, "TUNNELS", "隧道"),
                status.tunnels.to_string(),
                INFO,
            ),
            (
                tr(lang, "SERVICES", "服务"),
                status.services.to_string(),
                TEXT,
            ),
            (
                tr(lang, "NODE LOCK", "节点锁"),
                lock,
                if status.lock.locked { GOOD } else { MUTED },
            ),
        ];
        let columns = Layout::horizontal([Constraint::Ratio(1, 5); 5]).split(cards);
        for (index, (label, value, color)) in items.into_iter().enumerate() {
            let caption = match index {
                0 => status
                    .last_sync_at
                    .map(|at| match lang {
                        Lang::En => format!("synced {}", ago(lang, status.now, at)),
                        Lang::Zh => format!("{}同步", ago(lang, status.now, at)),
                    })
                    .unwrap_or_default(),
                1 => status
                    .account
                    .as_ref()
                    .map(|account| short_url(&account.control_url))
                    .unwrap_or_else(|| tr(lang, "press 3 to join", "按 3 去加入").to_owned()),
                2 => tr(lang, "apps connected now", "正连着的 App").to_owned(),
                3 => tr(lang, "offered to your apps", "提供给 App 的").to_owned(),
                _ => status
                    .lock
                    .first_lock_until
                    .map(|until| match lang {
                        Lang::En => format!(
                            "app may lock it for {}",
                            duration(lang, until.saturating_sub(status.now))
                        ),
                        Lang::Zh => format!(
                            "{}内 App 可上锁",
                            duration(lang, until.saturating_sub(status.now))
                        ),
                    })
                    .unwrap_or_else(|| status.lock.keys.first().cloned().unwrap_or_default()),
            };
            let lines = vec![
                Line::from(muted(label)),
                Line::from(bold(value, color)),
                Line::from(muted(caption)),
            ];
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::bordered()
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(DIM))
                        .padding(Padding::horizontal(1)),
                ),
                columns[index],
            );
        }
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
                .areas(bottom);
        self.draw_relays(frame, left);
        self.draw_network(frame, right);
    }

    fn draw_relays(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let rows: Vec<Row<'static>> = snapshot
            .status
            .relays
            .iter()
            .map(|relay| {
                let rtt = relay.rtt_ms.map_or_else(
                    || Span::styled("—", Style::default().fg(DIM)),
                    |ms| {
                        let color = match ms {
                            0..80 => GOOD,
                            80..200 => WARN,
                            _ => BAD,
                        };
                        Span::styled(format!("{ms} ms"), Style::default().fg(color))
                    },
                );
                let home = if relay.home {
                    Line::from(pill(tr(lang, "home", "家"), ACCENT))
                } else {
                    Line::raw("")
                };
                Row::new(vec![
                    Cell::from(short_url(&relay.url)),
                    Cell::from(Line::from(rtt)),
                    Cell::from(home),
                ])
            })
            .collect();
        let title = tr(lang, "Relays · round trip", "中转 · 往返");
        if rows.is_empty() {
            let note = if snapshot.live {
                tr(
                    lang,
                    "No relays yet: the node learns them when it syncs with the control server.",
                    "还没有中转：节点和控制端同步后才知道有哪些。",
                )
            } else {
                tr(
                    lang,
                    "The node is not running. Start it with `palveni-node run` (or start the package).",
                    "节点没在运行。用 `palveni-node run` 启动（或在 NAS 上启动套件）。",
                )
            };
            frame.render_widget(
                Paragraph::new(Line::from(muted(note)))
                    .wrap(Wrap { trim: false })
                    .block(panel(title)),
                area,
            );
            return;
        }
        let table = Table::new(
            rows,
            [
                Constraint::Min(24),
                Constraint::Length(10),
                Constraint::Length(8),
            ],
        )
        .header(header_row(&[
            tr(lang, "Relay", "中转"),
            tr(lang, "RTT", "往返"),
            "",
        ]))
        .block(panel(title));
        frame.render_widget(table, area);
    }

    fn draw_network(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let status = &snapshot.status;
        let network = &status.network;
        let yes_no = |value: bool| {
            if value {
                Span::styled(tr(lang, "yes", "可用"), Style::default().fg(GOOD))
            } else {
                Span::styled(tr(lang, "no", "不可用"), Style::default().fg(MUTED))
            }
        };
        let direct = match network.mapping_varies {
            Some(false) => Span::styled(tr(lang, "likely", "容易"), Style::default().fg(GOOD)),
            Some(true) => Span::styled(
                tr(lang, "hard (strict NAT)", "困难（严格的 NAT）"),
                Style::default().fg(WARN),
            ),
            None => Span::styled(tr(lang, "not measured", "未测"), Style::default().fg(MUTED)),
        };
        let row =
            |label: &str, value: Span<'static>| Line::from(vec![muted(pad(label, 12)), value]);
        let lines = vec![
            row(tr(lang, "UDP IPv4", "UDP IPv4"), yes_no(network.udp_v4)),
            row(tr(lang, "UDP IPv6", "UDP IPv6"), yes_no(network.udp_v6)),
            row(tr(lang, "Direct path", "直连"), direct),
            Line::raw(""),
            row(
                tr(lang, "Control", "控制端"),
                Span::styled(short_url(&status.control_url), Style::default().fg(TEXT)),
            ),
            row(
                tr(lang, "Data dir", "数据目录"),
                Span::styled(status.data_dir.clone(), Style::default().fg(TEXT)),
            ),
            row(
                tr(lang, "Version", "版本"),
                if status.update.update_available
                    && let Some(latest) = &status.update.latest_version
                {
                    bold(format!("v{} → v{latest} (u)", status.version), ACCENT)
                } else {
                    Span::styled(format!("v{}", status.version), Style::default().fg(TEXT))
                },
            ),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(tr(
                    lang,
                    "Network · this machine only",
                    "网络 · 只在本机显示",
                ))),
            area,
        );
    }

    fn draw_services(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let [table_area, note] =
            Layout::vertical([Constraint::Min(5), Constraint::Length(3)]).areas(area);
        let rows: Vec<Row<'static>> = snapshot
            .services
            .iter()
            .map(|service| {
                let source = match (service.source, service.shadowed) {
                    (Source::Config, _) => Span::styled("node.toml", Style::default().fg(MUTED)),
                    (Source::Managed, false) => {
                        Span::styled(tr(lang, "added", "命令添加"), Style::default().fg(INFO))
                    }
                    (Source::Managed, true) => Span::styled(
                        tr(lang, "shadowed by node.toml", "被 node.toml 覆盖"),
                        Style::default().fg(WARN),
                    ),
                };
                Row::new(vec![
                    Cell::from(Span::styled(
                        service.name.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    Cell::from(service.id.clone()),
                    Cell::from(service.kind.clone()),
                    Cell::from(service.target.clone()),
                    Cell::from(Line::from(source)),
                ])
            })
            .collect();
        let title = match lang {
            Lang::En => format!("Services · {}", snapshot.services.len()),
            Lang::Zh => format!("服务 · {} 个", snapshot.services.len()),
        };
        let table = Table::new(
            rows,
            [
                Constraint::Min(16),
                Constraint::Length(16),
                Constraint::Length(10),
                Constraint::Length(24),
                Constraint::Length(22),
            ],
        )
        .header(header_row(&[
            tr(lang, "Name", "名称"),
            "id",
            tr(lang, "Kind", "类型"),
            tr(lang, "Target", "目标"),
            tr(lang, "From", "来源"),
        ]))
        .block(panel(&title))
        .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD))
        .highlight_symbol(Text::from(Line::from(Span::styled(
            "▍ ",
            Style::default().fg(ACCENT),
        ))));
        frame.render_stateful_widget(table, table_area, &mut self.services);
        let text = tr(
            lang,
            "Apps and the people you share with see these names. Shares name the id, so renaming keeps them; a removed id is not reused on its own.",
            "App 和被分享的人按名称看到这些服务。分享认的是 id，改名不影响分享；删掉的 id 不会自动再用。",
        );
        frame.render_widget(
            Paragraph::new(Line::from(muted(text))).wrap(Wrap { trim: true }),
            note,
        );
    }

    fn draw_account(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let status = &snapshot.status;
        let mut lines = vec![Line::raw("")];
        if let Some(account) = &status.account {
            let how = match account.enrolled_with {
                Some(EnrollMethod::Code) => tr(lang, "with the code it showed", "用节点显示的代码"),
                Some(EnrollMethod::Key) => tr(lang, "with a one-time key", "用一次性密钥"),
                None => "",
            };
            let row = |label: &str, value: String| {
                Line::from(vec![
                    muted(format!("  {}", pad(label, 14))),
                    Span::styled(value, Style::default().fg(TEXT)),
                ])
            };
            lines.push(Line::from(vec![
                Span::raw("  "),
                bold(account.owner_name.clone(), ACCENT),
                muted(format!(
                    "  {}",
                    tr(lang, "owns this node", "是这个节点的主人")
                )),
            ]));
            lines.push(Line::raw(""));
            lines.push(row(
                tr(lang, "Control", "控制端"),
                account.control_url.clone(),
            ));
            lines.push(row(
                tr(lang, "Joined", "加入时间"),
                account
                    .enrolled_at
                    .map(|at| format!("{} UTC  {how}", date(at)))
                    .unwrap_or_else(|| how.to_owned()),
            ));
            lines.push(row(
                tr(lang, "Node key", "节点公钥"),
                status.node_key.clone(),
            ));
            lines.push(Line::raw(""));
            lines.push(Line::from(muted(format!(
                "  {}",
                tr(
                    lang,
                    "Not your account? Someone entered the code first: stop the node, delete node.key and node.json in the data directory, and join again.",
                    "不是你的账号？说明有人抢先输入了代码：停掉节点，删除数据目录里的 node.key 和 node.json，再重新加入。",
                )
            ))));
        } else if let Some(code) = &status.enrolling {
            let left = code.expires_at.saturating_sub(status.now);
            lines.push(Line::from(muted(format!(
                "  {}",
                tr(
                    lang,
                    "Open the app: Settings › Palveni Connect › Add node, and enter",
                    "打开 App：设置 › Palveni Connect › 添加节点，输入",
                )
            ))));
            lines.push(Line::raw(""));
            let big = |text: &str| {
                banner(text).into_iter().map(|line| {
                    let mut spans = vec![Span::raw("    ")];
                    spans.extend(line.spans);
                    Line::from(spans)
                })
            };
            if let Some(short) = &code.short {
                lines.push(Line::from(vec![
                    muted(format!(
                        "  {}",
                        pad(
                            tr(lang, "On this node's network:", "和节点在同一网络时："),
                            28
                        )
                    )),
                    bold(short.clone(), ACCENT),
                ]));
                lines.extend(big(short));
                lines.push(Line::raw(""));
                lines.push(Line::from(vec![
                    muted(format!(
                        "  {}",
                        pad(tr(lang, "Anywhere else:", "在别处："), 28)
                    )),
                    bold(code.full.clone(), ACCENT),
                ]));
                lines.extend(big(&code.full));
            } else {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    bold(code.full.clone(), ACCENT),
                ]));
                lines.extend(big(&code.full));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(muted(format!(
                "  {}",
                match lang {
                    Lang::En => format!(
                        "Valid for {}. Whoever enters the full code first gets this node: keep it to yourself.",
                        duration(lang, left)
                    ),
                    Lang::Zh => format!(
                        "{}内有效。谁先输入完整代码，节点就归谁：不要给别人看。",
                        duration(lang, left)
                    ),
                }
            ))));
        } else {
            lines.push(Line::from(vec![
                Span::raw("  "),
                bold(
                    tr(
                        lang,
                        "This node has not joined an account.",
                        "这个节点还没加入账号。",
                    ),
                    WARN,
                ),
            ]));
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                Span::raw("  "),
                key("c"),
                muted(format!(
                    "  {}",
                    tr(
                        lang,
                        "show a code to enter in the app (16 symbols; the first 8 work on this node's network)",
                        "显示代码，在 App 里输入（16 位；和节点同一网络时前 8 位就够）",
                    )
                )),
            ]));
            lines.push(Line::from(vec![
                Span::raw("  "),
                key("k"),
                muted(format!(
                    "  {}",
                    tr(
                        lang,
                        "enter a one-time key created in the app (pck_…)",
                        "输入在 App 里生成的一次性密钥（pck_…）",
                    )
                )),
            ]));
        }
        if let Some(error) = &status.enroll_error {
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled(
                format!("  {error}"),
                Style::default().fg(BAD),
            )));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(tr(lang, "Account", "账号"))),
            area,
        );
    }

    fn draw_web(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let web = &snapshot.status.web;
        let now = snapshot.status.now;
        let row = |label: &str, value: Span<'static>| {
            Line::from(vec![muted(format!("  {}", pad(label, 14))), value])
        };
        let state = if !web.listening.is_empty() {
            bold(tr(lang, "open", "开放中"), GOOD)
        } else if web.gateway {
            bold(tr(lang, "through the NAS only", "只经 NAS 打开"), INFO)
        } else {
            bold(tr(lang, "closed", "关闭"), MUTED)
        };
        let how = if web.enabled {
            tr(
                lang,
                "always ([web] enabled in node.toml)",
                "一直开着（node.toml 里 [web] enabled）",
            )
            .to_owned()
        } else if let Some(until) = web.open_until {
            match lang {
                Lang::En => format!("for {} more", duration(lang, until.saturating_sub(now))),
                Lang::Zh => format!("还剩 {}", duration(lang, until.saturating_sub(now))),
            }
        } else {
            tr(
                lang,
                "off by default; press o to open it for a while",
                "默认关闭；按 o 临时开放",
            )
            .to_owned()
        };
        let mut lines = vec![
            Line::raw(""),
            row(tr(lang, "Page", "网页"), state),
            row(
                tr(lang, "When", "开放方式"),
                Span::styled(how, Style::default().fg(TEXT)),
            ),
        ];
        if !web.listening.is_empty() {
            lines.push(row(
                tr(lang, "Listening", "监听"),
                Span::styled(web.listening.join("  "), Style::default().fg(TEXT)),
            ));
        }
        if web.gateway {
            lines.push(row(
                tr(lang, "NAS gateway", "NAS 网关"),
                Span::styled(
                    tr(
                        lang,
                        "NAS sign-in, administrators only",
                        "用 NAS 的登录，只有管理员能进",
                    ),
                    Style::default().fg(TEXT),
                ),
            ));
        }
        lines.push(row(
            tr(lang, "Password", "密码"),
            if web.password_set {
                Span::styled(tr(lang, "set", "已设置"), Style::default().fg(GOOD))
            } else {
                Span::styled(
                    tr(
                        lang,
                        "not set: press s for a setup code",
                        "未设置：按 s 生成设置码",
                    ),
                    Style::default().fg(WARN),
                )
            },
        ));
        lines.push(Line::raw(""));
        for text in [
            tr(
                lang,
                "The page answers on this machine and the home network only, never through a tunnel or relay.",
                "网页只在本机和家里的局域网能打开，不会经隧道或中转对外提供。",
            ),
            tr(
                lang,
                "Changing the node lock, leaving the account and opening the page are done here, not on the page.",
                "改节点锁、退出账号、开关网页都在这里做，网页上不能做。",
            ),
        ] {
            lines.push(Line::from(muted(format!("  {text}"))));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(tr(lang, "Web page", "网页管理"))),
            area,
        );
    }

    fn draw_logs(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let visible = self.visible_logs();
        let height = usize::from(area.height.saturating_sub(2));
        let end = visible.len().saturating_sub(self.log_scroll);
        let start = end.saturating_sub(height);
        let lines: Vec<Line<'static>> = visible[start..end]
            .iter()
            .map(|line| {
                let color = if line.line.contains("ERROR") {
                    BAD
                } else if line.line.contains("WARN") {
                    WARN
                } else {
                    TEXT
                };
                Line::from(Span::styled(line.line.clone(), Style::default().fg(color)))
            })
            .collect();
        let title = match (lang, self.warnings_only) {
            (Lang::En, false) => "Log".to_owned(),
            (Lang::En, true) => "Log · warnings and errors".to_owned(),
            (Lang::Zh, false) => "日志".to_owned(),
            (Lang::Zh, true) => "日志 · 只看警告和错误".to_owned(),
        };
        let body = if lines.is_empty() {
            let live = self.snapshot.as_ref().is_some_and(|s| s.live);
            vec![Line::from(muted(if live {
                tr(lang, "Nothing logged yet.", "还没有日志。")
            } else {
                tr(lang, "The node is not running.", "节点没在运行。")
            }))]
        } else {
            lines
        };
        frame.render_widget(Paragraph::new(body).block(panel(&title)), area);
    }
}

fn form_dialog(form: &Form, lang: Lang) -> (String, Vec<Line<'static>>, Color) {
    let title = match form.kind {
        FormKind::AddService => tr(lang, "Add a service", "添加服务"),
        FormKind::Rename(_) => tr(lang, "Rename", "改名"),
        FormKind::Edit(_) => tr(lang, "Target and kind", "目标和类型"),
        FormKind::EnrollKey => tr(lang, "Join with a key", "用密钥加入"),
    };
    let intro = match form.kind {
        FormKind::AddService => tr(
            lang,
            "Any name, in any language; apps show it. The node forwards to host:port and nowhere else.",
            "名称随意，中文也可以，App 里显示的就是它。节点只转发到这个 主机:端口。",
        ),
        FormKind::Rename(_) => tr(
            lang,
            "The id stays, so shares and app settings keep working.",
            "id 不变，分享和 App 里的设置都照常可用。",
        ),
        FormKind::Edit(_) => tr(
            lang,
            "Streams to the old target end. Kinds: http, https, smb, webdav, subsonic, tcp…",
            "正在连旧目标的连接会断开。类型：http、https、smb、webdav、subsonic、tcp…",
        ),
        FormKind::EnrollKey => tr(
            lang,
            "Created in the app: Settings › Palveni Connect › Add node › Enrollment key. It works once.",
            "在 App 里生成：设置 › Palveni Connect › 添加节点 › 生成加入密钥。只能用一次。",
        ),
    };
    let mut lines = vec![Line::from(muted(intro)), Line::raw("")];
    for (index, field) in form.fields.iter().enumerate() {
        let active = index == form.focus;
        let style = if active {
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT)
        };
        let label = pad(tr(lang, field.label.0, field.label.1), 22);
        let shown = if field.secret {
            "•".repeat(field.value.chars().count())
        } else {
            field.value.clone()
        };
        lines.push(Line::from(vec![
            muted(label),
            Span::styled(
                if active { "▸ " } else { "  " },
                Style::default().fg(ACCENT),
            ),
            Span::styled(format!("{shown}{}", if active { "▏" } else { "" }), style),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        key("tab"),
        muted(format!(" {}    ", tr(lang, "next field", "切换输入框"))),
        key("enter"),
        muted(format!(" {}    ", tr(lang, "save", "确定"))),
        key("esc"),
        muted(format!(" {}", tr(lang, "cancel", "取消"))),
    ]));
    (title.to_owned(), lines, ACCENT)
}

fn draw_modal(frame: &mut Frame<'_>, modal: &Modal, lang: Lang) {
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(90);
    let (title, lines, border) = match modal {
        Modal::Form(form) => form_dialog(form, lang),
        Modal::WebOpen { choice } => {
            let options = [
                ("1", tr(lang, "Open for 1 hour", "开放 1 小时")),
                ("4", tr(lang, "Open for 4 hours", "开放 4 小时")),
                ("c", tr(lang, "Close now", "立即关闭")),
            ];
            let mut lines = vec![
                Line::from(muted(tr(
                    lang,
                    "On the addresses in [web] listen (loopback or home network only); it closes by itself.",
                    "监听 [web] listen 里的地址（只限本机或局域网），到点自动关闭。",
                ))),
                Line::raw(""),
            ];
            for (index, (cap, label)) in options.into_iter().enumerate() {
                let active = index == *choice;
                lines.push(Line::from(vec![
                    Span::styled(
                        if active { "▸ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    key(cap),
                    Span::styled(
                        format!(" {label}"),
                        if active {
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(TEXT)
                        },
                    ),
                ]));
            }
            (tr(lang, "Web page", "网页管理").to_owned(), lines, WARN)
        }
        Modal::ConfirmResetPassword => (
            tr(lang, "Forget the password", "清除密码").to_owned(),
            vec![
                Line::raw(""),
                Line::from(Span::styled(
                    tr(
                        lang,
                        "Everyone is signed out; the page asks for a setup code again.",
                        "所有人都会退出登录；网页会重新要求输入设置码。",
                    ),
                    Style::default().fg(TEXT),
                )),
                Line::raw(""),
                Line::from(vec![
                    key("y"),
                    muted(format!(" {}    ", tr(lang, "forget", "清除"))),
                    key("n"),
                    muted(format!(" {}", tr(lang, "cancel", "取消"))),
                ]),
            ],
            BAD,
        ),
        Modal::SetupCode { code, expires_at } => {
            let mut lines = vec![Line::from(muted(tr(
                lang,
                "Enter it on the page with a new password. It works once and is valid for 24 hours.",
                "在网页上和新密码一起输入。只能用一次，24 小时内有效。",
            )))];
            lines.extend(banner(code).into_iter().map(|line| {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(line.spans);
                Line::from(spans)
            }));
            lines.push(Line::from(vec![
                Span::raw("  "),
                bold(code.clone(), ACCENT),
            ]));
            lines.push(Line::from(muted(format!(
                "  {}",
                match lang {
                    Lang::En => format!("until {} UTC", date(*expires_at)),
                    Lang::Zh => format!("有效至 {} UTC", date(*expires_at)),
                }
            ))));
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                key(tr(lang, "any key", "任意键")),
                muted(format!(" {}", tr(lang, "close", "关闭"))),
            ]));
            (tr(lang, "Setup code", "设置码").to_owned(), lines, ACCENT)
        }
        Modal::ConfirmRemove { name, .. } => (
            tr(lang, "Remove a service", "删除服务").to_owned(),
            vec![
                Line::raw(""),
                Line::from(Span::styled(
                    match lang {
                        Lang::En => format!("Stop offering {name}? Streams to it end now."),
                        Lang::Zh => format!("不再提供「{name}」？正在用它的连接会立即断开。"),
                    },
                    Style::default().fg(TEXT),
                )),
                Line::raw(""),
                Line::from(vec![
                    key("y"),
                    muted(format!(" {}    ", tr(lang, "remove", "删除"))),
                    key("n"),
                    muted(format!(" {}", tr(lang, "cancel", "取消"))),
                ]),
            ],
            BAD,
        ),
        Modal::Probe { found, selected } => {
            let mut lines = vec![
                Line::from(muted(tr(
                    lang,
                    "Found on this machine (nothing else on the network was scanned):",
                    "在本机找到（没有扫描网络里的其他设备）：",
                ))),
                Line::raw(""),
            ];
            for (index, service) in found.iter().enumerate() {
                let active = index == *selected;
                let style = if active {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(TEXT)
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        if active { "▸ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(pad(&service.name, 22), style),
                    muted(format!("{}{}", pad(&service.target, 24), service.kind)),
                ]));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                key("↑ ↓"),
                muted(format!(" {}    ", tr(lang, "choose", "选择"))),
                key("enter"),
                muted(format!(" {}    ", tr(lang, "add…", "添加…"))),
                key("esc"),
                muted(format!(" {}", tr(lang, "close", "关闭"))),
            ]));
            (
                tr(lang, "Services on this machine", "本机的服务").to_owned(),
                lines,
                ACCENT,
            )
        }
        Modal::Update(view) => {
            let latest = view
                .latest_version
                .as_deref()
                .unwrap_or(&view.current_version);
            let mut lines = vec![
                Line::raw(""),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("v{}", view.current_version),
                        Style::default().fg(MUTED),
                    ),
                    muted("  →  "),
                    bold(format!("v{latest}"), ACCENT),
                ]),
                Line::raw(""),
            ];
            if view.can_self_update {
                if let Some(asset) = &view.asset_name {
                    lines.push(Line::from(muted(format!("  {asset} · SHA-256"))));
                    lines.push(Line::raw(""));
                }
                lines.push(Line::from(vec![
                    key("y"),
                    muted(format!(
                        " {}    ",
                        tr(lang, "update & restart", "更新并重启")
                    )),
                    key("n"),
                    muted(format!(" {}", tr(lang, "cancel", "取消"))),
                ]));
            } else {
                if let Some(cmd) = &view.manual_command {
                    lines.push(Line::from(Span::styled(
                        format!("  {cmd}"),
                        Style::default().fg(TEXT),
                    )));
                } else if let Some(url) = view.asset_url.as_ref().or(view.release_url.as_ref()) {
                    lines.push(Line::from(Span::styled(
                        format!("  {url}"),
                        Style::default().fg(TEXT),
                    )));
                }
                lines.push(Line::raw(""));
                lines.push(Line::from(vec![
                    key(tr(lang, "any key", "任意键")),
                    muted(format!(" {}", tr(lang, "close", "关闭"))),
                ]));
            }
            (
                tr(lang, "Update node", "节点更新").to_owned(),
                lines,
                ACCENT,
            )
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
