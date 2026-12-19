//! Explicit, local approval for a device asking to use this locked node.

use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::{Context as _, ensure};
use clap::Subcommand;
use palveni_connect_node::config::validate_services;
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::enroll::SavedNode;
use palveni_connect_node::lock::LockState;
use palveni_connect_node::services::ServiceSource;
use palveni_connect_node::{NodeConfig, ServiceConfig};
use palveni_connect_proto::cert::{CERTIFICATE_VERSION, DeviceCertificate};
use palveni_connect_proto::family::NodeInvitation;
use palveni_connect_proto::lock::fingerprint;
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope};
use palveni_connect_ui::text::date;

#[derive(Subcommand)]
pub enum Command {
    /// List claimed requests, device fingerprints and requested services.
    List,
    /// Verify the requesting device's fingerprint and sign its certificate locally.
    Approve {
        /// The request ID shown by `sharing list`.
        id: String,
        /// Existing lock secret file from `palveni-connect-cli lock keygen`.
        /// This node must already trust its public key.
        #[arg(long, value_name = "LOCK_SECRET_FILE")]
        key: PathBuf,
    },
}

fn scope(
    request: &NodeInvitation,
    services: &[ServiceConfig],
    now: u64,
) -> anyhow::Result<ServiceScope> {
    ensure!(!request.claimant.trim().is_empty(), "unclaimed request");
    ensure!(request.expires_at > now, "request has expired");
    ensure!(
        request.access_until.is_none_or(|end| end > now + 1),
        "access has expired"
    );
    let scope = ServiceScope::only(request.services.iter().cloned());
    ensure!(
        scope.is_well_formed()
            && !scope.is_all()
            && scope.ids().len() == request.services.len()
            && scope
                .ids()
                .iter()
                .all(|id| services.iter().any(|s| s.id == *id)),
        "request must name specific services currently offered by this node"
    );
    Ok(scope)
}

fn show(request: &NodeInvitation) {
    println!("Request {:?}", request.id);
    println!(
        "  Account: {:?}  App: {:?}",
        request.claimant,
        request.app.as_deref().unwrap_or("-")
    );
    println!(
        "  Device: {:?}  Fingerprint: {}",
        request.device_name,
        fingerprint(&request.device_key)
    );
    println!("  Requested services: {:?}", request.services);
    println!("  Request expires: {} UTC", date(request.expires_at));
    match request.access_until {
        Some(end) => println!("  Access until: {} UTC", date(end)),
        None => println!("  Access has no expiration"),
    }
}

fn confirm(request: &NodeInvitation) -> anyhow::Result<()> {
    print!("Verify with the requester and enter their device fingerprint to approve: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    ensure!(
        answer
            .trim()
            .eq_ignore_ascii_case(&fingerprint(&request.device_key)),
        "fingerprint not confirmed; approval cancelled"
    );
    Ok(())
}

fn sign(
    config: &NodeConfig,
    node: EndpointKey,
    request: &NodeInvitation,
    services: &[ServiceConfig],
    key: &SecretIdentity,
) -> anyhow::Result<String> {
    let lock = LockState::load(&config.lock_path())?.context("this node has no saved lock")?;
    ensure!(
        lock.is_locked(),
        "use the linked website to approve requests on an unlocked node"
    );
    ensure!(
        lock.keys.contains(&key.public()),
        "this node does not trust the supplied lock key"
    );
    ensure!(
        !config.lock.revoked_devices.contains(&request.device_key),
        "device revoked on this node"
    );
    let now = unix_now();
    Ok(DeviceCertificate {
        v: CERTIFICATE_VERSION,
        signer: key.public(),
        device: request.device_key,
        label: request.device_name.chars().take(128).collect(),
        services: scope(request, services, now)?,
        nodes: vec![node],
        issued_at: now,
        expires_at: request.access_until,
    }
    .sign(key)?)
}

pub async fn run(
    path: Option<PathBuf>,
    config: &NodeConfig,
    command: Command,
) -> anyhow::Result<()> {
    let saved =
        SavedNode::load(&config.credentials_path())?.context("this node has not enrolled")?;
    saved.check_config(config)?;
    let node = SecretIdentity::load(&config.key_path())?.public();
    let client = ControlClient::new(&config.control_url)?;
    ensure!(
        client.info().await?.server_key == saved.credentials.server_key,
        "control server signing key differs from this node's enrollment"
    );
    let requests = client.invitations(&saved.credentials.token).await?;
    let source = ServiceSource::new(path, &config.data_dir);
    let services = source.load(&config.services)?.effective();
    validate_services(&services)?;
    println!("Node {:?} ({})", config.display_name(), fingerprint(&node));
    for service in &services {
        println!("  {} {:?}", service.id, service.info().name);
    }
    let Command::Approve { id, key } = command else {
        if requests.is_empty() {
            println!("No pending requests.");
        }
        for request in &requests {
            show(request);
        }
        return Ok(());
    };
    let mut matching = requests.iter().filter(|r| r.id == id);
    let request = matching
        .next()
        .context("no such pending request on this node")?;
    ensure!(matching.next().is_none(), "ambiguous request id");
    scope(request, &services, unix_now())?;
    show(request);
    confirm(request)?;
    // Confirmation may take time. Re-read local policy and check both deadlines again.
    let current = source.load(&config.services)?.effective();
    ensure!(
        current == services,
        "node services changed; review the request again"
    );
    let certificate = sign(
        config,
        node,
        request,
        &current,
        &SecretIdentity::load(&key)?,
    )?;
    client
        .approve_invitation(&saved.credentials.token, &id, certificate)
        .await?;
    println!("Approved request {id}.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use palveni_connect_proto::cert::verify_certificate;

    fn request(now: u64) -> NodeInvitation {
        NodeInvitation {
            id: "fi_123".into(),
            device_key: SecretIdentity::from_secret_bytes(&[2; 32]).public(),
            device_name: "phone".into(),
            claimant: "member".into(),
            app: Some("primuse".into()),
            services: vec!["music".into()],
            expires_at: now + 300,
            access_until: Some(now + 3600),
        }
    }

    fn services() -> Vec<ServiceConfig> {
        ["music", "books"]
            .into_iter()
            .map(|id| ServiceConfig {
                id: id.into(),
                name: None,
                kind: "http".into(),
                target: "127.0.0.1:4533".into(),
            })
            .collect()
    }

    #[test]
    fn invalid_or_stale_scope_cannot_be_signed() {
        let offered = services();
        let mut invite = request(100);
        for ids in [
            vec![],
            vec!["*"],
            vec!["music", "music"],
            vec!["music", "removed"],
        ] {
            invite.services = ids.into_iter().map(String::from).collect();
            assert!(scope(&invite, &offered, 100).is_err());
        }
        let mut invite = request(100);
        assert!(scope(&invite, &offered, invite.expires_at).is_err());
        invite.access_until = Some(100);
        assert!(scope(&invite, &offered, 100).is_err());
        invite.access_until = None;
        assert!(scope(&invite, &offered, 100).is_ok());
        invite.claimant.clear();
        assert!(scope(&invite, &offered, 100).is_err());
    }

    #[test]
    fn only_a_current_lock_key_certifies_this_device_node_and_scope() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut config: NodeConfig =
            toml::from_str("data_dir = '.'\ncontrol_url = 'https://example.com'")?;
        config.data_dir = tmp.path().to_owned();
        let node = SecretIdentity::generate()?.public();
        let trusted = SecretIdentity::generate()?;
        let other = SecretIdentity::generate()?;
        let now = unix_now();
        let invite = request(now);
        let offered = services();
        assert!(sign(&config, node, &invite, &offered, &trusted).is_err());
        assert!(!config.lock_path().exists());
        let state = LockState {
            keys: vec![trusted.public()],
            generation: 1,
            ..LockState::default()
        };
        state.save(&config.lock_path())?;
        assert!(sign(&config, node, &invite, &offered, &other).is_err());
        let signed = sign(&config, node, &invite, &offered, &trusted)?;
        let cert = verify_certificate(&signed, &state.keys)?;
        cert.check(&invite.device_key, &node, now)?;
        assert_eq!(cert.nodes, [node]);
        assert_eq!(cert.services, ServiceScope::only(["music"]));
        assert_eq!(cert.expires_at, invite.access_until);
        config.lock.revoked_devices.push(invite.device_key);
        assert!(sign(&config, node, &invite, &offered, &trusted).is_err());
        assert_eq!(LockState::load(&config.lock_path())?, Some(state));
        Ok(())
    }
}
