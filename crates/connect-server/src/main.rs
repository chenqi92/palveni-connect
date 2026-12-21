//! `palveni-connect`: the control server, edge relays and the administration
//! commands.
//!
//! Administration commands open the database directly, so they also work
//! while the server is running (SQLite WAL); the server re-checks relay
//! access within 15 seconds and edges within one heartbeat.

use std::ffi::OsString;
use std::io::{BufRead as _, IsTerminal as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand, ValueEnum};
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::api::{
    AdminUserPatch, ChannelCreate, ChannelPatch, DataRelayMode, EdgeInvite, EdgePatch,
    InviteCreate, RegistrationMode, SettingsPatch,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_server::config::{Config, EdgeConfig};
use palveni_connect_server::console::text::date;
use palveni_connect_server::edge::EdgeServer;
use palveni_connect_server::error::Error;
use palveni_connect_server::store::{self as store, AuditActor, Store, products, settings, users};
use palveni_connect_server::{ConnectServer, auth, console, ops, quota};

#[derive(Parser)]
#[command(
    name = "palveni-connect",
    version,
    about = "Palveni Connect control server"
)]
struct Cli {
    /// Configuration file.
    #[arg(
        long,
        short,
        global = true,
        env = "PALVENI_CONNECT_CONFIG",
        default_value = "connect.toml"
    )]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the API and the relays.
    Serve,
    /// Manage the server in a terminal interface (run it on the server).
    Console {
        /// Interface language: en or zh. Defaults to the system locale.
        #[arg(long)]
        lang: Option<String>,
    },
    /// Print the grant signing key that nodes pin.
    Key,
    /// Manage accounts.
    #[command(subcommand)]
    User(UserCommand),
    /// Show or change operator settings.
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// Manage registration channels and their invite codes.
    #[command(subcommand)]
    Channel(ChannelCommand),
    /// Manage edge relays (relays in other regions).
    #[command(subcommand)]
    Edge(EdgeCommand),
    /// Manage the service tokens of the internal API (the operator's own
    /// systems on the private network; needs `[internal]` in the configuration).
    #[command(subcommand)]
    InternalToken(InternalTokenCommand),
    /// Run this machine as an edge relay of a control server.
    Relay {
        /// Edge configuration file (not the control server's).
        #[arg(
            long = "edge-config",
            env = "PALVENI_EDGE_CONFIG",
            default_value = "edge.toml"
        )]
        edge_config: PathBuf,
        /// One-time token from `palveni-connect edge invite`; needed only the
        /// first time.
        #[arg(long, env = "PALVENI_EDGE_JOIN_TOKEN", hide_env_values = true)]
        join: Option<String>,
    },
}

#[derive(Subcommand)]
enum EdgeCommand {
    /// Create a one-time join token for a new edge.
    Invite {
        name: String,
        #[arg(long)]
        region: Option<String>,
    },
    List,
    Enable {
        name: String,
    },
    /// Stop admitting anyone on an edge; it stays registered.
    Disable {
        name: String,
    },
    /// Forget an edge; its token stops working.
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
enum InternalTokenCommand {
    /// Create a service token; it is printed once and only its hash is kept.
    Create {
        /// Names the caller in the audit log, e.g. `palveni-site`.
        label: String,
    },
    /// Every token with its state (never the tokens themselves).
    List,
    /// Revoke a token by id (`it_…`) or label; it stops working at once.
    Revoke { token: String },
}

#[derive(Subcommand)]
enum UserCommand {
    /// Create an account. The password is read from PALVENI_CONNECT_PASSWORD
    /// or from the first line of standard input.
    Add {
        username: String,
        #[arg(long)]
        admin: bool,
    },
    /// Provision, renew or revoke an isolated device-test account.
    DeviceTest {
        #[arg(value_parser = ["primuse", "viozi", "lineby"])]
        app: String,
        /// Grant identifier from the issuer (32 lowercase hexadecimal digits).
        grant_id: String,
        /// Unix timestamp in seconds, at most 30 days from now.
        #[arg(long, required_unless_present = "revoke", conflicts_with = "revoke")]
        expires_at: Option<u64>,
        /// Withdraw access without creating a missing account.
        #[arg(long)]
        revoke: bool,
    },
    List,
    /// Show or change an owner's shared relay limits. Use 'none' to clear a limit.
    Quota {
        username: String,
        /// Node-reported relay bytes per calendar month (UTC+08:00).
        #[arg(long, value_name = "BYTES|none")]
        monthly_bytes: Option<String>,
        /// Unexpired relay authorizations across all node/device pairs.
        #[arg(long, value_name = "COUNT|none")]
        concurrent: Option<String>,
    },
    /// Change an account.
    Set {
        username: String,
        #[arg(long)]
        disabled: Option<bool>,
        #[arg(long)]
        admin: Option<bool>,
        /// Data relay for this account (when the operator switch is on):
        /// on, off, or inherit (its channel decides). `true` means on and
        /// `false` inherit, as before.
        #[arg(long, value_name = "on|off|inherit", value_parser = parse_relay_mode)]
        data_relay: Option<DataRelayMode>,
        /// Move the account to a registration channel, or `none`.
        #[arg(long, value_name = "NAME|none")]
        channel: Option<String>,
    },
}

#[derive(Subcommand)]
enum ChannelCommand {
    /// Create a registration channel; people sign up with its invite codes.
    Add {
        name: String,
        /// Give its accounts the data relay (those set to inherit).
        #[arg(long, default_value_t = false, action = clap::ArgAction::Set)]
        data_relay: bool,
        /// Stop sign-ups once it has this many accounts.
        #[arg(long)]
        max_accounts: Option<u64>,
        #[arg(long)]
        note: Option<String>,
    },
    /// Every channel with its account count, limits and usable invite codes.
    List,
    /// Change a channel.
    Set {
        name: String,
        #[arg(long)]
        data_relay: Option<bool>,
        /// Whether its invite codes open new accounts.
        #[arg(long)]
        signup: Option<bool>,
        /// A disabled channel takes no sign-ups and grants no data relay;
        /// its accounts keep working.
        #[arg(long)]
        disabled: Option<bool>,
        #[arg(long, value_name = "N|none", value_parser = parse_limit)]
        max_accounts: Option<Limit>,
        /// An empty note removes it.
        #[arg(long)]
        note: Option<String>,
    },
    /// Create an invite code; it is printed once and never stored.
    Invite {
        name: String,
        /// Sign-ups it allows; unlimited when omitted.
        #[arg(long)]
        uses: Option<u64>,
        /// Days it stays valid; until revoked when omitted.
        #[arg(long)]
        days: Option<u32>,
    },
    /// A channel's invite codes (without the codes themselves).
    Invites { name: String },
    /// Revoke an invite code by its id (`ci_…`).
    Revoke { invite: String },
}

/// `N` or `none`.
#[derive(Clone, Copy)]
struct Limit(Option<u64>);

fn parse_limit(text: &str) -> Result<Limit, String> {
    if text.eq_ignore_ascii_case("none") {
        return Ok(Limit(None));
    }
    text.parse()
        .map(|n| Limit(Some(n)))
        .map_err(|_| "a number or `none`".to_owned())
}

fn parse_relay_mode(text: &str) -> Result<DataRelayMode, String> {
    match text.to_ascii_lowercase().as_str() {
        "true" => Ok(DataRelayMode::On),
        "false" => Ok(DataRelayMode::Inherit),
        other => DataRelayMode::parse(other).ok_or_else(|| "on, off or inherit".to_owned()),
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Registration {
    Open,
    Closed,
}

#[derive(Subcommand)]
enum SettingsCommand {
    Show,
    Set {
        #[arg(long)]
        registration: Option<Registration>,
        /// Operator switch for the full-bandwidth relay.
        #[arg(long)]
        data_relay: Option<bool>,
        /// Offer the data relay to every account set to inherit, not only to
        /// those whose channel grants it (accounts set to off stay off).
        #[arg(long)]
        data_relay_open_to_all: Option<bool>,
        /// Open the web console (and with it the administration API) for one
        /// or four hours, or close it now. Needs `[api] admin = true` and
        /// `web = true` in the configuration.
        #[arg(long, value_name = "1h|4h|off")]
        web_console: Option<WebConsole>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum WebConsole {
    #[value(name = "1h")]
    OneHour,
    #[value(name = "4h")]
    FourHours,
    Off,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,iroh_relay=warn".into()),
        )
        .init();
    let cli = Cli::parse_from(arguments(std::env::args_os()));
    if let Command::Relay { edge_config, join } = cli.command {
        return relay(EdgeConfig::load(&edge_config)?, join).await;
    }
    let config = Config::load(&cli.config)?;
    match cli.command {
        Command::Serve => serve(config).await,
        Command::Key => {
            let key = SecretIdentity::load_or_create(&config.key_path())?;
            println!("{}", key.public());
            Ok(())
        }
        Command::User(command) => user(&config, command).await,
        Command::Settings(command) => settings_command(&config, command),
        Command::Channel(command) => channel_command(&config, command),
        Command::Edge(command) => edge_command(&config, command),
        Command::InternalToken(command) => internal_token_command(&config, command),
        Command::Console { lang } => {
            let store = open_store(&config)?;
            let key = SecretIdentity::load(&config.key_path())
                .map(|key| key.public().to_string())
                .unwrap_or_else(|_| "-".to_owned());
            let lang = lang
                .as_deref()
                .and_then(console::Lang::parse)
                .unwrap_or_else(console::Lang::from_env);
            let web_allowed = config.api.admin && config.api.web;
            console::run_in(store, key, lang, web_allowed)
        }
        Command::Relay { .. } => unreachable!("handled above"),
    }
}

async fn relay(config: EdgeConfig, join: Option<String>) -> anyhow::Result<()> {
    let edge = EdgeServer::start(config, join).await?;
    tokio::signal::ctrl_c().await?;
    edge.shutdown().await;
    Ok(())
}

fn edge_command(config: &Config, command: EdgeCommand) -> anyhow::Result<()> {
    let store = open_store(config)?;
    let now = unix_now();
    match command {
        EdgeCommand::Invite { name, region } => {
            let request = EdgeInvite { name, region };
            let reply = store.call_blocking(|c| ops::edges::invite(c, None, &request, now))?;
            println!("{}", reply.join_token);
            eprintln!(
                "One-time join token for edge `{}`, valid for 24 hours. On the edge machine run\n  \
                 palveni-connect relay --edge-config edge.toml --join <token>",
                request.name
            );
        }
        EdgeCommand::List => {
            for edge in store.call_blocking(|c| ops::edges::list(c, now))? {
                let relays: Vec<String> = edge
                    .relays
                    .iter()
                    .map(|relay| format!("{}={}", relay.tier.as_str(), relay.url))
                    .collect();
                println!(
                    "{}\t{}\tregion={}\tenabled={}\tonline={}\t{}",
                    edge.id,
                    edge.name,
                    edge.region.as_deref().unwrap_or("-"),
                    edge.enabled,
                    edge.online,
                    relays.join(" "),
                );
            }
        }
        EdgeCommand::Enable { name } => set_edge_enabled(&store, &name, true, now)?,
        EdgeCommand::Disable { name } => set_edge_enabled(&store, &name, false, now)?,
        EdgeCommand::Remove { name } => {
            store.call_blocking(|c| ops::edges::remove(c, None, &name, now))?;
            println!("removed {name}");
        }
    }
    Ok(())
}

fn internal_token_command(config: &Config, command: InternalTokenCommand) -> anyhow::Result<()> {
    let store = open_store(config)?;
    let now = unix_now();
    match command {
        InternalTokenCommand::Create { label } => {
            let (token, secret) =
                store.call_blocking(|c| ops::internal::create_token(c, &label, now))?;
            println!("{secret}");
            eprintln!(
                "Service token `{}` ({}) for the internal API. It is shown only now; store it \
                 with the system that calls the API and send it as `Authorization: Bearer <token>`.",
                token.label, token.id
            );
            if config.internal.is_none() {
                eprintln!(
                    "The internal API is off: add an [internal] section with `bind` and `allow` \
                     to the configuration and restart the server."
                );
            }
        }
        InternalTokenCommand::List => {
            for token in store.call_blocking(|c| store::internal_tokens::list(c))? {
                println!(
                    "{}\t{}\t{}\tcreated={}\tlast_used={}",
                    token.id,
                    token.label,
                    token
                        .revoked_at
                        .map_or("active".to_owned(), |at| format!("revoked {}", date(at))),
                    date(token.created_at),
                    token.last_used_at.map_or("never".to_owned(), date),
                );
            }
        }
        InternalTokenCommand::Revoke { token } => {
            let revoked = store.call_blocking(|c| ops::internal::revoke_token(c, &token, now))?;
            println!("revoked {} ({})", revoked.id, revoked.label);
        }
    }
    Ok(())
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn channel_command(config: &Config, command: ChannelCommand) -> anyhow::Result<()> {
    let store = open_store(config)?;
    let now = unix_now();
    let print = |channel: &palveni_connect_proto::api::ChannelView| {
        println!(
            "{}\t{}\tdata_relay={}\tsignup={}\tdisabled={}\taccounts={}/{}\tinvites={}\t{}",
            channel.id,
            channel.name,
            on_off(channel.data_relay),
            on_off(channel.signup_enabled),
            channel.disabled,
            channel.accounts,
            channel
                .max_accounts
                .map_or("-".to_owned(), |max| max.to_string()),
            channel.active_invites,
            channel.note.as_deref().unwrap_or(""),
        );
    };
    match command {
        ChannelCommand::Add {
            name,
            data_relay,
            max_accounts,
            note,
        } => {
            let request = ChannelCreate {
                name,
                note,
                data_relay,
                max_accounts,
            };
            print(&store.call_blocking(|c| ops::channels::create(c, None, &request, now))?);
        }
        ChannelCommand::List => {
            for channel in store.call_blocking(|c| ops::channels::list(c, now))? {
                print(&channel);
            }
        }
        ChannelCommand::Set {
            name,
            data_relay,
            signup,
            disabled,
            max_accounts,
            note,
        } => {
            let patch = ChannelPatch {
                note: note.map(|note| Some(note).filter(|note| !note.trim().is_empty())),
                data_relay,
                signup_enabled: signup,
                disabled,
                max_accounts: max_accounts.map(|Limit(limit)| limit),
            };
            print(&store.call_blocking(|c| ops::channels::patch(c, None, &name, &patch, now))?);
        }
        ChannelCommand::Invite { name, uses, days } => {
            let request = InviteCreate {
                max_uses: uses,
                valid_days: days,
            };
            let created = store
                .call_blocking(|c| ops::channels::create_invite(c, None, &name, &request, now))?;
            println!("{}", created.code);
            eprintln!(
                "Invite code for channel `{name}` ({}, {}). It is shown only now; hand it to \
                 the people who should sign up with it.",
                uses.map_or("unlimited sign-ups".to_owned(), |n| format!("{n} sign-ups")),
                created
                    .invite
                    .expires_at
                    .map_or("valid until revoked".to_owned(), |at| format!(
                        "valid until {} UTC",
                        date(at)
                    )),
            );
        }
        ChannelCommand::Invites { name } => {
            for invite in store.call_blocking(|c| ops::channels::invites(c, &name, now))? {
                println!(
                    "{}\t{}\tuses={}/{}\texpires={}\tcreated={}",
                    invite.id,
                    invite.state.as_str(),
                    invite.uses,
                    invite
                        .max_uses
                        .map_or("-".to_owned(), |max| max.to_string()),
                    invite.expires_at.map_or("never".to_owned(), date),
                    date(invite.created_at),
                );
            }
        }
        ChannelCommand::Revoke { invite } => {
            let revoked =
                store.call_blocking(|c| ops::channels::revoke_invite(c, None, &invite, now))?;
            println!("revoked {}", revoked.id);
        }
    }
    Ok(())
}

fn set_edge_enabled(store: &Store, name: &str, enabled: bool, now: u64) -> anyhow::Result<()> {
    let patch = EdgePatch {
        enabled: Some(enabled),
    };
    let edge = store.call_blocking(|c| ops::edges::patch(c, None, name, &patch, now))?;
    println!("{} enabled={}", edge.name, edge.enabled);
    Ok(())
}

async fn serve(config: Config) -> anyhow::Result<()> {
    let server = ConnectServer::start(config).await?;
    tokio::signal::ctrl_c().await?;
    server.shutdown().await;
    Ok(())
}

fn open_store(config: &Config) -> anyhow::Result<Store> {
    Ok(Store::open(&config.database_path())?)
}

fn read_password() -> anyhow::Result<String> {
    if let Ok(password) = std::env::var("PALVENI_CONNECT_PASSWORD") {
        return Ok(password);
    }
    if std::io::stdin().is_terminal() {
        // Not echoed, so it stays off the screen and out of terminal logs.
        return rpassword::prompt_password("password: ").context("cannot read the password");
    }
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .context("cannot read the password from standard input")?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn device_test(
    config: &Config,
    store: &Store,
    app: &str,
    grant_id: &str,
    expires_at: Option<u64>,
    now: u64,
) -> anyhow::Result<Option<String>> {
    let subject = format!("device-test:{app}:{grant_id}");
    let provider = products::TEST_PROVIDER;
    if products::test_app(provider, &subject)? != Some(app) {
        bail!("invalid device test subject");
    }
    if expires_at.is_some_and(|end| end <= now || end > now.saturating_add(products::TEST_LIFETIME))
    {
        bail!("expiration must be in the future and within 30 days");
    }
    let actor = AuditActor::Account(None);
    let access = products::Access {
        enabled: expires_at.is_some(),
        expires_at,
    };
    Ok(store.call_blocking(|c| {
        let user = if access.enabled {
            let issuer = config
                .identity_providers
                .iter()
                .find(|p| p.id == provider)
                .ok_or_else(|| {
                    Error::invalid(format!("identity provider {provider} is not configured"))
                })?;
            ops::identities::provision(c, actor, issuer, &subject, now)?.0
        } else {
            let Some(id) = store::identities::user_for(c, provider, &subject)? else {
                return Ok(None);
            };
            users::by_id(c, &id)?.ok_or(Error::NotFound)?
        };
        if !user.device_test || user.is_admin {
            return Err(Error::forbidden("expected a dedicated device-test account"));
        }
        products::set(c, actor, provider, &subject, app, &access, now)?;
        Ok(Some(user.username))
    })?)
}

async fn user(config: &Config, command: UserCommand) -> anyhow::Result<()> {
    let store = open_store(config)?;
    match command {
        UserCommand::Add { username, admin } => {
            users::validate_username(&username)?;
            let password = read_password()?;
            users::validate_password(&password)?;
            let hash = auth::hash_password(password).await?;
            let user =
                store.call_blocking(|c| users::insert(c, &username, &hash, admin, unix_now()))?;
            println!("created {} ({})", user.username, user.id);
        }
        UserCommand::DeviceTest {
            app,
            grant_id,
            expires_at,
            revoke,
        } => match device_test(config, &store, &app, &grant_id, expires_at, unix_now())? {
            Some(username) if revoke => println!("revoked {username}"),
            Some(username) => println!("enabled {username}"),
            None => println!("already revoked"),
        },
        UserCommand::List => {
            let settings = store.call_blocking(|c| settings::load(c))?;
            for user in store.call_blocking(|c| users::list(c))? {
                println!(
                    "{}\t{}\tadmin={}\tdisabled={}\tchannel={}\tdata_relay={}\tdata_relay_now={}",
                    user.id,
                    user.username,
                    user.is_admin,
                    user.disabled,
                    user.channel_name.as_deref().unwrap_or("-"),
                    user.data_relay_mode.as_str(),
                    palveni_connect_server::policy::data_relay_entitled(&settings, &user),
                );
            }
        }
        UserCommand::Quota {
            username,
            monthly_bytes,
            concurrent,
        } => {
            fn limit(value: String) -> anyhow::Result<Option<u64>> {
                if value == "none" {
                    Ok(None)
                } else {
                    Ok(Some(
                        value
                            .parse()
                            .context("expected a nonnegative limit or none")?,
                    ))
                }
            }
            let bytes = monthly_bytes.map(limit).transpose()?;
            let concurrent = concurrent.map(limit).transpose()?;
            let usage = store.call_blocking(|c| {
                let user = users::by_name(c, &username)?
                    .ok_or(palveni_connect_server::error::Error::NotFound)?;
                if bytes.is_some() || concurrent.is_some() {
                    quota::configure(c, &user.id, bytes, concurrent, unix_now())
                } else {
                    quota::summary(c, &user.id, unix_now())
                }
            })?;
            println!("{}", serde_json::to_string(&usage)?);
        }
        UserCommand::Set {
            username,
            disabled,
            admin,
            data_relay,
            channel,
        } => {
            let patch = AdminUserPatch {
                disabled,
                is_admin: admin,
                data_relay_mode: data_relay,
                channel: channel.map(|name| Some(name).filter(|name| name != "none")),
                ..AdminUserPatch::default()
            };
            let user = store.call_blocking(|c| {
                let user = users::by_name(c, &username)?
                    .ok_or(palveni_connect_server::error::Error::NotFound)?;
                ops::patch_user(c, None, &user.id, &patch, unix_now())
            });
            match user {
                Ok(user) => println!("{:?}", user.admin_view()),
                Err(palveni_connect_server::error::Error::NotFound) => {
                    bail!("no account named {username}")
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

fn settings_command(config: &Config, command: SettingsCommand) -> anyhow::Result<()> {
    let store = open_store(config)?;
    let current = match command {
        SettingsCommand::Show => store.call_blocking(|c| settings::load(c))?,
        SettingsCommand::Set {
            registration,
            data_relay,
            data_relay_open_to_all,
            web_console,
        } => {
            let patch = SettingsPatch {
                registration: registration.map(|mode| match mode {
                    Registration::Open => RegistrationMode::Open,
                    Registration::Closed => RegistrationMode::Closed,
                }),
                data_relay_enabled: data_relay,
                data_relay_open_to_all,
            };
            if web_console.is_some() && !(config.api.admin && config.api.web) {
                bail!(
                    "the web console is switched off in the configuration: set `admin = true` \
                     and `web = true` under [api] in connect.toml and restart the server first"
                );
            }
            let now = unix_now();
            store.call_blocking(|c| {
                if patch != SettingsPatch::default() {
                    ops::update_settings(c, None, &patch, now)?;
                }
                match web_console {
                    Some(WebConsole::OneHour) => {
                        ops::web_console::open(c, None, 3600, now)?;
                    }
                    Some(WebConsole::FourHours) => {
                        ops::web_console::open(c, None, 4 * 3600, now)?;
                    }
                    Some(WebConsole::Off) => {
                        ops::web_console::close(c, None, now)?;
                    }
                    None => {}
                }
                settings::load(c)
            })?
        }
    };
    println!("{}", serde_json::to_string_pretty(&current)?);
    if let Some(until) = current
        .web_console_until
        .filter(|until| *until > unix_now())
    {
        eprintln!(
            "The web console is open until {} UTC; it closes by itself then.",
            date(until)
        );
    }
    Ok(())
}

/// `palc` (a link to this binary, as in the container image) is short for
/// `palveni-connect console`: its arguments go to the console.
fn arguments(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    let alias = args
        .first()
        .and_then(|program| Path::new(program).file_stem())
        .is_some_and(|name| name == "palc");
    if alias {
        args.insert(1, "console".into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(arguments(args.iter().map(OsString::from))).unwrap()
    }

    #[test]
    fn device_test_requires_exactly_one_action() {
        let args = [
            "palveni-connect",
            "user",
            "device-test",
            "viozi",
            "0123456789abcdef0123456789abcdef",
        ];
        assert!(Cli::try_parse_from(args).is_err());
        assert!(Cli::try_parse_from(args.into_iter().chain(["--revoke"])).is_ok());
        assert!(Cli::try_parse_from(args.into_iter().chain(["--expires-at", "100"])).is_ok());
        assert!(
            Cli::try_parse_from(args.into_iter().chain(["--expires-at", "100", "--revoke"]))
                .is_err()
        );
    }

    #[test]
    fn device_test_checks_deadlines_before_provisioning_and_revokes_idempotently()
    -> anyhow::Result<()> {
        let config: Config = toml::from_str(
            r#"data_dir = "/unused"
            [[identity_provider]]
            id = "primuse-ai"
            public_key = "7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2"
            "#,
        )?;
        let store = Store::open_in_memory()?;
        let id = "0123456789abcdef0123456789abcdef";
        let run = |expires| device_test(&config, &store, "viozi", id, expires, 100);
        assert!(run(Some(100)).is_err());
        assert!(run(Some(101 + products::TEST_LIFETIME)).is_err());
        assert!(device_test(&config, &store, "viozi", "invalid", Some(200), 100).is_err());
        assert_eq!(run(None)?, None);
        assert!(store.call_blocking(|c| users::list(c))?.is_empty());
        let name = run(Some(100 + products::TEST_LIFETIME))?;
        assert!(name.is_some());
        assert_eq!(run(Some(200))?, name);
        assert_eq!(run(None)?, name);
        assert_eq!(run(None)?, name);
        Ok(())
    }

    #[test]
    fn palc_opens_the_console() {
        let cli = parse(&["/usr/local/bin/palc", "--lang", "zh", "-c", "/etc/c.toml"]);
        assert!(matches!(cli.command, Command::Console { lang: Some(ref lang) } if lang == "zh"));
        assert_eq!(cli.config, PathBuf::from("/etc/c.toml"));
        assert!(matches!(
            parse(&["palc"]).command,
            Command::Console { lang: None }
        ));
        assert!(matches!(
            parse(&["palveni-connect", "serve"]).command,
            Command::Serve
        ));
        assert!(matches!(
            parse(&["palveni-connect", "console", "--config", "x.toml"]).command,
            Command::Console { .. }
        ));
    }

    #[test]
    fn internal_tokens_have_their_own_commands() {
        assert!(matches!(
            parse(&["palveni-connect", "internal-token", "create", "palveni-site"]).command,
            Command::InternalToken(InternalTokenCommand::Create { ref label }) if label == "palveni-site"
        ));
        assert!(matches!(
            parse(&["palveni-connect", "internal-token", "list"]).command,
            Command::InternalToken(InternalTokenCommand::List)
        ));
        assert!(matches!(
            parse(&["palveni-connect", "internal-token", "revoke", "it_1"]).command,
            Command::InternalToken(InternalTokenCommand::Revoke { ref token }) if token == "it_1"
        ));
    }
}
