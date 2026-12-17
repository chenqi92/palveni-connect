//! Select a control entry without changing the account's canonical URL.
//! Callers supply an anonymous /v1/info probe over their own HTTPS client.

use crate::api::ServerInfo;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout};

pub const DEFAULT_CONTROL_URL: &str = "https://connect.palveni.com";
pub const DEFAULT_SERVER_KEY: &str =
    "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e";

const OFFICIAL_ENTRIES: [&str; 2] = [DEFAULT_CONTROL_URL, "https://signal.netok.cn"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const RECHECK: Duration = Duration::from_secs(600);
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// An explicit self-hosted deployment keeps its own trusted address list.
/// Never learn a URL for sending credentials from a relay or a probe response.
#[derive(Debug)]
pub struct Routes {
    addresses: Vec<String>,
    expected: Option<&'static str>,
    active: AtomicUsize,
    generation: AtomicUsize,
    checked: Mutex<Option<(usize, Instant)>>,
}

impl Routes {
    pub fn new(base: &str, alternates: &[String]) -> Self {
        let base = base.trim_end_matches('/');
        let official = base == DEFAULT_CONTROL_URL;
        let mut addresses = vec![base.to_owned()];
        if official {
            addresses.extend(OFFICIAL_ENTRIES[1..].iter().map(|url| url.to_string()));
        } else {
            for alternate in alternates {
                let url = alternate.trim_end_matches('/');
                if !addresses.iter().any(|s| s == url) {
                    addresses.push(url.to_owned());
                }
            }
        }
        Self {
            addresses,
            expected: official.then_some(DEFAULT_SERVER_KEY),
            active: AtomicUsize::new(0),
            generation: AtomicUsize::new(0),
            checked: Mutex::new(None),
        }
    }

    pub fn multiple(&self) -> bool {
        self.addresses.len() > 1
    }

    pub fn base(&self) -> &str {
        &self.addresses[0]
    }

    pub fn current(&self) -> &str {
        &self.addresses[self.active.load(Ordering::Acquire)]
    }

    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// The first request after a network change does the probing for all
    /// concurrent callers. Reject results from the previous network.
    pub async fn select<F, Fut>(&self, probe: F) -> Option<&str>
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Option<ServerInfo>> + Send + 'static,
    {
        let Some(expected) = self.expected else {
            return Some(self.current());
        };
        let mut checked = self.checked.lock().await;
        let generation = self.generation.load(Ordering::Acquire);
        if checked.is_some_and(|(last, at)| last == generation && at.elapsed() < RECHECK) {
            return Some(self.current());
        }
        let mut probes = tokio::task::JoinSet::new();
        for (index, address) in self.addresses.iter().enumerate() {
            let future = probe(address.clone());
            probes.spawn(async move { (index, timeout(PROBE_TIMEOUT, future).await) });
        }
        while let Some(result) = probes.join_next().await {
            if let Ok((index, Ok(Some(info)))) = result
                && info.server_key.to_string() == expected
            {
                if self.generation.load(Ordering::Acquire) != generation {
                    return None;
                }
                self.active.store(index, Ordering::Release);
                *checked = Some((generation, Instant::now()));
                return Some(&self.addresses[index]);
            }
        }
        None
    }

    /// Before trying another origin, validate it with no session or payload.
    pub async fn next<F, Fut>(&self, failed: &str, probe: F) -> Option<&str>
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Option<ServerInfo>>,
    {
        let index = self.addresses.iter().position(|url| url == failed)?;
        let next = (index + 1) % self.addresses.len();
        let url = &self.addresses[next];
        if let Some(expected) = self.expected {
            let mut checked = self.checked.lock().await;
            let generation = self.generation.load(Ordering::Acquire);
            if self.current() != failed
                && checked.is_some_and(|(last, at)| last == generation && at.elapsed() < RECHECK)
            {
                return Some(self.current());
            }
            *checked = None;
            let info = timeout(PROBE_TIMEOUT, probe(url.clone())).await.ok()??;
            if info.server_key.to_string() != expected
                || self.generation.load(Ordering::Acquire) != generation
            {
                return None;
            }
            *checked = Some((generation, Instant::now()));
            self.active.store(next, Ordering::Release);
        }
        Some(url)
    }

    pub fn answered(&self, url: &str) {
        if self.expected.is_none()
            && let Some(i) = self.addresses.iter().position(|s| s == url)
        {
            self.active.store(i, Ordering::Release);
        }
    }

    pub fn attempts(&self) -> usize {
        self.addresses.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SecretIdentity;
    use crate::api::RegistrationMode;
    fn info(valid: bool) -> ServerInfo {
        ServerInfo {
            server_key: if valid {
                DEFAULT_SERVER_KEY.parse().expect("valid public key")
            } else {
                SecretIdentity::from_secret_bytes(&[42; 32]).public()
            },
            version: "test".into(),
            registration: RegistrationMode::Closed,
            relays: Default::default(),
            invites: false,
        }
    }

    #[tokio::test]
    async fn pinned_selection_is_shared_and_invalidated_by_network_change() {
        let routes = Routes::new(DEFAULT_CONTROL_URL, &["https://untrusted.example".into()]);
        let calls = AtomicUsize::new(0);
        let probe = |url: String| {
            calls.fetch_add(1, Ordering::Relaxed);
            async move {
                if url == DEFAULT_CONTROL_URL {
                    std::future::pending::<()>().await;
                }
                Some(info(true))
            }
        };
        let (a, b) = tokio::join!(routes.select(probe), routes.select(probe));
        assert_eq!(a, Some(OFFICIAL_ENTRIES[1]));
        assert_eq!(a, b);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert_eq!(routes.base(), DEFAULT_CONTROL_URL);
        routes.invalidate();
        assert_eq!(
            routes
                .select(|url| async move { Some(info(url == DEFAULT_CONTROL_URL)) })
                .await,
            Some(DEFAULT_CONTROL_URL)
        );
        assert_eq!(
            routes
                .next(DEFAULT_CONTROL_URL, |_| async { Some(info(false)) })
                .await,
            None
        );
        assert_eq!(routes.select(|_| async { Some(info(false)) }).await, None);
    }

    #[tokio::test]
    async fn a_late_probe_cannot_restore_a_route_after_a_network_change() {
        let routes = Routes::new(DEFAULT_CONTROL_URL, &[]);
        let (late, ()) = tokio::join!(
            biased;
            routes.select(|_| async { Some(info(true)) }),
            async { routes.invalidate(); },
        );
        assert!(late.is_none());
    }

    #[tokio::test]
    async fn custom_servers_do_not_contact_official_entries() {
        for custom in [
            "https://connect.palveni.com.evil",
            "https://connect.palveni.com/tenant",
            "https://example.org",
        ] {
            let routes = Routes::new(custom, &[]);
            assert!(!routes.multiple());
            assert_eq!(routes.select(|_| async { None }).await, Some(custom));
        }
    }
}
