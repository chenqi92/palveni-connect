//! `palveni-node`: the home node.

use std::path::PathBuf;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use palveni_connect_node::config::NodeConfig;
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::enroll::{self, SavedNode};
use palveni_connect_node::{Node, NodeOptions};
use palveni_connect_proto::SecretIdentity;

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
    /// node has not joined an account yet.
    Run,
    /// Show this node's identity, account and services.
    Status,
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
            Ok(())
        }
        Command::Run => run(config, identity).await,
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
            if config.lock.is_on() {
                for key in &config.lock.keys {
                    println!("lock key:    {key}");
                }
            } else {
                println!("lock:        off");
            }
            Ok(())
        }
    }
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
    let credentials = match key {
        Some(key) => enroll::with_key(&control, identity, &name, key).await?,
        None => {
            enroll::with_code(&control, identity, &name, |started| {
                println!();
                println!("  To add this node to your account, open the app and enter:");
                println!();
                println!("      {}", started.user_code);
                println!();
                println!("  Waiting for approval…");
            })
            .await?
        }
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
    };
    saved.save(&path)?;
    Ok(saved)
}

async fn run(config: NodeConfig, identity: SecretIdentity) -> anyhow::Result<()> {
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
    if config.lock.is_on() {
        tracing::info!(
            keys = config.lock.keys.len(),
            "node lock on: only devices certified by the owner's lock keys get in"
        );
    }
    let options = NodeOptions {
        port: config.port,
        lock: config.lock.clone(),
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
