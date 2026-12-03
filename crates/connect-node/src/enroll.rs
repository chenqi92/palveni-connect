//! Joining an account.
//!
//! Two ways, both proving possession of the node key to the control server:
//!
//! * **Code flow**, for a node with a screen or a log: the node shows a code
//!   such as `KX7M-4QPD`; its owner types it into an app where they are
//!   signed in. Like signing a NAS into a vendor account, the node never
//!   sees the owner's password.
//! * **Enrollment key**, for headless installs such as a container: the
//!   owner creates a one-time `pck_` key in an app and passes it to the node.

use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;
use palveni_connect_proto::api::{
    EnrollPoll, EnrollStart, EnrollStarted, EnrollStatus, EnrollWithKey, NodeCredentials,
};
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_proto::{SecretIdentity, write_private_file};
use serde::{Deserialize, Serialize};

use crate::control::ControlClient;

/// What the node keeps on disk after enrolling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedNode {
    pub control_url: String,
    pub credentials: NodeCredentials,
}

impl SavedNode {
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
