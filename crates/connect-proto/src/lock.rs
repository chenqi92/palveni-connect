//! Managing a node lock from the owner's devices.
//!
//! A node with the lock on admits only devices certified by one of its lock
//! keys ([`crate::cert`]). The lock keys get onto a node in one of three ways,
//! none of which lets the control server choose them:
//!
//! * **At enrollment**: the node's configuration or environment
//!   (`PALVENI_NODE_LOCK_KEYS`) lists them, so it is locked from its first
//!   start.
//! * **First lock over the tunnel** (trust on first use): a node that
//!   enrolled with the code it showed accepts one lock from its owner's
//!   device within [`FIRST_LOCK_WINDOW_SECS`] of enrolling, while it has no
//!   lock yet.
//! * **On the node itself**: `palveni-node lock set` or `lock reset`.
//!
//! After that, the lock changes only through a [`LockChange`] signed by one
//! of the current lock keys, or locally on the node.
//!
//! Token format: `pcl1.<base64url(payload JSON)>.<base64url(signature)>`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::grant::CLOCK_SKEW_SECS;
use crate::identity::{EndpointKey, IdentityError, SecretIdentity};

pub const LOCK_CHANGE_VERSION: u32 = 1;
const TOKEN_PREFIX: &str = "pcl1";
const SIGNING_CONTEXT: &[u8] = b"palveni-connect lock change v1\0";
const MAX_TOKEN_LEN: usize = 4 * 1024;
/// The most lock keys a node trusts at once.
pub const MAX_LOCK_KEYS: usize = 16;
/// How long after enrolling with a code an unlocked node accepts its first
/// lock from its owner's device.
pub const FIRST_LOCK_WINDOW_SECS: u64 = 30 * 60;
/// Signed changes are valid for at most this long.
pub const MAX_CHANGE_LIFETIME_SECS: u64 = 24 * 3600;
/// What [`LockChange::new`] uses.
pub const DEFAULT_CHANGE_LIFETIME_SECS: u64 = 15 * 60;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LockError {
    #[error("the lock change is malformed")]
    Malformed,
    #[error("the lock change signature does not verify")]
    BadSignature,
    #[error("the lock change is not signed by a current lock key of this node")]
    UntrustedSigner,
    #[error("lock change version {0} is not supported")]
    UnsupportedVersion(u32),
    #[error("the lock change is for another node")]
    WrongNode,
    #[error("the lock changed since this request was signed; read it again and sign anew")]
    Stale,
    #[error("the lock change is not valid yet")]
    NotYetValid,
    #[error("the lock change has expired")]
    Expired,
    #[error("a lock needs between 1 and {MAX_LOCK_KEYS} keys")]
    KeyCount,
    #[error("cannot encode the lock change: {0}")]
    Encode(String),
}

/// "Node N, whose lock is at generation G, now trusts these keys", signed
/// by one of the node's current lock keys. Rotating, adding and removing
/// keys are all a new key set. Unlocking is not: it takes local access to
/// the node (`palveni-node lock reset`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockChange {
    pub v: u32,
    /// The node it is for.
    pub node: EndpointKey,
    /// The current lock key that signed.
    pub signer: EndpointKey,
    /// The node's lock generation when signed; any change in between makes
    /// it stale, so a request cannot be replayed.
    pub generation: u64,
    /// The keys the node trusts afterwards.
    pub keys: Vec<EndpointKey>,
    pub issued_at: u64,
    pub expires_at: u64,
}

fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(SIGNING_CONTEXT.len() + payload.len());
    input.extend_from_slice(SIGNING_CONTEXT);
    input.extend_from_slice(payload);
    input
}

/// Sorted, without duplicates.
pub fn normalize_keys(keys: impl IntoIterator<Item = EndpointKey>) -> Vec<EndpointKey> {
    let mut keys: Vec<EndpointKey> = keys.into_iter().collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Checks the size of a key set (after [`normalize_keys`]).
pub fn check_key_count(keys: &[EndpointKey]) -> Result<(), LockError> {
    if (1..=MAX_LOCK_KEYS).contains(&keys.len()) {
        Ok(())
    } else {
        Err(LockError::KeyCount)
    }
}

/// Lock keys written as hex, separated by commas, spaces or new lines (as
/// in `PALVENI_NODE_LOCK_KEYS`).
pub fn parse_keys(text: &str) -> Result<Vec<EndpointKey>, IdentityError> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
        .map(normalize_keys)
}

/// A short, readable form of a lock key for showing to people:
/// `7aa9-5f00-ab30-7937` (the first 8 bytes of the key, in hex).
pub fn fingerprint(key: &EndpointKey) -> String {
    let hex = key.to_string();
    let groups: Vec<&str> = (0..4)
        .filter_map(|group| hex.get(group * 4..group * 4 + 4))
        .collect();
    groups.join("-")
}

impl LockChange {
    /// A change to `keys` for `node` at `generation`, valid for
    /// [`DEFAULT_CHANGE_LIFETIME_SECS`] from `now`, to be signed by `signer`.
    pub fn new(
        node: EndpointKey,
        signer: EndpointKey,
        generation: u64,
        keys: Vec<EndpointKey>,
        now: u64,
    ) -> Self {
        Self {
            v: LOCK_CHANGE_VERSION,
            node,
            signer,
            generation,
            keys: normalize_keys(keys),
            issued_at: now,
            expires_at: now + DEFAULT_CHANGE_LIFETIME_SECS,
        }
    }

    /// Signs with a lock key; `signer` must be that key's public half.
    pub fn sign(&self, lock_key: &SecretIdentity) -> Result<String, LockError> {
        if self.signer != lock_key.public() {
            return Err(LockError::Encode(
                "the signer field must name the signing key".into(),
            ));
        }
        check_key_count(&self.keys)?;
        let payload = serde_json::to_vec(self).map_err(|e| LockError::Encode(e.to_string()))?;
        let signature = lock_key.sign(&signing_input(&payload));
        Ok(format!(
            "{TOKEN_PREFIX}.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    /// Checks the change against this node, its current generation and the
    /// node's own clock (Unix seconds).
    pub fn check(&self, node: &EndpointKey, generation: u64, now: u64) -> Result<(), LockError> {
        if self.node != *node {
            return Err(LockError::WrongNode);
        }
        if self.generation != generation {
            return Err(LockError::Stale);
        }
        if self.expires_at <= self.issued_at
            || self.expires_at - self.issued_at > MAX_CHANGE_LIFETIME_SECS
        {
            return Err(LockError::Malformed);
        }
        if self.issued_at > now.saturating_add(CLOCK_SKEW_SECS) {
            return Err(LockError::NotYetValid);
        }
        if now >= self.expires_at.saturating_add(CLOCK_SKEW_SECS) {
            return Err(LockError::Expired);
        }
        check_key_count(&self.keys)
    }
}

/// Verifies the signature against the node's current lock keys.
pub fn verify_lock_change(token: &str, trusted: &[EndpointKey]) -> Result<LockChange, LockError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(LockError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(TOKEN_PREFIX), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(LockError::Malformed);
    };
    let payload = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| LockError::Malformed)?;
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| LockError::Malformed)?;
    let change: LockChange = serde_json::from_slice(&payload).map_err(|_| LockError::Malformed)?;
    if !trusted.contains(&change.signer) {
        return Err(LockError::UntrustedSigner);
    }
    change
        .signer
        .verify(&signing_input(&payload), &signature)
        .map_err(|_| LockError::BadSignature)?;
    if change.v != LOCK_CHANGE_VERSION {
        return Err(LockError::UnsupportedVersion(change.v));
    }
    if change.keys != normalize_keys(change.keys.clone()) {
        return Err(LockError::Malformed);
    }
    Ok(change)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> SecretIdentity {
        SecretIdentity::from_secret_bytes(&[seed; 32])
    }

    #[test]
    fn changes_bind_signer_node_generation_and_time() {
        let (lock, other, node) = (key(1), key(2), key(3).public());
        let change = LockChange::new(node, lock.public(), 4, vec![other.public()], 1_000);
        let token = change.sign(&lock).unwrap();
        let verified = verify_lock_change(&token, &[lock.public()]).unwrap();
        assert_eq!(verified, change);
        verified.check(&node, 4, 1_100).unwrap();
        assert_eq!(verified.check(&node, 5, 1_100), Err(LockError::Stale));
        assert_eq!(
            verified.check(&key(9).public(), 4, 1_100),
            Err(LockError::WrongNode)
        );
        assert_eq!(
            verified.check(
                &node,
                4,
                1_000 + DEFAULT_CHANGE_LIFETIME_SECS + CLOCK_SKEW_SECS
            ),
            Err(LockError::Expired)
        );
        assert_eq!(
            verified.check(&node, 4, 1_000 - CLOCK_SKEW_SECS - 1),
            Err(LockError::NotYetValid)
        );
        // Only current lock keys may sign.
        assert_eq!(
            verify_lock_change(&token, &[other.public()]),
            Err(LockError::UntrustedSigner)
        );
        // Claiming a trusted signer without its key fails.
        let mut forged = change.clone();
        forged.keys = vec![key(8).public()];
        assert!(forged.sign(&other).is_err());
        let payload = serde_json::to_vec(&forged).unwrap();
        let signature = other.sign(&signing_input(&payload));
        let forged = format!(
            "pcl1.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature)
        );
        assert_eq!(
            verify_lock_change(&forged, &[lock.public()]),
            Err(LockError::BadSignature)
        );
        // Unlocking is not a signed change.
        let empty = LockChange::new(node, lock.public(), 4, Vec::new(), 1_000);
        assert_eq!(empty.sign(&lock), Err(LockError::KeyCount));
        assert_eq!(
            verify_lock_change("pcl1.x", &[lock.public()]),
            Err(LockError::Malformed)
        );
    }

    #[test]
    fn key_lists_and_fingerprints() {
        let (a, b) = (key(1).public(), key(2).public());
        let text = format!(" {b},{a}\n{a} ");
        let mut expected = vec![a, b];
        expected.sort();
        assert_eq!(parse_keys(&text).unwrap(), expected);
        assert!(parse_keys("").unwrap().is_empty());
        assert!(parse_keys("not-a-key").is_err());
        let print = fingerprint(&a);
        assert_eq!(print.len(), 19);
        assert!(a.to_string().starts_with(&print.replace('-', "")));
    }
}
