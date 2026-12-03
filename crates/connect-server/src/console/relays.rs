//! Live relay figures: the relay panel of the Overview page and the Edge
//! relays page. Every figure is a total per relay (clients connected now,
//! version, heartbeat, uptime, and for edges the round trip of their
//! heartbeat to this server); nothing is shown per account or per client.

use palveni_connect_proto::api::{EdgeView, RelayTier};
use palveni_connect_proto::time::unix_now;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use super::draw::{edge_state, header_row, muted, panel, spans_cell, table};
use super::text::{Lang, age, date, duration, tr};
use super::theme::{ACCENT, DIM, GOOD, INFO, MUTED, TEXT, pill};
use super::{App, Tab};
use crate::store::relay_status::RelayStatus;

/// Clients of one tier of one relay process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Figure {
    /// The process runs no relay of this tier.
    NotRun,
    /// It does, but has not reported lately.
    Unknown,
    Clients(u64),
}

/// One relay process: this server or an edge.
struct RelayLine {
    name: String,
    state: (&'static str, Color),
    signal: Figure,
    data: Figure,
    reported_at: Option<u64>,
    started_at: Option<u64>,
    control_rtt_ms: Option<u64>,
    version: Option<String>,
    /// The figures are current (the process reported recently).
    live: bool,
}

fn figure(runs: bool, live: bool, clients: Option<u64>) -> Figure {
    match (runs, live, clients) {
        (false, _, _) => Figure::NotRun,
        (true, true, Some(clients)) => Figure::Clients(clients),
        _ => Figure::Unknown,
    }
}

fn local_line(lang: Lang, status: Option<&RelayStatus>, now: u64) -> RelayLine {
    let name = tr(lang, "this server", "本服务器").to_owned();
    let Some(status) = status else {
        return RelayLine {
            name,
            state: (tr(lang, "no report", "未上报"), MUTED),
            signal: Figure::Unknown,
            data: Figure::Unknown,
            reported_at: None,
            started_at: None,
            control_rtt_ms: None,
            version: None,
            live: false,
        };
    };
    let live = status.fresh(now);
    RelayLine {
        name,
        state: if live {
            (tr(lang, "running", "运行中"), GOOD)
        } else {
            (tr(lang, "stopped", "未运行"), MUTED)
        },
        signal: figure(status.signal_clients.is_some(), live, status.signal_clients),
        data: figure(status.data_clients.is_some(), live, status.data_clients),
        reported_at: Some(status.reported_at),
        started_at: status.started_at,
        control_rtt_ms: None,
        version: status.version.clone(),
        live,
    }
}

fn edge_line(lang: Lang, edge: &EdgeView) -> RelayLine {
    let live = edge.enabled && edge.online;
    let runs = |tier: RelayTier| edge.relays.iter().any(|relay| relay.tier == tier);
    let clients = |tier: RelayTier| {
        edge.clients
            .iter()
            .find(|entry| entry.tier == tier)
            .map(|entry| entry.clients)
    };
    RelayLine {
        name: edge.name.clone(),
        state: edge_state(edge, lang),
        signal: figure(runs(RelayTier::Signal), live, clients(RelayTier::Signal)),
        data: figure(runs(RelayTier::Data), live, clients(RelayTier::Data)),
        reported_at: edge.last_seen_at,
        started_at: edge.started_at,
        control_rtt_ms: edge.control_rtt_ms,
        version: edge.version.clone(),
        live,
    }
}

fn figure_cell(figure: Figure) -> Cell<'static> {
    match figure {
        Figure::Clients(clients) => Cell::from(Span::styled(
            clients.to_string(),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        )),
        Figure::NotRun | Figure::Unknown => Cell::from(Span::styled("—", Style::default().fg(DIM))),
    }
}

fn dash() -> Cell<'static> {
    Cell::from(Span::styled("—", Style::default().fg(DIM)))
}

impl RelayLine {
    /// Heartbeat, uptime, round trip and version cells.
    fn timing_cells(&self, lang: Lang, now: u64) -> [Cell<'static>; 4] {
        [
            self.reported_at
                .map_or_else(dash, |at| Cell::from(muted(age(lang, now, at)))),
            match self.started_at.filter(|_| self.live) {
                Some(started) => Cell::from(duration(lang, now.saturating_sub(started))),
                None => dash(),
            },
            match self.control_rtt_ms.filter(|_| self.live) {
                Some(rtt) => {
                    Cell::from(Span::styled(format!("{rtt} ms"), Style::default().fg(INFO)))
                }
                None => dash(),
            },
            self.version
                .clone()
                .map_or_else(dash, |version| Cell::from(muted(version))),
        ]
    }
}

impl App {
    fn relay_lines(&self, now: u64) -> Vec<RelayLine> {
        let mut lines = vec![local_line(self.lang, self.snapshot.local.as_ref(), now)];
        lines.extend(
            self.snapshot
                .edges
                .iter()
                // An invitation nobody redeemed is no relay yet.
                .filter(|edge| !edge.relays.is_empty())
                .map(|edge| edge_line(self.lang, edge)),
        );
        lines
    }

    /// The Overview's panel: every relay with its clients and timings.
    pub(super) fn draw_relay_panel(&self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let rows: Vec<Row<'static>> = self
            .relay_lines(now)
            .into_iter()
            .map(|line| {
                let [heartbeat, uptime, rtt, version] = line.timing_cells(lang, now);
                Row::new(vec![
                    spans_cell(vec![
                        Span::styled("● ", Style::default().fg(line.state.1)),
                        Span::styled(
                            line.name.clone(),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                    ]),
                    figure_cell(line.signal),
                    figure_cell(line.data),
                    heartbeat,
                    uptime,
                    rtt,
                    version,
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(13),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(9),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Min(5),
        ];
        let header = match lang {
            Lang::En => header_row(&[
                "Relay",
                "Signal",
                "Data",
                "Heartbeat",
                "Uptime",
                "RTT",
                "Version",
            ]),
            Lang::Zh => header_row(&["中转", "信令", "数据", "心跳", "运行时长", "往返", "版本"]),
        };
        frame.render_widget(
            Table::new(rows, widths.to_vec())
                .header(header)
                .block(panel(tr(
                    lang,
                    "Relays · clients connected now",
                    "中转 · 当前连接的客户端",
                ))),
            area,
        );
    }

    /// The Edge relays page: this server's relays, the edges, and the
    /// selected edge's addresses.
    pub(super) fn draw_edges(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let wanted = u16::try_from(self.snapshot.edges.len())
            .unwrap_or(u16::MAX)
            .saturating_add(5)
            .max(7);
        let [local, edges, details] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(wanted.min(area.height.saturating_sub(9).max(7))),
            Constraint::Min(6),
        ])
        .areas(area);
        self.draw_local_summary(frame, local, now);

        let rows: Vec<Row<'static>> = self
            .snapshot
            .edges
            .iter()
            .map(|edge| {
                let line = edge_line(lang, edge);
                let [heartbeat, uptime, rtt, version] = line.timing_cells(lang, now);
                Row::new(vec![
                    Cell::from(Span::styled(
                        edge.name.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    Cell::from(edge.region.clone().unwrap_or_default()),
                    spans_cell(pill(line.state.0, line.state.1)),
                    figure_cell(line.signal),
                    figure_cell(line.data),
                    heartbeat,
                    uptime,
                    rtt,
                    version,
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(12),
            Constraint::Length(8),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Length(10),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Min(7),
        ];
        let header = match lang {
            Lang::En => header_row(&[
                "Edge",
                "Region",
                "Status",
                "Signal",
                "Data",
                "Heartbeat",
                "Uptime",
                "RTT",
                "Version",
            ]),
            Lang::Zh => header_row(&[
                "边缘",
                "地区",
                "状态",
                "信令",
                "数据",
                "最近心跳",
                "运行时长",
                "往返",
                "版本",
            ]),
        };
        let title = match lang {
            Lang::En => format!(
                "Edge relays ({})  ·  Signal / Data: clients connected now",
                self.snapshot.edges.len()
            ),
            Lang::Zh => format!(
                "边缘中转（{}）  ·  信令 / 数据：当前连接的客户端数",
                self.snapshot.edges.len()
            ),
        };
        let table = table(title, header, rows, &widths);
        frame.render_stateful_widget(table, edges, &mut self.tables[Tab::Edges.index()]);
        self.draw_edge_details(frame, details, now);
    }

    fn draw_local_summary(&self, frame: &mut Frame<'_>, area: Rect, now: u64) {
        let lang = self.lang;
        let line = local_line(lang, self.snapshot.local.as_ref(), now);
        let mut spans = pill(line.state.0, line.state.1);
        let separator = || muted("  ·  ");
        for (tier, figure) in [
            (tr(lang, "signal", "信令"), line.signal),
            (tr(lang, "data", "数据"), line.data),
        ] {
            spans.push(separator());
            spans.push(muted(format!("{tier} ")));
            spans.push(match figure {
                Figure::Clients(clients) => Span::styled(
                    match lang {
                        Lang::En if clients == 1 => "1 client".to_owned(),
                        Lang::En => format!("{clients} clients"),
                        Lang::Zh => format!("{clients} 个客户端"),
                    },
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Figure::NotRun => muted(tr(lang, "not run here", "本机未运行")),
                Figure::Unknown => muted("—"),
            });
        }
        if let Some(version) = &line.version {
            spans.push(separator());
            spans.push(muted(format!("v{version}")));
        }
        if let Some(started) = line.started_at.filter(|_| line.live) {
            spans.push(separator());
            spans.push(muted(match lang {
                Lang::En => format!("up {}", duration(lang, now.saturating_sub(started))),
                Lang::Zh => format!("已运行 {}", duration(lang, now.saturating_sub(started))),
            }));
        }
        if let Some(at) = line.reported_at {
            spans.push(separator());
            spans.push(muted(match lang {
                Lang::En => format!("reported {}", age(lang, now, at)),
                Lang::Zh => format!("{}上报", age(lang, now, at)),
            }));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).block(panel(tr(
                lang,
                "This server's relays",
                "本服务器的中转",
            ))),
            area,
        );
    }

    fn draw_edge_details(&self, frame: &mut Frame<'_>, area: Rect, now: u64) {
        let lang = self.lang;
        let selected = self.tables[Tab::Edges.index()]
            .selected()
            .and_then(|index| self.snapshot.edges.get(index));
        let mut lines = Vec::new();
        let title = match selected {
            Some(edge) => {
                for relay in &edge.relays {
                    let tier = match relay.tier {
                        RelayTier::Signal => tr(lang, "signal", "信令"),
                        RelayTier::Data => tr(lang, "data", "数据"),
                    };
                    lines.push(Line::from(vec![
                        muted(format!("{tier:<8}")),
                        Span::styled(relay.url.clone(), Style::default().fg(INFO)),
                    ]));
                }
                if edge.relays.is_empty() {
                    lines.push(Line::from(muted(tr(
                        lang,
                        "Not joined yet: the edge has not used its join token.",
                        "尚未加入：边缘还没有使用它的加入令牌。",
                    ))));
                }
                let mut facts = vec![match lang {
                    Lang::En => format!("invited {} UTC", date(edge.created_at)),
                    Lang::Zh => format!("{} (UTC) 邀请", date(edge.created_at)),
                }];
                if let Some(started) = edge.started_at.filter(|_| edge.online) {
                    facts.push(match lang {
                        Lang::En => format!(
                            "running since {} UTC ({})",
                            date(started),
                            duration(lang, now.saturating_sub(started))
                        ),
                        Lang::Zh => format!(
                            "{} (UTC) 起运行（{}）",
                            date(started),
                            duration(lang, now.saturating_sub(started))
                        ),
                    });
                }
                lines.push(Line::from(muted(facts.join("  ·  "))));
                match lang {
                    Lang::En => format!("{} · addresses", edge.name),
                    Lang::Zh => format!("{} · 地址", edge.name),
                }
            }
            None => {
                lines.push(Line::from(muted(tr(
                    lang,
                    "No edge relays yet. Press i to invite one in another region.",
                    "还没有边缘中转。按 i 在其他地区邀请一个。",
                ))));
                tr(lang, "Addresses", "地址").to_owned()
            }
        };
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled("▸ ", Style::default().fg(ACCENT)),
            muted(tr(
                lang,
                "RTT is measured by each edge on its own heartbeat to this server. No latencies of apps or accounts are collected.",
                "往返时间由各边缘在向本服务器发送心跳时自行测得。不收集任何 App 或账号的延迟。",
            )),
        ]));
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(panel(&title)),
            area,
        );
    }
}
