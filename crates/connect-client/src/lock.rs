//! The node lock, from the owner's devices.
//!
//! A lock key is an Ed25519 key that the owner keeps on their own devices
//! (for example in a keychain that syncs between them) and never gives to
//! the control server. A node locked with it admits only devices holding a
//! certificate signed by it, so whoever runs or takes over the control
//! server can withhold access but not grant it.
//!
//! 1. [`generate_lock_key`] once per owner.
//! 2. [`certify_device`] for each of the owner's devices (and for people the
//!    owner shares a node with: certify their device key); devices present
//!    the certificates with [`crate::Connector::set_certificates`].
//! 3. Lock a node: either list the public key at enrollment
//!    (`PALVENI_NODE_LOCK_KEYS` next to `PALVENI_NODE_ENROLL_KEY`), or, for a
//!    node that enrolled with the code it showed, [`crate::Connector::lock_node`]
//!    within 30 minutes of enrolling.
//! 4. Later changes: [`crate::Connector::change_node_lock`], signed by a
//!    current lock key.

use palveni_connect_proto::cert::{CERTIFICATE_VERSION, DeviceCertificate};
use palveni_connect_proto::lock::{LockChange, normalize_keys};
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope};

pub use palveni_connect_proto::lock::{FIRST_LOCK_WINDOW_SECS, MAX_LOCK_KEYS, fingerprint};

use crate::error::ClientError;

/// A node's lock, as the node reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeLock {
    /// Lock keys the node trusts; empty while it is not locked.
    pub keys: Vec<EndpointKey>,
    /// Goes up with every change.
    pub generation: u64,
    /// While unlocked and still taking its first lock from the owner's
    /// device: until when (the node's clock, Unix seconds).
    pub first_lock_until: Option<u64>,
}

impl NodeLock {
    pub fn is_locked(&self) -> bool {
        !self.keys.is_empty()
    }
}

/// A new lock key. Keep its secret on the owner's devices only.
pub fn generate_lock_key() -> Result<SecretIdentity, ClientError> {
    SecretIdentity::generate().map_err(|error| ClientError::Invalid(error.to_string()))
}

/// Signs a certificate that lets `device` (a device public key: one of the
/// owner's, or of someone the owner shares with) open `services` on nodes
/// locked with `lock_key`; `nodes` limits it to those nodes (empty: every
/// node trusting the key). `expires_at` in Unix seconds; `None` never
/// expires (revoke a device on the node with `revoked_devices`).
pub fn certify_device(
    lock_key: &SecretIdentity,
    device: EndpointKey,
    label: &str,
    services: ServiceScope,
    nodes: Vec<EndpointKey>,
    issued_at: u64,
    expires_at: Option<u64>,
) -> Result<String, ClientError> {
    if !services.is_well_formed() {
        return Err(ClientError::Invalid(
            "services must be [\"*\"] or a list of service ids".into(),
        ));
    }
    DeviceCertificate {
        v: CERTIFICATE_VERSION,
        signer: lock_key.public(),
        device,
        label: label.chars().take(128).collect(),
        services,
        nodes: normalize_keys(nodes),
        issued_at,
        expires_at,
    }
    .sign(lock_key)
    .map_err(|error| ClientError::Invalid(error.to_string()))
}

/// Signs a change of a node's lock to `keys`, with a current lock key, for
/// the generation the node reported.
pub fn sign_lock_change(
    lock_key: &SecretIdentity,
    node: EndpointKey,
    generation: u64,
    keys: Vec<EndpointKey>,
    now: u64,
) -> Result<String, ClientError> {
    LockChange::new(node, lock_key.public(), generation, keys, now)
        .sign(lock_key)
        .map_err(|error| ClientError::Invalid(error.to_string()))
}
