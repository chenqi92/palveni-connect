//! `palveni-node`: the home node. Started as `paln`, it opens the terminal
//! console (`palveni-node console`).

mod sharing;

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
use palveni_connect_node::services::{
    self, ListedService, ManagedService, NewService, ServicePatch, ServiceSource, Source,
};
use palveni_connect_node::{logs, webserver};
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
        /// Serve the web page to a NAS system's gateway on this Unix socket
        /// (fnOS: ${TRIM_APPDEST}/app.sock); the gateway checks the NAS
        /// sign-in and only administrators get in.
        #[arg(long, value_name = "PATH")]
        gateway_socket: Option<PathBuf>,
        /// The path the gateway serves the page under.
        #[arg(long, value_name = "PATH", default_value = "/app/palveninode")]
        gateway_prefix: String,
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
    /// Review claimed requests for this node and approve them locally.
    #[command(subcommand)]
    Sharing(sharing::Command),
    /// The web page: off unless [web] enabled in node.toml, or opened here
    /// for a while. Only on this machine and the home network.
    #[command(subcommand)]
    Web(WebCommand),
    /// macOS: start the node at boot, as you, before anyone signs in (a
    /// launchd daemon). Needs sudo.
    #[command(subcommand)]
    Autostart(AutostartCommand),
    /// Check for a newer release, verify SHA256SUMS, update this binary in
    /// place and restart the running node service.
    Update {
        /// Only check whether a newer release exists; change nothing.
        #[arg(long)]
        check: bool,
        /// Install without asking for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
        /// If tunnels are currently open, wait until idle (up to 30 minutes)
        /// before replacing and restarting.
        #[arg(long)]
        wait_idle: bool,
        /// Print output only when an update is applied or an error occurs.
        #[arg(long, short = 'q')]
        quiet: bool,
    },
    /// Internal JSON-line stdio controller for desktop GUI frontends.
    #[command(hide = true)]
    DesktopStdio {
        #[arg(long, value_name = "PATH")]
        data_dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum AutostartCommand {
    /// Install and start the daemon. Without a node.toml, writes one in
    /// ~/Library/Application Support/Palveni Node with the web page on
    /// (this Mac only, http://127.0.0.1:7272).
    Enable {
        /// The control server, for a new node.toml.
        #[arg(long, default_value = palveni_connect_node::autostart::DEFAULT_CONTROL_URL)]
        control_url: String,
        /// Its signing key, for a new node.toml (known for the default).
        #[arg(long)]
        server_key: Option<String>,
        /// Whose node it is (default: the user who ran sudo).
        #[arg(long)]
        user: Option<String>,
        /// Show what would be installed, and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop the daemon and remove it.
    Disable,
    /// Whether it is installed and running.
    Status,
}

#[derive(Subcommand)]
enum WebCommand {
    /// Whether it is open, where, and whether a password is set.
    Status,
    /// Open it for a while: 1h or 4h (the most); it closes by itself.
    Open {
        #[arg(default_value = "1h")]
        duration: String,
    },
    /// Close it now (pages opened by [web] enabled stay open).
    Close,
    /// A one-time code to set the password on the page (valid 24 hours).
    SetupCode,
    /// Set the password from standard input (one line), e.g. in an
    /// installer.
    SetPassword {
        #[arg(long)]
        stdin: bool,
    },
    /// Forget the password and sign everyone out; the page asks for a
    /// setup code again.
    ResetPassword,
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
        .is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            lower == "paln" || lower.starts_with("paln.")
        })
}

fn main() -> anyhow::Result<()> {
    palveni_connect_node::update::cleanup_stale_files();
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
    if let Command::DesktopStdio { data_dir } = cli.command {
        return palveni_connect_node::desktop::run_stdio(data_dir).await;
    }
    if let Command::Autostart(command) = cli.command {
        logs::init_plain();
        return autostart(cli.config, command);
    }
    if let Command::Update {
        check,
        yes,
        wait_idle,
        quiet,
    } = cli.command
    {
        logs::init_plain();
        let resolved = resolve_config(cli.config).ok();
        return update_command(
            resolved.as_ref().map(|(_, cfg)| cfg),
            check,
            yes,
            wait_idle,
            quiet,
        )
        .await;
    }
    let (config_path, config) = resolve_config(cli.config)?;
    if !matches!(cli.command, Command::Run { .. }) {
        logs::init_plain();
    }
    if let Command::Sharing(command) = cli.command {
        return sharing::run(config_path, &config, command).await;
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
            gateway_socket,
            gateway_prefix,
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
            run(
                config_path,
                config,
                identity,
                lock_keys,
                log_file,
                gateway_socket.map(|socket| (socket, gateway_prefix)),
            )
            .await
        }
        Command::Lock(command) => lock(&config, command),
        Command::Web(command) => web_command(&config, command),
        Command::Service(command) => service(config_path, &config, command).await,
        Command::Status => status(config_path, &config, &identity).await,
        Command::Console { .. }
        | Command::Sharing(_)
        | Command::Autostart(_)
        | Command::Update { .. }
        | Command::DesktopStdio { .. } => Ok(()),
    }
}

async fn status(
    config_path: Option<PathBuf>,
    config: &NodeConfig,
    identity: &SecretIdentity,
) -> anyhow::Result<()> {
    let client = LocalClient::new(&config.data_dir);
    let running: Option<HostStatus> = client.get("/v1/status").await.ok();
    print!("version:     {}", env!("CARGO_PKG_VERSION"));
    if let Some(latest) = running
        .as_ref()
        .filter(|st| st.update.update_available)
        .and_then(|st| st.update.latest_version.as_deref())
    {
        println!(" (v{latest} available; run `palveni-node update`)");
    } else {
        println!();
    }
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

fn parse_duration(text: &str) -> anyhow::Result<u64> {
    let text = text.trim().to_ascii_lowercase();
    let (number, unit) = text.split_at(text.trim_end_matches(char::is_alphabetic).len());
    let number: u64 = number
        .parse()
        .context("give a duration such as 1h or 30m")?;
    match unit {
        "h" | "" => Ok(number * 3600),
        "m" | "min" => Ok(number * 60),
        _ => anyhow::bail!("give a duration such as 1h or 30m"),
    }
}

/// `palveni-node web …`: works on the files in the data directory; a
/// running node notices within a second.
fn web_command(config: &NodeConfig, command: WebCommand) -> anyhow::Result<()> {
    use palveni_connect_node::web;
    let data_dir = &config.data_dir;
    match command {
        WebCommand::Status => {
            let state = web::WebState::load(data_dir);
            let auth = web::AuthFile::load(data_dir)?;
            if config.web.enabled {
                println!("web page:    always open ([web] enabled)");
            } else if let Some(until) = state.open_now(unix_now()) {
                println!(
                    "web page:    open for {} more minutes",
                    until.saturating_sub(unix_now()).div_ceil(60)
                );
            } else {
                println!("web page:    closed");
            }
            println!("listen:      {}", config.web.listen.join(", "));
            println!(
                "password:    {}",
                if auth.password_hash.is_some() {
                    "set"
                } else {
                    "not set (the page asks for a setup code)"
                }
            );
        }
        WebCommand::Open { duration } => {
            let until = web::open_for(data_dir, parse_duration(&duration)?)?;
            if let Some(until) = until {
                println!(
                    "The web page is open for {} minutes, on {}; it closes by itself.",
                    until.saturating_sub(unix_now()) / 60,
                    config.web.listen.join(", ")
                );
            }
            if web::AuthFile::load(data_dir)?.password_hash.is_none() {
                let (code, _) = web::issue_setup_code(data_dir)?;
                println!("No password yet: set one on the page with the setup code {code}");
            }
        }
        WebCommand::Close => {
            web::open_for(data_dir, 0)?;
            println!("Closed.");
            if config.web.enabled {
                println!(
                    "node.toml has [web] enabled = true: the page stays open until you change that."
                );
            }
        }
        WebCommand::SetupCode => {
            let (code, _) = web::issue_setup_code(data_dir)?;
            println!("Setup code (valid 24 hours, works once): {code}");
        }
        WebCommand::SetPassword { stdin } => {
            if !stdin {
                anyhow::bail!("pass the password on standard input with --stdin");
            }
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            web::set_password(data_dir, line.trim_end_matches(['\r', '\n']))?;
            println!("Password set.");
        }
        WebCommand::ResetPassword => {
            web::reset_password(data_dir)?;
            println!("Password forgotten and everyone signed out; the page asks for a setup code.");
        }
    }
    Ok(())
}

/// What a command prints, if it succeeds.
#[cfg(target_os = "macos")]
fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(target_os = "macos")]
fn run_checked(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let status = std::process::Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("cannot run {program}"))?;
    if !status.success() {
        anyhow::bail!("{program} {} failed ({status})", args.join(" "));
    }
    Ok(())
}

/// Hands `path` (and what is under it) to `uid`:`gid`.
#[cfg(target_os = "macos")]
fn chown_tree(path: &Path, uid: u32, gid: u32) -> anyhow::Result<()> {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))
        .with_context(|| format!("cannot hand {} to the user", path.display()))?;
    if path.is_dir() && !path.is_symlink() {
        for entry in std::fs::read_dir(path)? {
            chown_tree(&entry?.path(), uid, gid)?;
        }
    }
    Ok(())
}

/// `palveni-node autostart …` (macOS).
#[cfg(not(target_os = "macos"))]
fn autostart(_config: Option<PathBuf>, _command: AutostartCommand) -> anyhow::Result<()> {
    anyhow::bail!(
        "autostart is for macOS. On Linux, use the systemd unit that comes with the release \
         (palveni-node.service); on Windows, enable Start at Login in Palveni Node."
    )
}

/// `palveni-node autostart …` (macOS).
#[cfg(target_os = "macos")]
fn autostart(config: Option<PathBuf>, command: AutostartCommand) -> anyhow::Result<()> {
    use palveni_connect_node::autostart as daemon;
    match command {
        AutostartCommand::Status => {
            if !Path::new(daemon::PLIST).exists() {
                println!("Not installed. Install with: sudo palveni-node autostart enable");
                return Ok(());
            }
            let printed = output_of(
                "launchctl",
                &["print", &format!("system/{}", daemon::LABEL)],
            )
            .unwrap_or_default();
            let state = printed
                .lines()
                .find_map(|line| line.trim().strip_prefix("state = "))
                .unwrap_or("not loaded");
            println!("Installed ({}); state: {state}", daemon::PLIST);
            Ok(())
        }
        AutostartCommand::Disable => {
            let _ = std::process::Command::new("launchctl")
                .args(["bootout", &format!("system/{}", daemon::LABEL)])
                .status();
            match std::fs::remove_file(daemon::PLIST) {
                Ok(()) => println!("Stopped and removed. The node's files stay in place."),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    println!("Not installed.");
                }
                Err(error) => anyhow::bail!(
                    "cannot remove {} ({error}); run it with sudo",
                    daemon::PLIST
                ),
            }
            Ok(())
        }
        AutostartCommand::Enable {
            control_url,
            server_key,
            user,
            dry_run,
        } => {
            let user = user
                .or_else(|| std::env::var("SUDO_USER").ok())
                .or_else(|| std::env::var("USER").ok())
                .filter(|user| !user.is_empty() && user != "root")
                .context("say whose node it is with --user")?;
            let home = output_of(
                "dscl",
                &[".", "-read", &format!("/Users/{user}"), "NFSHomeDirectory"],
            )
            .and_then(|line| line.split_once(':').map(|(_, home)| home.trim().to_owned()))
            .map_or_else(|| PathBuf::from("/Users").join(&user), PathBuf::from);
            let binary = std::env::current_exe()?.canonicalize()?;
            if output_of(
                "xattr",
                &["-p", "com.apple.quarantine", &binary.display().to_string()],
            )
            .is_some()
            {
                anyhow::bail!(
                    "{} still carries the download quarantine, and launchd would refuse to start \
                     it. Clear it first:\n    xattr -d com.apple.quarantine {}",
                    binary.display(),
                    binary.display()
                );
            }
            let dir = daemon::support_dir(&home);
            let config_path = config.unwrap_or_else(|| dir.join("node.toml"));
            let log = dir.join("palveni-node.log");
            let plist = daemon::plist(&binary, &config_path, &log, &user);
            let new_config = (!config_path.exists()).then(|| {
                let key = server_key.clone().or_else(|| {
                    (control_url.trim_end_matches('/') == daemon::DEFAULT_CONTROL_URL)
                        .then(|| daemon::DEFAULT_SERVER_KEY.to_owned())
                });
                daemon::default_config(&control_url, key.as_deref(), &dir.join("data"))
            });
            if dry_run {
                println!("user:    {user}");
                println!("binary:  {}", binary.display());
                println!(
                    "config:  {}{}",
                    config_path.display(),
                    if new_config.is_some() {
                        " (would be written)"
                    } else {
                        ""
                    }
                );
                println!("log:     {}", log.display());
                println!("plist:   {}\n", daemon::PLIST);
                print!("{plist}");
                if let Some(text) = new_config {
                    println!("\n# {}\n{text}", config_path.display());
                }
                return Ok(());
            }
            let uid: u32 = output_of("id", &["-u", &user])
                .context("unknown user")?
                .parse()?;
            let gid: u32 = output_of("id", &["-g", &user])
                .context("unknown user")?
                .parse()?;
            std::fs::create_dir_all(&dir)?;
            if let Some(text) = new_config {
                std::fs::write(&config_path, text)?;
                println!("Wrote {}", config_path.display());
            }
            let node = NodeConfig::load(&config_path)?;
            std::fs::create_dir_all(&node.data_dir)?;
            let mut code = None;
            if node.web.enabled
                && palveni_connect_node::web::AuthFile::load(&node.data_dir)?
                    .password_hash
                    .is_none()
            {
                code = Some(palveni_connect_node::web::issue_setup_code(&node.data_dir)?.0);
            }
            chown_tree(&dir, uid, gid)?;
            if !node.data_dir.starts_with(&dir) {
                chown_tree(&node.data_dir, uid, gid)?;
            }
            std::fs::write(daemon::PLIST, &plist)
                .with_context(|| format!("cannot write {}; run it with sudo", daemon::PLIST))?;
            let _ = std::process::Command::new("launchctl")
                .args(["bootout", &format!("system/{}", daemon::LABEL)])
                .status();
            run_checked("launchctl", &["bootstrap", "system", daemon::PLIST])?;
            println!("The node starts at boot now, as {user}, and is running.");
            println!(
                "Terminal console: paln   (or: palveni-node --config \"{}\" console)",
                config_path.display()
            );
            if node.web.enabled {
                println!("Web page on this Mac: http://127.0.0.1:7272");
            }
            if let Some(code) = code {
                println!("Set its password with the setup code {code} (valid 24 hours).");
            }
            Ok(())
        }
    }
}

/// Stops on Ctrl-C or SIGTERM.
#[cfg(unix)]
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

/// Stops on Ctrl-C.
#[cfg(not(unix))]
async fn stop_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn run(
    config_path: Option<PathBuf>,
    config: NodeConfig,
    identity: SecretIdentity,
    lock_keys: Vec<EndpointKey>,
    log_file: Option<PathBuf>,
    gateway: Option<(PathBuf, String)>,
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
    host.enable_auto_reexec();
    let shutdown = CancellationToken::new();
    let control = local::bind_control(&data_dir).await?;
    let api = local::protect(
        &control,
        api::routes(ApiState {
            host: host.clone(),
            access: Access::Local,
        }),
    );
    let serve =
        axum::serve(control, api).with_graceful_shutdown(shutdown.clone().cancelled_owned());
    let server = tokio::spawn(async move { serve.await });
    let stop = shutdown.clone();
    tokio::spawn(async move {
        stop_signal().await;
        stop.cancel();
    });
    tokio::spawn(webserver::supervise(
        host.clone(),
        shutdown.clone(),
        gateway.is_some(),
    ));
    if let Some((socket, prefix)) = gateway {
        let gateway_host = host.clone();
        let stop = shutdown.clone();
        tokio::spawn(async move {
            if let Err(error) = webserver::serve_gateway(gateway_host, socket, prefix, stop).await {
                tracing::error!(error = %format!("{error:#}"), "cannot serve the web page to the gateway");
            }
        });
    }
    let result = host.run(shutdown.clone()).await;
    shutdown.cancel();
    let _ = server.await;
    remove_socket(&data_dir);
    if result.is_ok() && host.take_restart_requested() {
        tracing::info!("restarting palveni-node into updated binary");
        palveni_connect_node::update::reexec_current_process()?;
    }
    result
}

async fn update_command(
    config: Option<&NodeConfig>,
    check_only: bool,
    assume_yes: bool,
    wait_idle: bool,
    quiet: bool,
) -> anyhow::Result<()> {
    use palveni_connect_node::config::UpdateConfig;
    use palveni_connect_node::update::{
        InstallKind, ServiceRestart, can_replace_target, detect_install_kind, download_and_replace,
        fetch_latest_release, is_newer_version, restart_running_service,
    };
    use std::io::IsTerminal as _;

    let exe = std::env::current_exe().context("cannot determine current executable path")?;
    let kind = detect_install_kind(Some(&exe));
    let update_cfg = match config {
        Some(cfg) => cfg.update.clone(),
        None => UpdateConfig::from_env()?,
    };
    let current = env!("CARGO_PKG_VERSION");
    let release = fetch_latest_release(&update_cfg.effective_api_url(), kind).await?;

    if !is_newer_version(current, &release.version) {
        if !quiet {
            println!(
                "palveni-node {current} is already up to date (latest: {}).",
                release.version
            );
        }
        return Ok(());
    }

    if !quiet || check_only {
        println!(
            "Update available: {current} -> {}{}",
            release.version,
            release
                .asset_name
                .as_deref()
                .map(|a| format!(" ({a})"))
                .unwrap_or_default()
        );
    }
    if check_only {
        return Ok(());
    }

    match kind {
        InstallKind::Container => {
            anyhow::bail!(
                "running inside a container; update the image on the host:\n    docker compose pull && docker compose up -d"
            );
        }
        InstallKind::Synology => {
            let url = release
                .asset_url
                .or(release.release_url)
                .unwrap_or_default();
            anyhow::bail!(
                "installed via Synology Package Center; download the new .spk and upgrade via Manual Install:\n    {url}"
            );
        }
        InstallKind::Fnos => {
            let url = release
                .asset_url
                .or(release.release_url)
                .unwrap_or_default();
            anyhow::bail!(
                "installed via fnOS App Center; download the new .fpk and upgrade via Manual Install:\n    {url}"
            );
        }
        _ => {}
    }

    if !can_replace_target(kind, &exe) {
        anyhow::bail!(
            "no permission to replace {} — run with elevated privileges (e.g. `sudo palveni-node update`)",
            exe.display()
        );
    }

    if !assume_yes && std::io::stdin().is_terminal() {
        eprint!(
            "Install palveni-node {} over {}? [Y/n] ",
            release.version,
            exe.display()
        );
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        let trimmed = answer.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && trimmed != "y" && trimmed != "yes" {
            println!("Cancelled.");
            return Ok(());
        }
    }

    if wait_idle && let Some(cfg) = config {
        let client = LocalClient::new(&cfg.data_dir);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30 * 60);
        while std::time::Instant::now() < deadline {
            match client.get::<HostStatus>("/v1/status").await {
                Ok(st) if st.tunnels > 0 => {
                    if !quiet {
                        println!("{} active tunnel(s); waiting for idle window…", st.tunnels);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                }
                _ => break,
            }
        }
    }

    if !quiet {
        println!(
            "Downloading and verifying {} (SHA-256)…",
            release.asset_name.as_deref().unwrap_or("release package")
        );
    }
    download_and_replace(&release, kind, &exe).await?;

    let restarted = match config {
        Some(cfg) => restart_running_service(&cfg.data_dir).await?,
        None => {
            let scratch = std::env::temp_dir().join("palveni-no-data-dir");
            restart_running_service(&scratch).await?
        }
    };
    match restarted {
        ServiceRestart::Systemd => {
            println!(
                "Updated palveni-node {current} -> {} and restarted palveni-node.service.",
                release.version
            );
        }
        ServiceRestart::Launchd => {
            println!(
                "Updated palveni-node {current} -> {} and restarted launchd daemon com.palveni.node.",
                release.version
            );
        }
        ServiceRestart::LocalDaemon => {
            println!(
                "Updated palveni-node {current} -> {} and signaled the running node to restart.",
                release.version
            );
        }
        ServiceRestart::NotRunning => {
            println!("Updated palveni-node {current} -> {}.", release.version);
        }
    }
    Ok(())
}

fn remove_socket(data_dir: &Path) {
    let _ = std::fs::remove_file(local::socket_path(data_dir));
}
