//! Password hashing and attempt limiting.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};

use crate::error::{Error, Result};

/// Hashing runs on at most this many threads at once (bounded again by the
/// machine's parallelism). Each Argon2id run takes about 19 MiB and a CPU
/// core, so an unbounded number of concurrent logins could exhaust memory
/// and starve the database, which shares the blocking thread pool.
const MAX_HASHING: usize = 8;
const HASH_WAIT: Duration = Duration::from_secs(3);

fn hash_slots() -> &'static Semaphore {
    static SLOTS: OnceLock<Semaphore> = OnceLock::new();
    SLOTS.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        Semaphore::new(cores.clamp(2, MAX_HASHING))
    })
}

/// Runs a password hash computation when a slot is free, or answers
/// "too many attempts" when the server is already busy hashing.
async fn with_slot<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _permit = tokio::time::timeout(HASH_WAIT, hash_slots().acquire())
        .await
        .map_err(|_| Error::RateLimited)?
        .map_err(Error::internal)?;
    tokio::task::spawn_blocking(work)
        .await
        .map_err(Error::internal)
}

/// Argon2id with default parameters, off the async runtime.
pub async fn hash_password(password: String) -> Result<String> {
    with_slot(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash: PasswordHash| hash.to_string())
            .map_err(Error::internal)
    })
    .await?
}

/// Verifies against `stored`, or against a throwaway hash when the account
/// does not exist, so both cases take the same time.
pub async fn verify_password(password: String, stored: Option<String>) -> Result<bool> {
    let known = stored.is_some();
    let stored = match stored {
        Some(stored) => stored,
        None => dummy_hash().await?,
    };
    let matches = with_slot(move || {
        PasswordHash::new(&stored).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await?;
    Ok(known && matches)
}

async fn dummy_hash() -> Result<String> {
    static DUMMY: OnceLock<String> = OnceLock::new();
    if let Some(hash) = DUMMY.get() {
        return Ok(hash.clone());
    }
    let hash = hash_password("palveni-connect-dummy-password".to_owned()).await?;
    Ok(DUMMY.get_or_init(|| hash).clone())
}

/// Most keys a limiter remembers; beyond that the oldest windows are dropped.
const MAX_KEYS: usize = 50_000;

/// Counts attempts per key (a username, a client address, an account id)
/// and refuses further attempts for the rest of the window once the limit
/// is reached.
///
/// An attempt is counted when it starts, not when it fails, so concurrent
/// requests cannot all slip past the check before the first one fails.
#[derive(Debug)]
pub struct AttemptLimiter {
    limit: u32,
    window: Duration,
    attempts: Mutex<HashMap<String, (u32, Instant)>>,
}

fn limiter_key(key: &str) -> String {
    key.chars().take(128).collect::<String>().to_lowercase()
}

impl AttemptLimiter {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one attempt for `key`, or refuses it.
    pub fn attempt(&self, key: &str) -> Result<()> {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if attempts.len() >= MAX_KEYS {
            attempts.retain(|_, (_, since)| now.duration_since(*since) < self.window);
            if attempts.len() >= MAX_KEYS {
                let mut oldest: Vec<(Instant, String)> = attempts
                    .iter()
                    .map(|(key, (_, since))| (*since, key.clone()))
                    .collect();
                oldest.sort();
                for (_, key) in oldest.into_iter().take(MAX_KEYS / 10) {
                    attempts.remove(&key);
                }
            }
        }
        let entry = attempts.entry(limiter_key(key)).or_insert((0, now));
        if now.duration_since(entry.1) >= self.window {
            *entry = (0, now);
        }
        if entry.0 >= self.limit {
            return Err(Error::RateLimited);
        }
        entry.0 += 1;
        Ok(())
    }

    /// Whether `key` is refused for the rest of its window, without
    /// counting an attempt (for limits that count failures only).
    pub fn blocked(&self, key: &str) -> bool {
        let attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        attempts
            .get(&limiter_key(key))
            .is_some_and(|(count, since)| *count >= self.limit && since.elapsed() < self.window)
    }

    /// Takes back one attempt (one that succeeded and should not count).
    pub fn refund(&self, key: &str) {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = attempts.get_mut(&limiter_key(key)) {
            entry.0 = entry.0.saturating_sub(1);
        }
    }

    /// Forgets every attempt of `key`.
    pub fn reset(&self, key: &str) {
        self.attempts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&limiter_key(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_verify_and_unknown_accounts_never_match() {
        let hash = hash_password("correct horse".into()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(
            verify_password("correct horse".into(), Some(hash.clone()))
                .await
                .unwrap()
        );
        assert!(!verify_password("wrong".into(), Some(hash)).await.unwrap());
        assert!(!verify_password("correct horse".into(), None).await.unwrap());
    }

    #[test]
    fn limiter() {
        let limiter = AttemptLimiter::new(2, Duration::from_secs(60));
        limiter.attempt("Alice").unwrap();
        limiter.attempt("alice").unwrap();
        assert!(matches!(limiter.attempt("ALICE"), Err(Error::RateLimited)));
        limiter.attempt("bob").unwrap();
        limiter.refund("bob");
        limiter.attempt("bob").unwrap();
        limiter.attempt("bob").unwrap();
        assert!(limiter.attempt("bob").is_err());
        limiter.reset("alice");
        limiter.attempt("alice").unwrap();
        // Looking does not count.
        assert!(!limiter.blocked("carol"));
        limiter.attempt("carol").unwrap();
        assert!(!limiter.blocked("carol"));
        limiter.attempt("carol").unwrap();
        assert!(limiter.blocked("carol") && limiter.blocked("CAROL"));
    }
}
