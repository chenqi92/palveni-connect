//! The node lock's state, kept in the data directory (`lock.json`).
//!
//! The lock keys come from, in this order of authority:
//!
//! 1. **Local access**: `[lock] keys` in node.toml, and `palveni-node lock
//!    set` / `lock reset`. Editing node.toml replaces the keys at the next
//!    start (the file remembers which list it took last, so an unchanged
//!    node.toml does not undo changes made since).
//! 2. **The enrollment configuration**: `PALVENI_NODE_LOCK_KEYS`, read when
//!    no lock state exists yet (the node's first start), so a node set up
//!    with it is locked from birth.
//! 3. **The owner's app**: one first lock over a tunnel, within
//!    [`FIRST_LOCK_WINDOW_SECS`] of enrolling with a code, then changes
//!    signed by a current lock key.
//!
//! The control server takes no part in any of these.

use std::path::Path;

use anyhow::Context as _;
use palveni_connect_proto::lock::{
    FIRST_LOCK_WINDOW_SECS, LockChange, MAX_LOCK_KEYS, normalize_keys,
};
use palveni_connect_proto::{EndpointKey, write_private_file};
use serde::{Deserialize, Serialize};

/// What `lock.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockState {
    /// Lock keys that certify devices; empty means unlocked.
    pub keys: Vec<EndpointKey>,
    /// Goes up with every change; a signed change must name the current one.
    pub generation: u64,
    /// While unlocked: until when the owner's app may set the first lock
    /// over a tunnel (Unix seconds, this machine's clock).
    #[serde(default)]
    pub first_lock_until: Option<u64>,
    /// `[lock] keys` of node.toml when they were last taken over.
    #[serde(default)]
    pub config_keys: Vec<EndpointKey>,
}

/// What [`LockState::reconcile`] did, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reconciled {
    /// The stored state stands.
    Unchanged,
    /// No state was stored: a new one from node.toml and the environment.
    Created,
    /// node.toml lists other keys than last time: they replace the lock.
    ConfigChanged,
}

impl LockState {
    pub fn is_locked(&self) -> bool {
        !self.keys.is_empty()
    }

    /// The first-lock window, if it is still open at `now`.
    pub fn first_lock_open(&self, now: u64) -> Option<u64> {
        self.first_lock_until
            .filter(|until| !self.is_locked() && now < *until)
    }

    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
                format!("{} is not a node lock file", path.display())
            })?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_private_file(path, &serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    /// The state to run with, from what is stored (if anything), node.toml's
    /// `[lock] keys`, the keys of the enrollment configuration (used only
    /// when nothing is stored) and the first-lock window of a node that just
    /// enrolled with a code (likewise).
    pub fn reconcile(
        stored: Option<Self>,
        config_keys: &[EndpointKey],
        enroll_keys: &[EndpointKey],
        first_lock_until: Option<u64>,
    ) -> anyhow::Result<(Self, Reconciled)> {
        let config_keys = normalize_keys(config_keys.iter().copied());
        if config_keys.len() > MAX_LOCK_KEYS {
            anyhow::bail!("[lock] keys lists more than {MAX_LOCK_KEYS} keys");
        }
        match stored {
            None => {
                let keys = normalize_keys(config_keys.iter().chain(enroll_keys).copied());
                if keys.len() > MAX_LOCK_KEYS {
                    anyhow::bail!("more than {MAX_LOCK_KEYS} lock keys");
                }
                let locked = !keys.is_empty();
                Ok((
                    Self {
                        generation: u64::from(locked),
                        first_lock_until: first_lock_until.filter(|_| !locked),
                        keys,
                        config_keys,
                    },
                    Reconciled::Created,
                ))
            }
            Some(stored) if stored.config_keys != config_keys => {
                let mut state = stored;
                state.keys.clone_from(&config_keys);
                state.config_keys = config_keys;
                state.generation += 1;
                state.first_lock_until = None;
                Ok((state, Reconciled::ConfigChanged))
            }
            Some(stored) => Ok((stored, Reconciled::Unchanged)),
        }
    }

    /// The first lock, set by the owner's app.
    pub fn first_lock(&mut self, keys: Vec<EndpointKey>) {
        self.keys = normalize_keys(keys);
        self.generation += 1;
        self.first_lock_until = None;
    }

    /// A change signed by a current lock key (checked by the caller).
    pub fn apply(&mut self, change: &LockChange) {
        self.keys = normalize_keys(change.keys.iter().copied());
        self.generation += 1;
        self.first_lock_until = None;
    }

    /// `palveni-node lock set`: keys chosen on the node itself.
    pub fn set_locally(&mut self, keys: Vec<EndpointKey>) {
        self.keys = normalize_keys(keys);
        self.generation += 1;
        self.first_lock_until = None;
    }

    /// `palveni-node lock reset`: unlocks, and lets the owner's app set a
    /// new first lock within the next [`FIRST_LOCK_WINDOW_SECS`].
    pub fn reset(&mut self, now: u64) {
        self.keys.clear();
        self.generation += 1;
        self.first_lock_until = Some(now + FIRST_LOCK_WINDOW_SECS);
    }
}

#[cfg(test)]
mod tests {
    use palveni_connect_proto::SecretIdentity;

    use super::*;

    fn key(seed: u8) -> EndpointKey {
        SecretIdentity::from_secret_bytes(&[seed; 32]).public()
    }

    #[test]
    fn the_first_start_takes_config_and_enrollment_keys() {
        let (state, how) = LockState::reconcile(None, &[key(1)], &[key(2)], Some(99)).unwrap();
        assert_eq!(how, Reconciled::Created);
        assert_eq!(state.keys, normalize_keys([key(1), key(2)]));
        assert_eq!(state.config_keys, [key(1)]);
        assert_eq!(state.generation, 1);
        // Locked from birth: no first lock over the tunnel.
        assert_eq!(state.first_lock_until, None);

        let (open, _) = LockState::reconcile(None, &[], &[], Some(1_000)).unwrap();
        assert!(!open.is_locked());
        assert_eq!(open.first_lock_open(999), Some(1_000));
        assert_eq!(open.first_lock_open(1_000), None);
    }

    #[test]
    fn stored_state_wins_until_node_toml_changes() {
        let (mut state, _) = LockState::reconcile(None, &[key(1)], &[], None).unwrap();
        // The owner rotated the key from the app.
        state.apply(&LockChange::new(key(9), key(1), 1, vec![key(3)], 0));
        assert_eq!((state.keys.clone(), state.generation), (vec![key(3)], 2));
        // Same node.toml, environment variable still set: nothing changes.
        let (kept, how) =
            LockState::reconcile(Some(state.clone()), &[key(1)], &[key(7)], Some(5)).unwrap();
        assert_eq!(how, Reconciled::Unchanged);
        assert_eq!(kept, state);
        // Someone with access to the node edits node.toml: local access wins.
        let (edited, how) =
            LockState::reconcile(Some(state.clone()), &[key(4)], &[], None).unwrap();
        assert_eq!(how, Reconciled::ConfigChanged);
        assert_eq!((edited.keys.clone(), edited.generation), (vec![key(4)], 3));
        // Removing [lock] from node.toml unlocks, without a first-lock window.
        let (removed, _) = LockState::reconcile(Some(edited), &[], &[], None).unwrap();
        assert!(!removed.is_locked());
        assert_eq!(removed.first_lock_open(0), None);
    }

    #[test]
    fn reset_reopens_the_first_lock_window() {
        let (mut state, _) = LockState::reconcile(None, &[], &[key(1)], None).unwrap();
        state.reset(1_000);
        assert!(!state.is_locked());
        assert_eq!(
            state.first_lock_open(1_001),
            Some(1_000 + FIRST_LOCK_WINDOW_SECS)
        );
        state.first_lock(vec![key(2), key(2)]);
        assert_eq!(state.keys, [key(2)]);
        assert_eq!(state.first_lock_open(1_001), None);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock.json");
        state.save(&path).unwrap();
        assert_eq!(LockState::load(&path).unwrap(), Some(state));
        assert_eq!(
            LockState::load(&dir.path().join("none.json")).unwrap(),
            None
        );
    }
}
