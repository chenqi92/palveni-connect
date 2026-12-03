//! `palveni-connect`: the control server, edge relays and the administration
//! commands.
//!
//! Administration commands open the database directly, so they also work
//! while the server is running (SQLite WAL); the server re-checks relay
//! access within 15 seconds and edges within one heartbeat.

use std::io::{BufRead as _, IsTerminal as _};
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand, ValueEnum};
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::api::{
    AdminUserPatch, EdgeInvite, EdgePatch, RegistrationMode, SettingsPatch,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_server::config::{Config, EdgeConfig};
use palveni_connect_server::edge::EdgeServer;
use palveni_connect_server::store::{Store, settings, users};
use palveni_connect_server::{ConnectServer, auth, console, ops};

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
    /// Manage edge relays (relays in other regions).
    #[command(subcommand)]
    Edge(EdgeCommand),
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
enum UserCommand {
    /// Create an account. The password is read from PALVENI_CONNECT_PASSWORD
    /// or from the first line of standard input.
    Add {
        username: String,
        #[arg(long)]
        admin: bool,
    },
    List,
    /// Change an account.
    Set {
        username: String,
        #[arg(long)]
        disabled: Option<bool>,
        #[arg(long)]
        admin: Option<bool>,
        /// Allow this account to use the data relay (when it is switched on).
        #[arg(long)]
        data_relay: Option<bool>,
    },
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
        /// Offer the data relay to every account instead of allowed ones only.
        #[arg(long)]
        data_relay_open_to_all: Option<bool>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,iroh_relay=warn".into()),
        )
        .init();
    let cli = Cli::parse();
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
        Command::Edge(command) => edge_command(&config, command),
        Command::Console { lang } => {
            let store = open_store(&config)?;
            let key = SecretIdentity::load(&config.key_path())
                .map(|key| key.public().to_string())
                .unwrap_or_else(|_| "-".to_owned());
            let lang = lang
                .as_deref()
                .and_then(console::Lang::parse)
                .unwrap_or_else(console::Lang::from_env);
            console::run_in(store, key, lang)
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
        UserCommand::List => {
            let settings = store.call_blocking(|c| settings::load(c))?;
            for user in store.call_blocking(|c| users::list(c))? {
                println!(
                    "{}\t{}\tadmin={}\tdisabled={}\tdata_relay_allowed={}\tdata_relay_now={}",
                    user.id,
                    user.username,
                    user.is_admin,
                    user.disabled,
                    user.data_relay_allowed,
                    palveni_connect_server::policy::data_relay_entitled(&settings, &user),
                );
            }
        }
        UserCommand::Set {
            username,
            disabled,
            admin,
            data_relay,
        } => {
            let patch = AdminUserPatch {
                disabled,
                is_admin: admin,
                data_relay_allowed: data_relay,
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
        } => {
            let patch = SettingsPatch {
                registration: registration.map(|mode| match mode {
                    Registration::Open => RegistrationMode::Open,
                    Registration::Closed => RegistrationMode::Closed,
                }),
                data_relay_enabled: data_relay,
                data_relay_open_to_all,
            };
            store.call_blocking(|c| ops::update_settings(c, None, &patch, unix_now()))?
        }
    };
    println!("{}", serde_json::to_string_pretty(&current)?);
    Ok(())
}
