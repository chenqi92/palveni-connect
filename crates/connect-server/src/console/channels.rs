//! The Channels page: registration channels, their invite codes, and the
//! forms that create them.

use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, ChannelView, DataRelayMode, InviteCreate, InviteState, InviteView,
    RegistrationMode,
};
use palveni_connect_proto::time::unix_now;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Wrap};
use rusqlite::Connection;

use super::draw::{header_row, muted, panel, spans_cell, table};
use super::text::{Lang, date, tr};
use super::theme::{ACCENT, BAD, DIM, GOOD, INFO, MUTED, TEXT, WARN, key, pill};
use super::{Action, App, Modal, Tab};
use crate::error::{Error, Result};
use crate::ops;
use crate::store::users::User;

/// Which form is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormKind {
    AddChannel,
    CreateInvite,
}

#[derive(Debug, Clone)]
pub(super) struct Field {
    pub label: (&'static str, &'static str),
    pub value: String,
    pub digits_only: bool,
    pub max_chars: usize,
}

impl Field {
    fn text(label: (&'static str, &'static str), max_chars: usize) -> Self {
        Self {
            label,
            value: String::new(),
            digits_only: false,
            max_chars,
        }
    }

    fn number(label: (&'static str, &'static str)) -> Self {
        Self {
            label,
            value: String::new(),
            digits_only: true,
            max_chars: 9,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Form {
    pub kind: FormKind,
    /// The channel an invite is for (its name).
    pub channel: String,
    pub fields: Vec<Field>,
    pub focus: usize,
}

impl Form {
    pub fn add_channel() -> Self {
        Self {
            kind: FormKind::AddChannel,
            channel: String::new(),
            fields: vec![
                Field::text(("Name", "名称"), 32),
                Field::text(("Note", "备注"), 60),
                Field::number(("Max accounts", "账号上限")),
            ],
            focus: 0,
        }
    }

    pub fn create_invite(channel: &str) -> Self {
        Self {
            kind: FormKind::CreateInvite,
            channel: channel.to_owned(),
            fields: vec![
                Field::number(("Sign-ups", "可注册次数")),
                Field::number(("Valid days", "有效天数")),
            ],
            focus: 0,
        }
    }

    fn number(&self, index: usize) -> std::result::Result<Option<u64>, ()> {
        let value = self.fields[index].value.trim();
        if value.is_empty() {
            Ok(None)
        } else {
            value.parse().map(Some).map_err(drop)
        }
    }
}

/// "on", "off" or "inherit (on)" for an account's data relay.
pub(super) fn mode_label(lang: Lang, user: &User) -> String {
    match (user.data_relay_mode, lang) {
        (DataRelayMode::On, _) => tr(lang, "on", "开").to_owned(),
        (DataRelayMode::Off, _) => tr(lang, "off", "关").to_owned(),
        (DataRelayMode::Inherit, Lang::En) => format!(
            "inherit ({})",
            if user.channel_data_relay { "on" } else { "off" }
        ),
        (DataRelayMode::Inherit, Lang::Zh) => format!(
            "跟随渠道（{}）",
            if user.channel_data_relay {
                "开"
            } else {
                "关"
            }
        ),
    }
}

/// The data-relay cell of the Accounts page.
pub(super) fn mode_cell(lang: Lang, user: &User) -> Cell<'static> {
    match user.data_relay_mode {
        DataRelayMode::On => spans_cell(pill(tr(lang, "on", "开"), INFO)),
        DataRelayMode::Off => spans_cell(pill(tr(lang, "off", "关"), BAD)),
        DataRelayMode::Inherit => {
            let (mark, color) = if user.channel_data_relay {
                (tr(lang, "on", "开"), INFO)
            } else {
                (tr(lang, "off", "关"), DIM)
            };
            spans_cell(vec![
                Span::styled("↳ ", Style::default().fg(DIM)),
                muted(tr(lang, "inherit ", "跟随 ")),
                Span::styled(mark, Style::default().fg(color)),
            ])
        }
    }
}

fn on_off(lang: Lang, on: bool, color: Color) -> Cell<'static> {
    if on {
        spans_cell(pill(tr(lang, "on", "开"), color))
    } else {
        Cell::from(Span::styled(
            format!("○ {}", tr(lang, "off", "关")),
            Style::default().fg(DIM),
        ))
    }
}

fn invite_state(lang: Lang, state: InviteState) -> (&'static str, Color) {
    match state {
        InviteState::Active => (tr(lang, "active", "可用"), GOOD),
        InviteState::UsedUp => (tr(lang, "used up", "已用完"), MUTED),
        InviteState::Expired => (tr(lang, "expired", "已过期"), WARN),
        InviteState::Revoked => (tr(lang, "revoked", "已作废"), BAD),
    }
}

fn limit(value: Option<u64>) -> String {
    value.map_or("∞".to_owned(), |n| n.to_string())
}

/// `ci_…1a2b3c4d`: enough to tell invites apart.
fn short_id(id: &str) -> String {
    let tail: String = id
        .chars()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("ci_…{tail}")
}

/// Runs a channel or invite action; returns the status line.
pub(super) fn apply(
    c: &mut Connection,
    action: &Action,
    id: &str,
    lang: Lang,
    now: u64,
) -> Result<String> {
    if let Action::RevokeInvite(_) = action {
        ops::channels::revoke_invite(c, None, id, now)?;
        return Ok(tr(lang, "Invite code revoked", "邀请码已作废").to_owned());
    }
    let channel = ops::channels::view(c, id, now)?;
    let patch = match action {
        Action::ToggleChannelRelay(_) => ChannelPatch {
            data_relay: Some(!channel.data_relay),
            ..ChannelPatch::default()
        },
        Action::ToggleChannelSignup(_) => ChannelPatch {
            signup_enabled: Some(!channel.signup_enabled),
            ..ChannelPatch::default()
        },
        Action::ToggleChannelDisabled(_) => ChannelPatch {
            disabled: Some(!channel.disabled),
            ..ChannelPatch::default()
        },
        _ => return Err(Error::NotFound),
    };
    let after = ops::channels::patch(c, None, id, &patch, now)?;
    let state = |on: bool| match (lang, on) {
        (Lang::En, true) => "on",
        (Lang::En, false) => "off",
        (Lang::Zh, true) => "开",
        (Lang::Zh, false) => "关",
    };
    Ok(match lang {
        Lang::En => format!(
            "{}: {}, sign-up {}, data relay {}. A running server applies it within 15 seconds.",
            after.name,
            if after.disabled {
                "disabled"
            } else {
                "enabled"
            },
            state(after.signup_enabled),
            state(after.data_relay),
        ),
        Lang::Zh => format!(
            "{}：{}，注册{}，数据中转{}。运行中的服务在 15 秒内生效。",
            after.name,
            if after.disabled {
                "已停用"
            } else {
                "启用中"
            },
            state(after.signup_enabled),
            state(after.data_relay),
        ),
    })
}

impl App {
    pub(super) fn on_channels_key(&mut self, code: KeyCode) {
        let lang = self.lang;
        if self.invite_focus {
            match code {
                KeyCode::Enter | KeyCode::Backspace => self.invite_focus = false,
                KeyCode::Char('x') => {
                    if let Some(invite) = self.selected_invite()
                        && invite.state == InviteState::Active
                    {
                        let action = Action::RevokeInvite(invite.id.clone());
                        self.confirm(
                            tr(lang, "Revoke this invite code?", "作废这个邀请码？").to_owned(),
                            tr(
                                lang,
                                "Nobody can sign up with it any more. Accounts created with it stay.",
                                "之后不能再用它注册，已用它建好的账号不受影响。",
                            )
                            .to_owned(),
                            action,
                            true,
                        );
                    }
                }
                _ => {}
            }
            return;
        }
        match code {
            KeyCode::Char('n') => self.modal = Some(Modal::Form(Form::add_channel())),
            KeyCode::Enter => {
                if !self.selected_invites().is_empty() {
                    self.invite_focus = true;
                }
            }
            KeyCode::Char('i') => {
                if let Some(channel) = self.selected_channel() {
                    self.modal = Some(Modal::Form(Form::create_invite(&channel.name)));
                }
            }
            KeyCode::Char('s') => {
                if let Some(channel) = self.selected_channel() {
                    let action = Action::ToggleChannelSignup(channel.id.clone());
                    self.apply(action);
                }
            }
            KeyCode::Char('r') => {
                if let Some(channel) = self.selected_channel().cloned() {
                    let (title, message) = relay_question(lang, &channel);
                    let action = Action::ToggleChannelRelay(channel.id);
                    self.confirm(title, message, action, channel.data_relay);
                }
            }
            KeyCode::Char('d') => {
                if let Some(channel) = self.selected_channel().cloned() {
                    let (title, message) = match (lang, channel.disabled) {
                        (Lang::En, false) => (
                            format!("Disable channel {}?", channel.name),
                            format!(
                                "Its invite codes stop working and it grants no data relay. Its {} accounts keep working.",
                                channel.accounts
                            ),
                        ),
                        (Lang::En, true) => (
                            format!("Enable channel {}?", channel.name),
                            "Its invite codes work again while sign-up is on.".to_owned(),
                        ),
                        (Lang::Zh, false) => (
                            format!("停用渠道 {}？", channel.name),
                            format!(
                                "它的邀请码失效，也不再给数据中转；渠道里的 {} 个账号照常使用。",
                                channel.accounts
                            ),
                        ),
                        (Lang::Zh, true) => (
                            format!("启用渠道 {}？", channel.name),
                            "注册开关打开时，它的邀请码重新可用。".to_owned(),
                        ),
                    };
                    let action = Action::ToggleChannelDisabled(channel.id);
                    self.confirm(title, message, action, !channel.disabled);
                }
            }
            _ => {}
        }
    }

    pub(super) fn on_form_key(&mut self, mut form: Form, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Tab | KeyCode::Down => form.focus = (form.focus + 1) % form.fields.len(),
            KeyCode::BackTab | KeyCode::Up => {
                form.focus = (form.focus + form.fields.len() - 1) % form.fields.len();
            }
            KeyCode::Backspace => {
                form.fields[form.focus].value.pop();
            }
            KeyCode::Enter => {
                self.submit(form);
                return;
            }
            KeyCode::Char(c) if !c.is_control() => {
                let field = &mut form.fields[form.focus];
                if (!field.digits_only || c.is_ascii_digit())
                    && field.value.chars().count() < field.max_chars
                {
                    field.value.push(c);
                }
            }
            _ => {}
        }
        self.modal = Some(Modal::Form(form));
    }

    fn submit(&mut self, form: Form) {
        let lang = self.lang;
        let now = unix_now();
        let not_a_number = || {
            tr(
                lang,
                "Limits are whole numbers, or empty for none.",
                "上限要填整数，留空表示不限。",
            )
            .to_owned()
        };
        match form.kind {
            FormKind::AddChannel => {
                let Ok(max_accounts) = form.number(2) else {
                    self.say(not_a_number(), false);
                    self.modal = Some(Modal::Form(form));
                    return;
                };
                let note = form.fields[1].value.trim();
                let request = ChannelCreate {
                    name: form.fields[0].value.trim().to_owned(),
                    note: (!note.is_empty()).then(|| note.to_owned()),
                    data_relay: false,
                    max_accounts,
                };
                match self
                    .store
                    .call_blocking(|c| ops::channels::create(c, None, &request, now))
                {
                    Ok(created) => {
                        let message = match lang {
                            Lang::En => format!(
                                "Channel {} created. Press i to make an invite code.",
                                created.name
                            ),
                            Lang::Zh => format!("渠道 {} 已创建，按 i 生成邀请码。", created.name),
                        };
                        self.say(message, true);
                        self.refresh();
                        let index = self
                            .snapshot
                            .channels
                            .iter()
                            .position(|channel| channel.id == created.id);
                        self.tables[Tab::Channels.index()].select(index);
                    }
                    Err(error) => {
                        self.say(error.to_string(), false);
                        self.modal = Some(Modal::Form(form));
                    }
                }
            }
            FormKind::CreateInvite => {
                let (Ok(max_uses), Ok(days)) = (form.number(0), form.number(1)) else {
                    self.say(not_a_number(), false);
                    self.modal = Some(Modal::Form(form));
                    return;
                };
                let request = InviteCreate {
                    max_uses,
                    valid_days: days.map(|days| u32::try_from(days).unwrap_or(u32::MAX)),
                };
                let channel = form.channel.clone();
                match self.store.call_blocking(|c| {
                    ops::channels::create_invite(c, None, &channel, &request, now)
                }) {
                    Ok(created) => {
                        let limits = invite_limits(lang, &created.invite);
                        self.modal = Some(Modal::InviteCode {
                            channel,
                            code: created.code,
                            limits,
                        });
                        self.refresh();
                    }
                    Err(error) => {
                        self.say(error.to_string(), false);
                        self.modal = Some(Modal::Form(form));
                    }
                }
            }
        }
    }

    pub(super) fn draw_channels(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        // The channel list as tall as it needs (borders, header and its
        // gap), at most half the page; the codes get the rest.
        let wanted = u16::try_from(self.snapshot.channels.len())
            .unwrap_or(u16::MAX)
            .saturating_add(5)
            .max(7);
        let [top, bottom] = Layout::vertical([
            Constraint::Length(wanted.min(area.height / 2)),
            Constraint::Min(5),
        ])
        .areas(area);
        let rows: Vec<Row<'static>> = self
            .snapshot
            .channels
            .iter()
            .map(|channel| {
                let accounts = match channel.max_accounts {
                    Some(max) => format!("{} / {max}", channel.accounts),
                    None => channel.accounts.to_string(),
                };
                Row::new(vec![
                    Cell::from(Span::styled(
                        channel.name.clone(),
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    )),
                    if channel.disabled {
                        spans_cell(pill(tr(lang, "disabled", "已停用"), BAD))
                    } else {
                        spans_cell(pill(tr(lang, "enabled", "启用"), GOOD))
                    },
                    on_off(lang, channel.signup_enabled && !channel.disabled, GOOD),
                    on_off(lang, channel.data_relay && !channel.disabled, ACCENT),
                    Cell::from(accounts),
                    Cell::from(Span::styled(
                        channel.active_invites.to_string(),
                        Style::default().fg(if channel.active_invites > 0 {
                            INFO
                        } else {
                            DIM
                        }),
                    )),
                    Cell::from(muted(channel.note.clone().unwrap_or_default())),
                ])
            })
            .collect();
        let registration_open = self
            .snapshot
            .settings
            .as_ref()
            .is_some_and(|s| s.registration == RegistrationMode::Open);
        let title = match (lang, registration_open) {
            (Lang::En, false) => format!(
                "Registration channels ({})  ·  registration closed: invite codes only",
                self.snapshot.channels.len()
            ),
            (Lang::En, true) => format!(
                "Registration channels ({})  ·  registration open: invite codes optional",
                self.snapshot.channels.len()
            ),
            (Lang::Zh, false) => format!(
                "注册渠道（{}）  ·  注册已关闭：只能凭邀请码注册",
                self.snapshot.channels.len()
            ),
            (Lang::Zh, true) => format!(
                "注册渠道（{}）  ·  注册已开放：邀请码可填可不填",
                self.snapshot.channels.len()
            ),
        };
        if rows.is_empty() {
            frame.render_widget(
                Paragraph::new(muted(tr(
                    lang,
                    "No channels yet. Press n to create one; people then sign up with its invite codes.",
                    "还没有渠道。按 n 新建一个，之后大家凭它的邀请码注册。",
                )))
                .wrap(Wrap { trim: false })
                .block(panel(&title)),
                area,
            );
            return;
        }
        let widths = [
            Constraint::Length(16),
            Constraint::Length(12),
            Constraint::Length(9),
            Constraint::Length(11),
            Constraint::Length(10),
            Constraint::Length(8),
            Constraint::Min(10),
        ];
        let header = match lang {
            Lang::En => header_row(&[
                "Channel",
                "Status",
                "Sign-up",
                "Data relay",
                "Accounts",
                "Codes",
                "Note",
            ]),
            Lang::Zh => header_row(&[
                "渠道",
                "状态",
                "注册",
                "数据中转",
                "账号数",
                "邀请码",
                "备注",
            ]),
        };
        let mut channels = table(title, header, rows, &widths);
        if self.invite_focus {
            channels = channels.row_highlight_style(Style::default().fg(ACCENT));
        }
        frame.render_stateful_widget(channels, top, &mut self.tables[Tab::Channels.index()]);
        self.draw_invites(frame, bottom);
    }

    fn draw_invites(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let lang = self.lang;
        let now = unix_now();
        let name = self
            .selected_channel()
            .map(|channel| channel.name.clone())
            .unwrap_or_default();
        let invites = self.selected_invites().to_vec();
        let title = match lang {
            Lang::En => format!("Invite codes of {name} ({})", invites.len()),
            Lang::Zh => format!("{name} 的邀请码（{}）", invites.len()),
        };
        if invites.is_empty() {
            frame.render_widget(
                Paragraph::new(muted(tr(
                    lang,
                    "No invite codes yet. Press i to create one; it is shown once.",
                    "还没有邀请码。按 i 生成一个，只显示一次。",
                )))
                .wrap(Wrap { trim: false })
                .block(panel(&title)),
                area,
            );
            return;
        }
        let rows: Vec<Row<'static>> = invites
            .iter()
            .map(|invite| {
                let (label, color) = invite_state(lang, invite.state);
                Row::new(vec![
                    Cell::from(muted(short_id(&invite.id))),
                    spans_cell(pill(label, color)),
                    Cell::from(format!("{} / {}", invite.uses, limit(invite.max_uses))),
                    Cell::from(muted(invite.expires_at.map_or_else(
                        || tr(lang, "never", "长期有效").to_owned(),
                        |at| {
                            if at <= now {
                                date(at)
                            } else {
                                format!("{} ({})", date(at), days_left(lang, now, at))
                            }
                        },
                    ))),
                    Cell::from(muted(date(invite.created_at))),
                ])
            })
            .collect();
        let widths = [
            Constraint::Length(14),
            Constraint::Length(12),
            Constraint::Length(10),
            Constraint::Length(31),
            Constraint::Min(17),
        ];
        let header = match lang {
            Lang::En => header_row(&["Invite", "State", "Used", "Expires (UTC)", "Created (UTC)"]),
            Lang::Zh => header_row(&["编号", "状态", "已用", "到期 (UTC)", "创建时间 (UTC)"]),
        };
        let mut invites_table = table(title, header, rows, &widths);
        if !self.invite_focus {
            invites_table = invites_table.row_highlight_style(Style::default());
        }
        frame.render_stateful_widget(invites_table, area, &mut self.invite_table);
    }
}

fn days_left(lang: Lang, now: u64, at: u64) -> String {
    let days = at.saturating_sub(now).div_ceil(86_400);
    match lang {
        Lang::En => format!("{days} d left"),
        Lang::Zh => format!("剩 {days} 天"),
    }
}

/// "5 sign-ups · valid 30 days" for the code dialog.
fn invite_limits(lang: Lang, invite: &InviteView) -> String {
    let uses = match (lang, invite.max_uses) {
        (Lang::En, None) => "unlimited sign-ups".to_owned(),
        (Lang::En, Some(1)) => "one sign-up".to_owned(),
        (Lang::En, Some(n)) => format!("{n} sign-ups"),
        (Lang::Zh, None) => "注册次数不限".to_owned(),
        (Lang::Zh, Some(n)) => format!("可注册 {n} 次"),
    };
    let expiry = match (lang, invite.expires_at) {
        (Lang::En, None) => "valid until revoked".to_owned(),
        (Lang::En, Some(at)) => format!("valid until {} UTC", date(at)),
        (Lang::Zh, None) => "作废前一直有效".to_owned(),
        (Lang::Zh, Some(at)) => format!("{} (UTC) 前有效", date(at)),
    };
    format!("{uses}  ·  {expiry}")
}

fn relay_question(lang: Lang, channel: &ChannelView) -> (String, String) {
    match (lang, channel.data_relay) {
        (Lang::En, false) => (
            format!("Turn the data relay on for {}?", channel.name),
            "Its accounts set to inherit may relay traffic through this server while the operator switch is on.".to_owned(),
        ),
        (Lang::En, true) => (
            format!("Turn the data relay off for {}?", channel.name),
            "Its accounts set to inherit lose it within 15 seconds; accounts set to on keep it.".to_owned(),
        ),
        (Lang::Zh, false) => (
            format!("为渠道 {} 打开数据中转？", channel.name),
            "总开关打开时，渠道里「跟随渠道」的账号可以经由本服务器转发流量。".to_owned(),
        ),
        (Lang::Zh, true) => (
            format!("为渠道 {} 关闭数据中转？", channel.name),
            "渠道里「跟随渠道」的账号在 15 秒内失去数据中转；单独设为「开」的账号不受影响。".to_owned(),
        ),
    }
}

/// The lines of a form dialog, its title and its border colour.
pub(super) fn form_dialog(form: &Form, lang: Lang) -> (String, Vec<Line<'static>>, Color) {
    let (title, intro) = match form.kind {
        FormKind::AddChannel => (
            tr(lang, "New registration channel", "新建注册渠道").to_owned(),
            tr(
                lang,
                "Name: 2-32 lowercase letters, digits or '-'. Leave the limit empty for none.",
                "名称：2-32 个小写字母、数字或 '-'。上限留空表示不限。",
            ),
        ),
        FormKind::CreateInvite => (
            match lang {
                Lang::En => format!("New invite code for {}", form.channel),
                Lang::Zh => format!("为 {} 生成邀请码", form.channel),
            },
            tr(
                lang,
                "Empty means unlimited sign-ups, valid until revoked. The code is shown once.",
                "留空表示注册次数不限、作废前一直有效。邀请码只显示一次。",
            ),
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
        let label = tr(lang, field.label.0, field.label.1);
        lines.push(Line::from(vec![
            muted(format!("{label:<14}")),
            Span::styled(
                if active { "▸ " } else { "  " },
                Style::default().fg(ACCENT),
            ),
            Span::styled(
                format!("{}{}", field.value, if active { "▏" } else { "" }),
                style,
            ),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        key("tab"),
        muted(format!(" {}    ", tr(lang, "next field", "切换输入框"))),
        key("enter"),
        muted(format!(
            " {}    ",
            match form.kind {
                FormKind::AddChannel => tr(lang, "create", "创建"),
                FormKind::CreateInvite => tr(lang, "create code", "生成邀请码"),
            }
        )),
        key("esc"),
        muted(format!(" {}", tr(lang, "cancel", "取消"))),
    ]));
    (title, lines, ACCENT)
}

/// The lines of the dialog that shows a new invite code once.
pub(super) fn code_dialog(
    lang: Lang,
    channel: &str,
    code: &str,
    limits: &str,
) -> (String, Vec<Line<'static>>, Color) {
    let lines = vec![
        Line::from(muted(tr(
            lang,
            "Shown once  ·  only its hash is stored  ·  revoke it any time on this page",
            "只显示这一次  ·  服务器只保存它的哈希  ·  随时可在本页作废",
        ))),
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                code.to_owned(),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
        Line::from(Span::styled(limits.to_owned(), Style::default().fg(TEXT))),
        Line::from(muted(tr(
            lang,
            "People type it in the app when they sign up; case, spaces and hyphens do not matter.",
            "注册时在 App 里输入即可，不区分大小写，空格和连字符可有可无。",
        ))),
        Line::raw(""),
        Line::from(vec![
            key(tr(lang, "any key", "任意键")),
            muted(format!(" {}", tr(lang, "close", "关闭"))),
        ]),
    ];
    let title = match lang {
        Lang::En => format!("Invite code for {channel}"),
        Lang::Zh => format!("{channel} 的邀请码"),
    };
    (title, lines, ACCENT)
}
