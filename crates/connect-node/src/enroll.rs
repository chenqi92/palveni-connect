//! Joining an account.
//!
//! Two ways, both proving possession of the node key to the control server:
//!
//! * **Code flow**, for a node with a screen or a log: the node shows a code
//!   such as `KX7M-4QPD-9WTH-C3NB`; its owner types it into an app where
//!   they are signed in. Like signing a NAS into a vendor account, the node
//!   never sees the owner's password. On the node's own network the first 8
//!   symbols are enough; elsewhere the control server wants all 16.
//! * **Enrollment key**, for headless installs such as a container: the
//!   owner creates a one-time `pck_` key in an app and passes it to the node.

use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;
use palveni_connect_proto::api::{
    EnrollPoll, EnrollStart, EnrollStarted, EnrollStatus, EnrollWithKey, NodeCredentials,
};
use palveni_connect_proto::lock::FIRST_LOCK_WINDOW_SECS;
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_proto::{SecretIdentity, write_private_file};
use serde::{Deserialize, Serialize};

use crate::config::NodeConfig;
use crate::control::ControlClient;

/// How a node joined its owner's account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrollMethod {
    /// The owner typed the code the node showed into a signed-in app.
    Code,
    /// A one-time key created in an app (headless installs).
    Key,
}

/// What the node keeps on disk after enrolling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedNode {
    pub control_url: String,
    pub credentials: NodeCredentials,
    /// When and how it enrolled; files from older versions lack both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrolled_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrolled_with: Option<EnrollMethod>,
}

impl SavedNode {
    /// Only send this enrollment's credentials to the configured control server.
    pub fn check_config(&self, config: &NodeConfig) -> anyhow::Result<()> {
        if let Some(expected) = config.server_key
            && self.credentials.server_key != expected
        {
            anyhow::bail!(
                "this node pinned the signing key {} at enrollment, but node.toml names {expected}",
                self.credentials.server_key
            );
        }
        if self.control_url.trim_end_matches('/') != config.control_url.trim_end_matches('/') {
            anyhow::bail!("the configured control URL differs from this node's enrollment");
        }
        Ok(())
    }

    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
                format!("{} is not a node credentials file", path.display())
            })?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_private_file(path, &serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    /// Until when the owner's app may set this node's first lock over a
    /// tunnel: [`FIRST_LOCK_WINDOW_SECS`] after enrolling with a code. Nodes
    /// enrolled with a key take their lock keys from the enrollment
    /// configuration instead.
    pub fn first_lock_until(&self) -> Option<u64> {
        match (self.enrolled_with, self.enrolled_at) {
            (Some(EnrollMethod::Code), Some(at)) => Some(at + FIRST_LOCK_WINDOW_SECS),
            _ => None,
        }
    }
}

/// Joins an account (with `key`, or else by showing a code through
/// `show`), checks the pinned server key and saves the credentials.
pub async fn join(
    config: &NodeConfig,
    identity: &SecretIdentity,
    key: Option<&str>,
    show: impl FnOnce(&EnrollStarted),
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
    let (credentials, method) = match key {
        Some(key) => (
            with_key(&control, identity, &name, key).await?,
            EnrollMethod::Key,
        ),
        None => (
            with_code(&control, identity, &name, show).await?,
            EnrollMethod::Code,
        ),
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
        enrolled_at: Some(crate::unix_now_secs()),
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

fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Runs the code flow. `show` is called once with the code to display.
pub async fn with_code(
    control: &ControlClient,
    identity: &SecretIdentity,
    name: &str,
    show: impl FnOnce(&EnrollStarted),
) -> anyhow::Result<NodeCredentials> {
    let challenge = control.enroll_challenge().await?;
    let started = control
        .enroll_start(&EnrollStart {
            endpoint_id: identity.public(),
            name: name.to_owned(),
            platform: Some(platform()),
            signature: sign_proof(identity, ProofPurpose::EnrollNode, &challenge.challenge),
            challenge: challenge.challenge,
        })
        .await?;
    show(&started);
    let poll = EnrollPoll {
        enroll_id: started.enroll_id.clone(),
        poll_secret: started.poll_secret.clone(),
    };
    let interval = Duration::from_secs(started.interval_secs.clamp(1, 30));
    loop {
        tokio::time::sleep(interval).await;
        let result = control.enroll_poll(&poll).await?;
        match result.status {
            EnrollStatus::Pending => {}
            EnrollStatus::Approved => {
                return result
                    .credentials
                    .context("the control server approved the code but sent no credentials");
            }
            EnrollStatus::Expired => anyhow::bail!("the code expired before it was approved"),
        }
    }
}

/// Enrolls with a one-time key created by the owner.
pub async fn with_key(
    control: &ControlClient,
    identity: &SecretIdentity,
    name: &str,
    key: &str,
) -> anyhow::Result<NodeCredentials> {
    let challenge = control.enroll_challenge().await?;
    Ok(control
        .enroll_with_key(&EnrollWithKey {
            enroll_key: key.trim().to_owned(),
            endpoint_id: identity.public(),
            name: name.to_owned(),
            platform: Some(platform()),
            signature: sign_proof(identity, ProofPurpose::EnrollNode, &challenge.challenge),
            challenge: challenge.challenge,
        })
        .await?)
}
