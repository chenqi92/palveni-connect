//! `palveni-node`: the home node. Started as `paln`, it opens the terminal
//! console (`palveni-node console`).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use hyper::Method;
use palveni_connect_node::NodeOptions;
use palveni_connect_node::api::{self, Access, ApiState};
use palveni_connect_node::config::{NodeConfig, default_config_paths};
use palveni_connect_node::console::{self, ConsoleSetup};
use palveni_connect_node::enroll::{self, EnrollMethod, SavedNode};
use palveni_connect_node::host::{HostConfig, HostStatus, NodeHost};
use palveni_connect_node::local::{self, LocalClient, LocalError};
use palveni_connect_node::lock::LockState;
use palveni_connect_node::logs;
use palveni_connect_node::services::{
    self, ListedService, ManagedService, NewService, ServicePatch, ServiceSource, Source,
};
use palveni_connect_proto::api::EnrollStarted;
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::lock::{
    FIRST_LOCK_WINDOW_SECS, check_key_count, fingerprint, parse_keys,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(name = "palveni-node", version, about = "Palveni Connect home node")]
struct Cli {
    /// node.toml. Without one: ./node.toml, then /etc/palveni-node/node.toml
    /// (Linux) or ~/Library/Application Support/Palveni Node/node.toml
    /// (macOS), then the environment (PALVENI_NODE_CONTROL_URL…).
    #[arg(long, short, env = "PALVENI_NODE_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Join an account: shows a code to approve in the app, or uses a
    /// one-time enrollment key.
    Enroll {
        #[arg(long, env = "PALVENI_NODE_ENROLL_KEY", hide_env_values = true)]
        key: Option<String>,
    },
    /// Serve tunnels. A node that has not joined an account joins with
    /// PALVENI_NODE_ENROLL_KEY, or waits to be added with the code `paln`
    /// shows. Locks itself at its first start with PALVENI_NODE_LOCK_KEYS
    /// (lock public keys from the owner's app, separated by commas).
    Run {
        #[arg(
            long = "lock-keys",
            env = "PALVENI_NODE_LOCK_KEYS",
            value_name = "KEYS"
        )]
        lock_keys: Option<String>,
        /// Also log to this file (kept to 1 MiB, one older file).
        #[arg(long, value_name = "PATH")]
        log_file: Option<PathBuf>,
    },
    /// Show this node's identity, account, services and lock.
    Status,
    /// The terminal console (`paln`): status, joining an account, services,
    /// logs.
    Console {
        /// en or zh; follows LANG by default.
        #[arg(long)]
        lang: Option<String>,
    },
    /// The services this node offers. Those added here are kept in the data
    /// directory (services.json); node.toml's `[[service]]` entries are
    /// changed only by editing node.toml. A running node applies a change at
    /// once, without a restart.
    #[command(subcommand)]
    Service(ServiceCommand),
    /// The node lock, changed on the node itself (recovery when the owner's
    /// lock keys are lost). A running node applies it within one sync.
    #[command(subcommand)]
    Lock(LockCommand),
}

#[derive(Subcommand)]
enum ServiceCommand {
    /// Every service, with where it comes from.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Offer a service under a name of your choice (any language); its id
    /// is made from the name, or from its kind.
    Add {
        name: String,
        /// host:port this node forwards to.
        #[arg(long)]
        target: String,
        /// Hint for apps: http, https, smb, webdav, subsonic, tcp…
        /// (guessed from well-known ports when left out).
        #[arg(long)]
        kind: Option<String>,
        /// A chosen id instead of a generated one.
        #[arg(long)]
        id: Option<String>,
    },
    /// Give a service another name; its id, and so its shares, stay.
    Rename {
        /// Its id or current name.
        service: String,
        name: String,
    },
    /// Point a service elsewhere, or change its kind.
    Set {
        /// Its id or name.
        service: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    /// Stop offering a service. Its id is not given to a new service on its
    /// own, so shares that named it do not cover something else later.
    Remove {
        /// Its id or name.
        service: String,
    },
    /// Look for common services on this machine (only this machine).
    Probe,
}

#[derive(Subcommand)]
enum LockCommand {
    /// Lock keys, generation and whether the first lock is still open.
    Status,
    /// Trust exactly these lock keys (hex public keys).
    Set {
        #[arg(required = true)]
        keys: Vec<EndpointKey>,
    },
    /// Unlock the node and let its owner's app set a new first lock within
    /// the next 30 minutes.
    Reset,
}

/// `paln [--lang zh] [-c node.toml]`.
#[derive(Parser)]
#[command(
    name = "paln",
    version,
    about = "Palveni Connect home node: terminal console"
)]
struct PalnCli {
    #[arg(long, short, env = "PALVENI_NODE_CONFIG")]
    config: Option<PathBuf>,
    /// en or zh; follows LANG by default.
    #[arg(long)]
    lang: Option<String>,
}

fn invoked_as_paln() -> bool {
    std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .is_some_and(|name| name == "paln" || name.starts_with("paln."))
}

fn main() -> anyhow::Result<()> {
    if invoked_as_paln() {
        let cli = PalnCli::parse();
        return open_console(cli.config, cli.lang.as_deref());
    }
    let cli = Cli::parse();
    if let Command::Console { lang } = &cli.command {
        return open_console(cli.config, lang.as_deref());
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run_command(cli))
}

fn open_console(config: Option<PathBuf>, lang: Option<&str>) -> anyhow::Result<()> {
    let (config_path, config) = resolve_config(config)?;
    console::run(ConsoleSetup {
        config_path,
        config,
        lang: lang.and_then(palveni_connect_ui::text::Lang::parse),
    })
}

/// node.toml as named, or found in the usual places, or the environment.
fn resolve_config(named: Option<PathBuf>) -> anyhow::Result<(Option<PathBuf>, NodeConfig)> {
    if let Some(path) = named {
        // A container without node.toml mounted, set up with environment
        // variables instead.
        if !path.exists()
            && let Some(config) = NodeConfig::from_env()?
        {
            return Ok((None, config));
        }
        let config = NodeConfig::load(&path)?;
        return Ok((Some(path), config));
    }
    for path in default_config_paths() {
        if path.exists() {
            let config = NodeConfig::load(&path)?;
            return Ok((Some(path), config));
        }
    }
    if let Some(config) = NodeConfig::from_env()? {
        return Ok((None, config));
    }
    let looked: Vec<String> = default_config_paths()
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    anyhow::bail!(
        "no node.toml (looked for {}); name one with --config, or set PALVENI_NODE_CONTROL_URL",
        looked.join(", ")
    )
}

async fn run_command(cli: Cli) -> anyhow::Result<()> {
    let (config_path, config) = resolve_config(cli.config)?;
    if !matches!(cli.command, Command::Run { .. }) {
        logs::init_plain();
    }
    let identity = SecretIdentity::load_or_create(&config.key_path())
        .with_context(|| format!("cannot load the node key {}", config.key_path().display()))?;
    match cli.command {
        Command::Enroll { key } => {
            let saved = enroll::join(&config, &identity, key.as_deref(), show_code).await?;
            println!(
                "Enrolled into the account of {}. Start the node with `palveni-node run`.",
                saved.credentials.owner_name
            );
            if saved.enrolled_with == Some(EnrollMethod::Code) {
                println!(
                    "If that is not your account, someone else entered this node's code first: \
                     delete {} and {}, then enroll again.",
                    config.key_path().display(),
                    config.credentials_path().display()
                );
            }
            if saved.first_lock_until().is_some() {
                println!(
                    "Within the next {} minutes, the app can lock this node so that only your \
                     own devices get in.",
                    FIRST_LOCK_WINDOW_SECS / 60
                );
            }
            Ok(())
        }
        Command::Run {
            lock_keys,
            log_file,
        } => {
            // A list that does not parse must not leave the node unlocked.
            let lock_keys = match lock_keys.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => {
                    let keys = parse_keys(text).context("PALVENI_NODE_LOCK_KEYS is not valid")?;
                    check_key_count(&keys).context("PALVENI_NODE_LOCK_KEYS")?;
                    keys
                }
                _ => Vec::new(),
            };
            run(config_path, config, identity, lock_keys, log_file).await
        }
        Command::Lock(command) => lock(&config, command),
        Command::Service(command) => service(config_path, &config, command).await,
        Command::Status => status(config_path, &config, &identity).await,
        Command::Console { .. } => Ok(()),
    }
}

async fn status(
    config_path: Option<PathBuf>,
    config: &NodeConfig,
    identity: &SecretIdentity,
) -> anyhow::Result<()> {
    let client = LocalClient::new(&config.data_dir);
    let running: Option<HostStatus> = client.get("/v1/status").await.ok();
    println!("node key:    {}", identity.public());
    match SavedNode::load(&config.credentials_path())? {
        Some(saved) => {
            println!("account:     {}", saved.credentials.owner_name);
            println!("control:     {}", saved.control_url);
            println!("device id:   {}", saved.credentials.device_id);
            println!("server key:  {}", saved.credentials.server_key);
        }
        None => println!("account:     not enrolled"),
    }
    match &running {
        Some(status) => {
            let state = if status.online {
                "online"
            } else if status.suspended {
                "refused by the control server"
            } else if status.running {
                "connecting"
            } else {
                "waiting to join an account"
            };
            println!("running:     yes, {state}");
            if let Some(home) = &status.home_relay {
                println!("home relay:  {home}");
            }
            println!("tunnels:     {}", status.tunnels);
        }
        None => println!("running:     no"),
    }
    let source = ServiceSource::new(config_path, &config.data_dir);
    for listed in source.load(&config.services)?.list() {
        println!("service:     {}", describe(&listed));
    }
    print_lock(config)
}

fn print_lock(config: &NodeConfig) -> anyhow::Result<()> {
    let Some(state) = LockState::load(&config.lock_path())? else {
        if config.lock.is_on() {
            println!("lock:        on at the next start ([lock] keys in node.toml)");
        } else {
            println!("lock:        off");
        }
        return Ok(());
    };
    if state.is_locked() {
        for key in &state.keys {
            println!("lock key:    {}  {key}", fingerprint(key));
        }
    } else {
        println!("lock:        off");
    }
    println!("generation:  {}", state.generation);
    if let Some(until) = state.first_lock_open(unix_now()) {
        println!(
            "first lock:  the owner's app can lock this node for {} more minutes",
            until.saturating_sub(unix_now()) / 60
        );
    }
    Ok(())
}

/// `palveni-node lock …`: changes `lock.json` directly. Whoever can run this
/// controls the node anyway; it is the way back in when the lock keys are
/// lost.
fn lock(config: &NodeConfig, command: LockCommand) -> anyhow::Result<()> {
    let path = config.lock_path();
    if let LockCommand::Status = command {
        return print_lock(config);
    }
    let stored = LockState::load(&path)?;
    let (mut state, _) = LockState::reconcile(stored, &config.lock.keys, &[], None)?;
    match command {
        LockCommand::Status => {}
        LockCommand::Set { keys } => {
            let keys = palveni_connect_proto::lock::normalize_keys(keys);
            check_key_count(&keys)?;
            state.set_locally(keys);
            println!(
                "Locked: only devices certified by {} lock key(s) get in.",
                state.keys.len()
            );
        }
        LockCommand::Reset => {
            state.reset(unix_now());
            println!(
                "Unlocked. Devices no longer need a certificate. Within the next {} minutes, \
                 the owner's app can set a new lock; after that, lock it here with \
                 `palveni-node lock set`.",
                FIRST_LOCK_WINDOW_SECS / 60
            );
            if config.lock.is_on() {
                println!(
                    "node.toml still lists [lock] keys; they apply again only if you change them."
                );
            }
        }
    }
    state.save(&path)?;
    println!("A running node applies this within one sync (15 seconds).");
    Ok(())
}

/// Shows the code to type into the app. A full code (16 symbols) comes with
/// its first 8, which are enough on this node's own network; an older
/// control server hands out 8 symbols, which are shown as they are.
fn show_code(started: &EnrollStarted) {
    let minutes = started.expires_at.saturating_sub(unix_now()).div_ceil(60);
    println!();
    match EnrollCode::parse(&started.user_code) {
        Some(code) if code.is_full() => {
            println!("  To add this node to your account, open the app and enter its code.");
            println!();
            println!("  On the same network as this node, the first 8 symbols are enough:");
            println!();
            println!("      {}", code.short());
            println!();
            println!("  Anywhere else, enter the full code:");
            println!();
            println!("      {}", code.as_str());
            println!();
            println!("  Whoever enters the full code first gets this node: keep it to yourself.");
        }
        _ => {
            println!("  To add this node to your account, open the app and enter:");
            println!();
            println!("      {}", started.user_code);
        }
    }
    println!();
    println!("  The code is valid for {minutes} minutes. Waiting for approval…");
}

fn describe(listed: &ListedService) -> String {
    let source = match (listed.source, listed.shadowed) {
        (Source::Config, _) => "node.toml",
        (Source::Managed, false) => "added",
        (Source::Managed, true) => "added, not applied: node.toml has this id or name",
    };
    format!(
        "{} [{}] -> {} ({}; {source})",
        listed.name, listed.id, listed.target, listed.kind
    )
}

/// A path segment with everything but unreserved characters escaped.
fn segment(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// A service change, through the running node when there is one (it
/// applies at once), else in services.json (applied at the next start).
enum Change {
    Add(NewService),
    Update(String, ServicePatch),
    Remove(String),
}

async fn change_service(
    config_path: Option<PathBuf>,
    config: &NodeConfig,
    change: Change,
) -> anyhow::Result<(ManagedService, bool)> {
    let client = LocalClient::new(&config.data_dir);
    let answer = match &change {
        Change::Add(new) => client.call(Method::POST, "/v1/services", Some(new)).await,
        Change::Update(id, patch) => {
            client
                .call(
                    Method::PATCH,
                    &format!("/v1/services/{}", segment(id)),
                    Some(patch),
                )
                .await
        }
        Change::Remove(id) => {
            client
                .call::<(), _>(
                    Method::DELETE,
                    &format!("/v1/services/{}", segment(id)),
                    None,
                )
                .await
        }
    };
    match answer {
        Ok(service) => return Ok((service, true)),
        Err(LocalError::NotRunning(_)) => {}
        Err(error) => return Err(error.into()),
    }
    let source = ServiceSource::new(config_path, &config.data_dir);
    let config_services = source.config_services(&config.services)?;
    let (service, _) = services::modify(
        &config.data_dir,
        &config_services,
        |registry| match change {
            Change::Add(new) => registry.add(new, unix_now()),
            Change::Update(id, patch) => registry.update(&id, patch),
            Change::Remove(id) => registry.remove(&id),
        },
    )??;
    Ok((service, false))
}

/// `palveni-node service …`.
async fn service(
    config_path: Option<PathBuf>,
    config: &NodeConfig,
    command: ServiceCommand,
) -> anyhow::Result<()> {
    let applied = |running: bool| {
        if running {
            "Applied."
        } else {
            "Saved; the node applies it when it starts."
        }
    };
    match command {
        ServiceCommand::List { json } => {
            let source = ServiceSource::new(config_path, &config.data_dir);
            let list = source.load(&config.services)?.list();
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else if list.is_empty() {
                println!(
                    "No services yet. Add one with `palveni-node service add <name> --target host:port`."
                );
            } else {
                for listed in &list {
                    println!("{}", describe(listed));
                }
            }
        }
        ServiceCommand::Probe => {
            let found = palveni_connect_node::probe::probe().await;
            if found.is_empty() {
                println!("Found no common services on this machine.");
            }
            for service in found {
                println!(
                    "{}  {}  ({})   add: palveni-node service add {:?} --target {} --kind {}",
                    service.name,
                    service.target,
                    service.kind,
                    service.name,
                    service.target,
                    service.kind
                );
            }
        }
        ServiceCommand::Add {
            name,
            target,
            kind,
            id,
        } => {
            let new = NewService {
                name,
                target,
                kind,
                id,
            };
            let (added, running) = change_service(config_path, config, Change::Add(new)).await?;
            println!(
                "Added {} [{}] -> {} ({}). {}",
                added.name,
                added.id,
                added.target,
                added.kind,
                applied(running)
            );
        }
        ServiceCommand::Rename { service, name } => {
            let patch = ServicePatch {
                name: Some(name),
                ..ServicePatch::default()
            };
            let (renamed, running) =
                change_service(config_path, config, Change::Update(service, patch)).await?;
            println!(
                "Renamed [{}] to {}; its id stays. {}",
                renamed.id,
                renamed.name,
                applied(running)
            );
        }
        ServiceCommand::Set {
            service,
            target,
            kind,
        } => {
            if target.is_none() && kind.is_none() {
                anyhow::bail!("give --target, --kind or both");
            }
            let retargeted = target.is_some();
            let patch = ServicePatch {
                target,
                kind,
                ..ServicePatch::default()
            };
            let (changed, running) =
                change_service(config_path, config, Change::Update(service, patch)).await?;
            println!(
                "{} [{}] -> {} ({}).{} {}",
                changed.name,
                changed.id,
                changed.target,
                changed.kind,
                if retargeted {
                    " Streams to its old target end."
                } else {
                    ""
                },
                applied(running)
            );
        }
        ServiceCommand::Remove { service } => {
            let (removed, running) =
                change_service(config_path, config, Change::Remove(service)).await?;
            println!(
                "Removed {} [{}]; streams to it end. Its id is not reused on its own. {}",
                removed.name,
                removed.id,
                applied(running)
            );
        }
    }
    Ok(())
}

/// Stops on Ctrl-C or SIGTERM.
async fn stop_signal() {
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
}

async fn run(
    config_path: Option<PathBuf>,
    config: NodeConfig,
    identity: SecretIdentity,
    lock_keys: Vec<EndpointKey>,
    log_file: Option<PathBuf>,
) -> anyhow::Result<()> {
    let logs = logs::init(log_file.as_deref())?;
    let data_dir = config.data_dir.clone();
    let host = NodeHost::new(HostConfig {
        config_path,
        identity,
        lock_keys,
        enroll_key: std::env::var("PALVENI_NODE_ENROLL_KEY")
            .ok()
            .filter(|key| !key.trim().is_empty()),
        options: NodeOptions::default(),
        logs,
        config,
    });
    let shutdown = CancellationToken::new();
    let control = local::bind_control(&data_dir).await?;
    let api = api::routes(ApiState {
        host: host.clone(),
        access: Access::Local,
    });
    let serve =
        axum::serve(control, api).with_graceful_shutdown(shutdown.clone().cancelled_owned());
    let server = tokio::spawn(async move { serve.await });
    let stop = shutdown.clone();
    tokio::spawn(async move {
        stop_signal().await;
        stop.cancel();
    });
    let result = host.run(shutdown.clone()).await;
    shutdown.cancel();
    let _ = server.await;
    remove_socket(&data_dir);
    result
}

fn remove_socket(data_dir: &Path) {
    let _ = std::fs::remove_file(local::socket_path(data_dir));
}
