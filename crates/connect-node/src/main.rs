//! `palveni-node`: the home node.

use std::path::PathBuf;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use palveni_connect_node::config::NodeConfig;
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::enroll::{self, EnrollMethod, SavedNode};
use palveni_connect_node::lock::LockState;
use palveni_connect_node::{Node, NodeOptions};
use palveni_connect_proto::api::EnrollStarted;
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::lock::{
    FIRST_LOCK_WINDOW_SECS, check_key_count, fingerprint, parse_keys,
};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity};

#[derive(Parser)]
#[command(name = "palveni-node", version, about = "Palveni Connect home node")]
struct Cli {
    #[arg(long, short, env = "PALVENI_NODE_CONFIG", default_value = "node.toml")]
    config: PathBuf,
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
    /// Serve tunnels. Enrolls first with PALVENI_NODE_ENROLL_KEY when the
    /// node has not joined an account yet; locks itself at its first start
    /// with PALVENI_NODE_LOCK_KEYS (lock public keys from the owner's app,
    /// separated by commas).
    Run {
        #[arg(
            long = "lock-keys",
            env = "PALVENI_NODE_LOCK_KEYS",
            value_name = "KEYS"
        )]
        lock_keys: Option<String>,
    },
    /// Show this node's identity, account, services and lock.
    Status,
    /// The node lock, changed on the node itself (recovery when the owner's
    /// lock keys are lost). A running node applies it within one sync.
    #[command(subcommand)]
    Lock(LockCommand),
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,iroh=warn,noq=warn,portmapper=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let config = NodeConfig::load(&cli.config)?;
    let identity = SecretIdentity::load_or_create(&config.key_path())
        .with_context(|| format!("cannot load the node key {}", config.key_path().display()))?;
    match cli.command {
        Command::Enroll { key } => {
            let saved = enroll(&config, &identity, key.as_deref()).await?;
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
        Command::Run { lock_keys } => {
            // A list that does not parse must not leave the node unlocked.
            let lock_keys = match lock_keys.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => {
                    let keys = parse_keys(text).context("PALVENI_NODE_LOCK_KEYS is not valid")?;
                    check_key_count(&keys).context("PALVENI_NODE_LOCK_KEYS")?;
                    keys
                }
                _ => Vec::new(),
            };
            run(config, identity, lock_keys).await
        }
        Command::Lock(command) => lock(&config, command),
        Command::Status => {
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
            for service in &config.services {
                println!(
                    "service:     {} -> {} ({})",
                    service.id, service.target, service.kind
                );
            }
            print_lock(&config)
        }
    }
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

async fn enroll(
    config: &NodeConfig,
    identity: &SecretIdentity,
    key: Option<&str>,
) -> anyhow::Result<SavedNode> {
    let path = config.credentials_path();
    if let Some(saved) = SavedNode::load(&path)? {
        anyhow::bail!(
            "this node already belongs to {}; delete {} to enroll it again",
            saved.credentials.owner_name,
            path.display()
        );
    }
    let control = ControlClient::new(&config.control_url)?;
    let name = config.display_name();
    let method = if key.is_some() {
        EnrollMethod::Key
    } else {
        EnrollMethod::Code
    };
    let credentials = match key {
        Some(key) => enroll::with_key(&control, identity, &name, key).await?,
        None => enroll::with_code(&control, identity, &name, show_code).await?,
    };
    if let Some(expected) = config.server_key
        && credentials.server_key != expected
    {
        anyhow::bail!(
            "the control server presented the signing key {}, but node.toml pins {expected}; \
             not enrolling",
            credentials.server_key
        );
    }
    let saved = SavedNode {
        control_url: config.control_url.clone(),
        credentials,
        enrolled_at: Some(unix_now()),
        enrolled_with: Some(method),
    };
    saved.save(&path)?;
    // Also in the log of a node that enrolled at its first start, so its
    // owner can check whose account it joined.
    tracing::info!(
        account = %saved.credentials.owner_name,
        node = %identity.public(),
        "joined an account"
    );
    Ok(saved)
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

async fn run(
    config: NodeConfig,
    identity: SecretIdentity,
    lock_keys: Vec<EndpointKey>,
) -> anyhow::Result<()> {
    let saved = match SavedNode::load(&config.credentials_path())? {
        Some(saved) => saved,
        None => {
            let key = std::env::var("PALVENI_NODE_ENROLL_KEY").ok();
            if key.is_none() {
                anyhow::bail!(
                    "this node has not joined an account: run `palveni-node enroll`, or set \
                     PALVENI_NODE_ENROLL_KEY to a key created in the app"
                );
            }
            enroll(&config, &identity, key.as_deref()).await?
        }
    };
    if let Some(expected) = config.server_key
        && saved.credentials.server_key != expected
    {
        anyhow::bail!(
            "this node pinned the signing key {} at enrollment, but node.toml names {expected}",
            saved.credentials.server_key
        );
    }
    if saved.control_url.trim_end_matches('/') != config.control_url.trim_end_matches('/') {
        anyhow::bail!(
            "this node enrolled with {} but the configuration names {}",
            saved.control_url,
            config.control_url
        );
    }
    let options = NodeOptions {
        port: config.port,
        lock: config.lock.clone(),
        initial_lock_keys: lock_keys,
        lock_file: Some(config.lock_path()),
        first_lock_until: saved.first_lock_until(),
        ..NodeOptions::default()
    };
    let node = Node::start(
        identity,
        &config.control_url,
        saved.credentials,
        config.services,
        options,
    )?;
    tokio::signal::ctrl_c().await?;
    node.shutdown().await;
    Ok(())
}
