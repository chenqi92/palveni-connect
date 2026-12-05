//! `palveni-connect-cli`: a command-line client for testing and operations.
//!
//! It does what an app does: signs in, registers this machine as a device,
//! lists nodes, approves node codes, shares nodes and forwards a service to a
//! local port.

use std::io::{BufRead as _, IsTerminal as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use clap::{Parser, Subcommand, ValueEnum};
use palveni_connect_client::{ClientError, Connector, ConnectorOptions, ControlApi};
use palveni_connect_proto::api::{
    AdminUserPatch, EdgeInvite, RegistrationMode, SettingsPatch, ShareRequest,
};
use palveni_connect_proto::cert::{CERTIFICATE_VERSION, DeviceCertificate};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope, write_private_file};
use serde::{Deserialize, Serialize};

#[derive(Parser)]
#[command(
    name = "palveni-connect-cli",
    version,
    about = "Palveni Connect client"
)]
struct Cli {
    /// Where the device key and the session are kept.
    #[arg(long, env = "PALVENI_CLI_STATE")]
    state: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Sign in (password from PALVENI_PASSWORD or standard input) and
    /// register this machine as a device.
    Login {
        /// Control server URL; several may be given, the fastest is used.
        #[arg(long = "server", required = true)]
        servers: Vec<String>,
        username: String,
        /// Create the account (when the server allows sign-up).
        #[arg(long)]
        sign_up: bool,
        /// A registration channel's invite code, for `--sign-up`.
        #[arg(long, requires = "sign_up")]
        invite: Option<String>,
    },
    Logout,
    /// Nodes you own or that were shared with you.
    Nodes,
    /// Approve the code a node shows, adding it to your account: its first
    /// 8 symbols on the node's network, all 16 from anywhere.
    Approve {
        code: String,
    },
    /// Create a one-time key for enrolling a headless node.
    EnrollKey,
    /// Share one of your nodes.
    Share {
        node: String,
        username: String,
        /// Comma-separated service ids; all services when omitted.
        #[arg(long, value_delimiter = ',')]
        services: Vec<String>,
        #[arg(long)]
        days: Option<u64>,
    },
    Shares {
        node: String,
    },
    Unshare {
        share: String,
    },
    /// Forward a service of a node to a local port until interrupted.
    Forward {
        node: String,
        service: String,
        #[arg(long, default_value = "127.0.0.1:0")]
        listen: SocketAddr,
    },
    #[command(subcommand)]
    Admin(AdminCommand),
    /// Print this machine's device key (what a node owner certifies).
    DeviceKey,
    /// Node lock: owner-held keys that certify devices, so that a
    /// compromised control server cannot open tunnels to locked nodes.
    #[command(subcommand)]
    Lock(LockCommand),
}

#[derive(Subcommand)]
enum LockCommand {
    /// Create a lock key; keep it on a machine you trust, never on the server.
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// Certify a device key with a lock key; prints the certificate.
    Sign {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        device: EndpointKey,
        #[arg(long, default_value = "")]
        label: String,
        /// Comma-separated service ids; all services when omitted.
        #[arg(long, value_delimiter = ',')]
        services: Vec<String>,
        /// Node keys it is valid for; every node trusting the lock key when omitted.
        #[arg(long = "node")]
        nodes: Vec<EndpointKey>,
        /// Validity in days; renew before it runs out.
        #[arg(long, default_value_t = 365, conflicts_with = "forever")]
        days: u64,
        /// Never expires (revoke with `revoked_devices` on the node instead).
        #[arg(long)]
        forever: bool,
    },
    /// Keep a certificate this machine received; it is presented to locked nodes.
    Add { certificate: String },
    /// A node's lock, read through the tunnel.
    Status { node: String },
    /// Lock a node that has no lock yet: only its owner, within 30 minutes
    /// of the node enrolling with the code it showed. Certify this machine
    /// with the key first (`lock sign`, then `lock add`).
    Set {
        node: String,
        /// Lock public keys the node will trust.
        #[arg(long = "lock-key", required = true)]
        keys: Vec<EndpointKey>,
    },
    /// Change a locked node's keys (the new set), signed with a current lock key.
    Change {
        node: String,
        /// A current lock key of the node (its secret key file).
        #[arg(long)]
        key: PathBuf,
        #[arg(long = "lock-key", required = true)]
        keys: Vec<EndpointKey>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Registration {
    Open,
    Closed,
}

#[derive(Subcommand)]
enum AdminCommand {
    Settings {
        #[arg(long)]
        registration: Option<Registration>,
        #[arg(long)]
        data_relay: Option<bool>,
        #[arg(long)]
        data_relay_open_to_all: Option<bool>,
    },
    Users,
    /// Give an account the data relay (`true` sets it to on) or hand the
    /// decision back to its registration channel (`false` sets inherit).
    RelayAllow {
        username: String,
        allow: bool,
    },
    Edges,
    InviteEdge {
        name: String,
        #[arg(long)]
        region: Option<String>,
    },
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    server: Option<String>,
    server_key: Option<EndpointKey>,
    session: Option<String>,
    device_id: Option<String>,
    #[serde(default)]
    certificates: Vec<String>,
}

struct Paths {
    key: PathBuf,
    state: PathBuf,
}

fn paths(dir: Option<PathBuf>) -> anyhow::Result<Paths> {
    let dir = match dir {
        Some(dir) => dir,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?)
            .join(".config/palveni-connect-cli"),
    };
    Ok(Paths {
        key: dir.join("device.key"),
        state: dir.join("state.json"),
    })
}

fn load_state(path: &Path) -> anyhow::Result<State> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(error.into()),
    }
}

fn save_state(path: &Path, state: &State) -> anyhow::Result<()> {
    write_private_file(path, &serde_json::to_vec_pretty(state)?)?;
    Ok(())
}

fn read_password() -> anyhow::Result<String> {
    if let Ok(password) = std::env::var("PALVENI_PASSWORD") {
        return Ok(password);
    }
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password("password: ")?);
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn signed_in(state: &State) -> anyhow::Result<ControlApi> {
    let server = state
        .server
        .as_deref()
        .context("not signed in; run `login` first")?;
    let api = ControlApi::new(server)?;
    api.set_session_token(state.session.clone());
    Ok(api)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let paths = paths(cli.state)?;
    let mut state = load_state(&paths.state)?;
    match cli.command {
        Command::Login {
            servers,
            username,
            sign_up,
            invite,
        } => {
            let (api, info) = ControlApi::fastest(&servers, None).await?;
            let password = read_password()?;
            let session = if sign_up {
                api.sign_up(&username, &password, invite.as_deref()).await?
            } else {
                api.login(&username, &password).await?
            };
            let identity = SecretIdentity::load_or_create(&paths.key)?;
            let registered = api.devices().await?;
            let device = match registered
                .into_iter()
                .find(|device| device.endpoint_id == identity.public())
            {
                Some(device) => device,
                None => {
                    let name = std::env::var("HOSTNAME").unwrap_or_else(|_| "cli".into());
                    api.register_device(&identity, &name, Some(std::env::consts::OS))
                        .await?
                }
            };
            state = State {
                server: Some(api.base_url().to_owned()),
                server_key: Some(info.server_key),
                session: Some(session.token),
                device_id: Some(device.id.clone()),
                certificates: std::mem::take(&mut state.certificates),
            };
            save_state(&paths.state, &state)?;
            println!(
                "signed in as {} via {} (device {}, data relay {})",
                session.user.username,
                api.base_url(),
                device.id,
                if session.user.data_relay { "on" } else { "off" }
            );
        }
        Command::Logout => {
            if let Ok(api) = signed_in(&state) {
                let _ = api.logout().await;
            }
            state.session = None;
            save_state(&paths.state, &state)?;
        }
        Command::Nodes => {
            for node in signed_in(&state)?.nodes().await? {
                let services: Vec<&str> = node.services.iter().map(|s| s.id.as_str()).collect();
                println!(
                    "{}\t{}\towner={}{}\tonline={}\tservices={}",
                    node.id,
                    node.name,
                    node.owner_name,
                    if node.shared { " (shared)" } else { "" },
                    node.online,
                    services.join(",")
                );
            }
        }
        Command::Approve { code } => {
            let node = signed_in(&state)?.approve_node(&code).await?;
            println!("added node {} ({})", node.name, node.id);
        }
        Command::EnrollKey => {
            let key = signed_in(&state)?.create_enroll_key().await?;
            println!("{}", key.key);
            eprintln!(
                "valid for {} minutes",
                key.expires_at.saturating_sub(unix_now()) / 60
            );
        }
        Command::Share {
            node,
            username,
            services,
            days,
        } => {
            let request = ShareRequest {
                username,
                services: if services.is_empty() {
                    ServiceScope::all()
                } else {
                    ServiceScope::only(services)
                },
                expires_at: days.map(|days| unix_now() + days * 86_400),
            };
            let share = signed_in(&state)?.share(&node, &request).await?;
            println!("shared as {}", share.id);
        }
        Command::Shares { node } => {
            for share in signed_in(&state)?.shares(&node).await? {
                println!(
                    "{}\t{}\tservices={}\texpires={}",
                    share.id,
                    share.grantee_name,
                    share.services.ids().join(","),
                    share.expires_at.map_or("never".into(), |at| at.to_string())
                );
            }
        }
        Command::Unshare { share } => signed_in(&state)?.unshare(&share).await?,
        Command::Forward {
            node,
            service,
            listen,
        } => forward(&paths, &state, &node, &service, listen).await?,
        Command::Admin(command) => admin(signed_in(&state)?, command).await?,
        Command::DeviceKey => {
            println!("{}", SecretIdentity::load_or_create(&paths.key)?.public());
        }
        Command::Lock(LockCommand::Status { node }) => {
            let lock = connector(&paths, &state).await?.node_lock(&node).await?;
            print_lock(&lock);
        }
        Command::Lock(LockCommand::Set { node, keys }) => {
            let lock = connector(&paths, &state)
                .await?
                .lock_node(&node, keys)
                .await?;
            print_lock(&lock);
        }
        Command::Lock(LockCommand::Change { node, key, keys }) => {
            let lock_key = SecretIdentity::load(&key)?;
            let lock = connector(&paths, &state)
                .await?
                .change_node_lock(&node, &lock_key, keys)
                .await?;
            print_lock(&lock);
        }
        Command::Lock(command) => lock(&paths, &mut state, command)?,
    }
    Ok(())
}

fn print_lock(lock: &palveni_connect_client::lock::NodeLock) {
    if lock.is_locked() {
        for key in &lock.keys {
            println!(
                "lock key\t{}\t{key}",
                palveni_connect_client::lock::fingerprint(key)
            );
        }
    } else {
        println!("unlocked");
    }
    println!("generation\t{}", lock.generation);
    if let Some(until) = lock.first_lock_until {
        println!(
            "first lock\topen for {} more minutes",
            until.saturating_sub(unix_now()) / 60
        );
    }
}

/// This machine's connector, with the certificates it keeps.
async fn connector(paths: &Paths, state: &State) -> anyhow::Result<Connector> {
    let api = signed_in(state)?;
    let device_id = state
        .device_id
        .as_deref()
        .context("this machine is not registered")?;
    let identity = SecretIdentity::load(&paths.key)?;
    let info = api.info().await?;
    if state.server_key.is_some_and(|key| key != info.server_key) {
        anyhow::bail!("the control server's key changed since you signed in");
    }
    let connector = Connector::bind(
        &identity,
        api,
        device_id,
        &info.relays,
        ConnectorOptions::default(),
    )
    .await?;
    connector.set_certificates(state.certificates.clone());
    Ok(connector)
}

fn lock(paths: &Paths, state: &mut State, command: LockCommand) -> anyhow::Result<()> {
    match command {
        LockCommand::Keygen { out } => {
            let key = SecretIdentity::generate()?;
            key.save_new(&out)?;
            println!("{}", key.public());
            eprintln!(
                "Lock key written to {}. The line above is its public key: pass it to a new \
                 node as PALVENI_NODE_LOCK_KEYS, or lock a node with `lock set`, or add it to \
                 `[lock] keys` in node.toml. The key file itself never goes to the control \
                 server.",
                out.display()
            );
        }
        LockCommand::Sign {
            key,
            device,
            label,
            services,
            nodes,
            days,
            forever,
        } => {
            let key = SecretIdentity::load(&key)?;
            let now = unix_now();
            let certificate = DeviceCertificate {
                v: CERTIFICATE_VERSION,
                signer: key.public(),
                device,
                label,
                services: if services.is_empty() {
                    ServiceScope::all()
                } else {
                    ServiceScope::only(services)
                },
                nodes,
                issued_at: now,
                expires_at: (!forever).then(|| now + days.saturating_mul(86_400)),
            };
            println!("{}", certificate.sign(&key)?);
        }
        LockCommand::Add { certificate } => {
            let certificate = certificate.trim().to_owned();
            if !certificate.starts_with("pcc1.") {
                anyhow::bail!("not a device certificate");
            }
            if !state.certificates.contains(&certificate) {
                state.certificates.push(certificate);
            }
            save_state(&paths.state, state)?;
        }
        LockCommand::Status { .. } | LockCommand::Set { .. } | LockCommand::Change { .. } => {}
    }
    Ok(())
}

async fn forward(
    paths: &Paths,
    state: &State,
    node: &str,
    service: &str,
    listen: SocketAddr,
) -> anyhow::Result<()> {
    let connector = connector(paths, state).await?;
    let tunnel = connector
        .open(node, Some(ServiceScope::only([service])))
        .await
        .map_err(explain)?;
    let forward = tunnel.forward(service, listen).await?;
    println!("{service} on node {node} is at {}", forward.local_addr());
    if !tunnel.relay_allowed() {
        println!("(no relay allowance: works once a direct connection is established)");
    }
    let mut last = None;
    loop {
        let path = tunnel.path();
        if last.as_ref() != Some(&(path.kind, path.remote.clone())) {
            println!(
                "path: {:?} {} rtt={:?}",
                path.kind,
                path.remote.as_deref().unwrap_or("-"),
                path.rtt
            );
            last = Some((path.kind, path.remote.clone()));
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            reason = tunnel.closed() => anyhow::bail!("the tunnel closed: {reason}"),
            () = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
    tunnel.close();
    connector.close().await;
    Ok(())
}

fn explain(error: ClientError) -> anyhow::Error {
    match error {
        ClientError::NotFound => anyhow::anyhow!("no such node, or it is not shared with you"),
        other => other.into(),
    }
}

async fn admin(api: ControlApi, command: AdminCommand) -> anyhow::Result<()> {
    match command {
        AdminCommand::Settings {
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
            let settings = if patch == SettingsPatch::default() {
                api.admin_settings().await?
            } else {
                api.admin_update_settings(&patch).await?
            };
            println!("{}", serde_json::to_string_pretty(&settings)?);
        }
        AdminCommand::Users => {
            for user in api.admin_users().await? {
                println!(
                    "{}\t{}\tadmin={}\tdisabled={}\tchannel={}\tdata_relay={}\tdata_relay_allowed={}",
                    user.id,
                    user.username,
                    user.is_admin,
                    user.disabled,
                    user.channel.as_deref().unwrap_or("-"),
                    user.data_relay_mode.as_str(),
                    user.data_relay_allowed
                );
            }
        }
        AdminCommand::RelayAllow { username, allow } => {
            let user = api
                .admin_users()
                .await?
                .into_iter()
                .find(|user| user.username.eq_ignore_ascii_case(&username))
                .context("no such account")?;
            let patch = AdminUserPatch {
                data_relay_allowed: Some(allow),
                ..AdminUserPatch::default()
            };
            let user = api.admin_update_user(&user.id, &patch).await?;
            println!(
                "{} data_relay_allowed={}",
                user.username, user.data_relay_allowed
            );
        }
        AdminCommand::Edges => {
            for edge in api.admin_edges().await? {
                println!(
                    "{}\t{}\tregion={}\tenabled={}\tonline={}",
                    edge.id,
                    edge.name,
                    edge.region.as_deref().unwrap_or("-"),
                    edge.enabled,
                    edge.online
                );
            }
        }
        AdminCommand::InviteEdge { name, region } => {
            let reply = api.admin_invite_edge(&EdgeInvite { name, region }).await?;
            println!("{}", reply.join_token);
        }
    }
    Ok(())
}
