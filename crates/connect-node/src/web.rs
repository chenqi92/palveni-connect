//! The node's web page: where it listens, who gets in.
//!
//! Three ways in, each with its own check (see the README's security notes):
//!
//! * **This machine's control socket** (`run/node.sock`): whoever can open it
//!   can read the node key anyway; `paln` and the command line use it.
//! * **A NAS system's gateway** (fnOS): the system checks its own sign-in
//!   first and passes who it is in `X-Trim-*` headers; only administrators
//!   get in. The socket answers its owner and root only.
//! * **TCP**, off unless `[web] enabled` (NAS packages) or opened for a while
//!   (`palveni-node web open 1h`): only on loopback or home-network
//!   addresses, connections from anywhere else are dropped before a byte is
//!   read; then a one-time setup code, a password and a session.
//!
//! The page never answers through a tunnel: tunnels reach configured
//! service targets only, and a target at the page's own port on this
//! machine is refused (`Node::guard_ports`).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::write_private_file;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::netinfo::is_local_network;

/// The longest the page stays open at a time when opened by command.
pub const MAX_OPEN_SECS: u64 = 4 * 3600;
/// How long a setup code stays valid.
pub const SETUP_CODE_SECS: u64 = 24 * 3600;
/// Shortest password.
pub const MIN_PASSWORD_CHARS: usize = 10;
pub const DEFAULT_PORT: u16 = 7272;
/// Sessions end after this long unused…
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
/// …and after this long in any case; "keep me signed in" stretches the
/// second to a week and drops the first.
pub const SESSION_MAX: Duration = Duration::from_secs(12 * 3600);
pub const REMEMBERED_MAX: Duration = Duration::from_secs(7 * 24 * 3600);
/// Sign-in and setup attempts: per source and in all.
pub const ATTEMPTS_PER_SOURCE: u32 = 5;
pub const ATTEMPTS_IN_ALL: u32 = 20;
pub const ATTEMPT_WINDOW: Duration = Duration::from_secs(15 * 60);

const STATE_FILE: &str = "web.json";
const AUTH_FILE: &str = "web-auth.json";

/// Where the page listens: one address, or every home-network address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listen {
    Addr(SocketAddr),
    /// `lan` / `lan:PORT`: all addresses, connections filtered by source.
    Lan(u16),
}

impl Listen {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("lan") {
            let port = match rest.strip_prefix(':') {
                Some(port) => port.parse().context("lan:PORT needs a port number")?,
                None if rest.is_empty() => DEFAULT_PORT,
                None => anyhow::bail!("`{text}`: write lan or lan:PORT"),
            };
            return Ok(Self::Lan(port));
        }
        let addr: SocketAddr = text
            .parse()
            .with_context(|| format!("`{text}` is not an address with a port, nor lan"))?;
        if addr.ip().is_unspecified() {
            return Ok(Self::Lan(addr.port()));
        }
        if !is_local_network(addr.ip(), true) {
            anyhow::bail!(
                "the web page listens only on loopback or home-network addresses, not {addr}"
            );
        }
        Ok(Self::Addr(addr))
    }

    pub fn port(&self) -> u16 {
        match self {
            Self::Addr(addr) => addr.port(),
            Self::Lan(port) => *port,
        }
    }

    /// The addresses to bind; IPv6 ones may fail on machines without IPv6.
    pub fn binds(&self) -> Vec<SocketAddr> {
        match self {
            Self::Addr(addr) => vec![*addr],
            Self::Lan(port) => vec![
                SocketAddr::from(([0, 0, 0, 0], *port)),
                SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, *port)),
            ],
        }
    }
}

/// `web.json`: opened for a while from this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebState {
    #[serde(default)]
    pub open_until: Option<u64>,
}

impl WebState {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(STATE_FILE)
    }

    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(Self::path(data_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        write_private_file(&Self::path(data_dir), &serde_json::to_vec_pretty(self)?)
            .context("cannot save the web page's state")?;
        crate::services::give_to_owner(&Self::path(data_dir), data_dir);
        Ok(())
    }

    pub fn open_now(&self, now: u64) -> Option<u64> {
        self.open_until.filter(|until| *until > now)
    }
}

/// Opens the page for `secs` (at most four hours), or closes it with 0.
pub fn open_for(data_dir: &Path, secs: u64) -> anyhow::Result<Option<u64>> {
    if secs > MAX_OPEN_SECS {
        anyhow::bail!(
            "the web page opens for at most {} hours at a time",
            MAX_OPEN_SECS / 3600
        );
    }
    let until = (secs > 0).then(|| unix_now() + secs);
    WebState { open_until: until }.save(data_dir)?;
    Ok(until)
}

/// `web-auth.json`: the password and a pending setup code, both hashed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthFile {
    #[serde(default)]
    pub password_hash: Option<String>,
    #[serde(default)]
    pub setup_code_hash: Option<String>,
    #[serde(default)]
    pub setup_code_until: Option<u64>,
    /// Goes up when the password changes; sessions from before end.
    #[serde(default)]
    pub revision: u64,
}

impl AuthFile {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(AUTH_FILE)
    }

    pub fn load(data_dir: &Path) -> anyhow::Result<Self> {
        let path = Self::path(data_dir);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not valid", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        write_private_file(&Self::path(data_dir), &serde_json::to_vec_pretty(self)?)
            .context("cannot save the web page's password")?;
        crate::services::give_to_owner(&Self::path(data_dir), data_dir);
        Ok(())
    }
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Crockford base32 without the confusable letters.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A setup code: 10 symbols (50 bits), shown as `XXXX-XXXX-XX`.
pub fn new_setup_code() -> anyhow::Result<String> {
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    let symbols: String = bytes
        .iter()
        .map(|byte| char::from(CODE_ALPHABET[usize::from(byte & 31)]))
        .collect();
    Ok(format!(
        "{}-{}-{}",
        &symbols[..4],
        &symbols[4..8],
        &symbols[8..]
    ))
}

/// What was typed, in the form codes are hashed in: upper case, without
/// separators, with O read as 0 and I or L as 1.
pub fn normalize_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

/// Issues a new setup code, valid for a day, replacing any earlier one.
pub fn issue_setup_code(data_dir: &Path) -> anyhow::Result<(String, u64)> {
    let code = new_setup_code()?;
    let until = unix_now() + SETUP_CODE_SECS;
    let mut auth = AuthFile::load(data_dir)?;
    auth.setup_code_hash = Some(sha256_hex(&normalize_code(&code)));
    auth.setup_code_until = Some(until);
    auth.save(data_dir)?;
    Ok((code, until))
}

pub fn check_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(format!(
            "the password needs at least {MIN_PASSWORD_CHARS} characters"
        ));
    }
    if password.chars().count() > 256 {
        return Err("the password is too long".into());
    }
    Ok(())
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash: PasswordHash| hash.to_string())
        .map_err(|error| anyhow::anyhow!("cannot hash the password: {error}"))
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

/// Sets the password (from this machine: an installer, or `paln`).
pub fn set_password(data_dir: &Path, password: &str) -> anyhow::Result<()> {
    check_password(password).map_err(anyhow::Error::msg)?;
    let mut auth = AuthFile::load(data_dir)?;
    auth.password_hash = Some(hash_password(password)?);
    auth.setup_code_hash = None;
    auth.setup_code_until = None;
    auth.revision += 1;
    auth.save(data_dir)
}

/// Forgets the password: the page asks for a setup code again.
pub fn reset_password(data_dir: &Path) -> anyhow::Result<()> {
    let mut auth = AuthFile::load(data_dir)?;
    auth.password_hash = None;
    auth.revision += 1;
    auth.save(data_dir)
}

#[derive(Debug, Clone)]
struct Session {
    created: Instant,
    used: Instant,
    remember: bool,
    revision: u64,
}

#[derive(Default)]
struct Attempts {
    per_source: HashMap<IpAddr, (u32, Instant)>,
    all: (u32, Option<Instant>),
}

/// Why signing in was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("wrong password or code")]
    Wrong,
    #[error("too many attempts; try again later")]
    TooMany,
    #[error("set a password first, with a setup code")]
    SetupRequired,
    #[error("the password is set already; sign in")]
    AlreadySet,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Internal(String),
}

impl AuthError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Wrong => "wrong",
            Self::TooMany => "too_many",
            Self::SetupRequired => "setup_required",
            Self::AlreadySet => "already_set",
            Self::Invalid(_) => "invalid",
            Self::Internal(_) => "internal",
        }
    }
}

/// Sessions and attempt counts of the TCP page (in memory: a restart signs
/// everyone out).
pub struct WebAuth {
    data_dir: PathBuf,
    sessions: Mutex<HashMap<String, Session>>,
    attempts: Mutex<Attempts>,
    /// Password checks one at a time: they are slow on purpose.
    hashing: tokio::sync::Semaphore,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_token() -> Result<String, AuthError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| AuthError::Internal(error.to_string()))?;
    Ok(hex::encode(bytes))
}

impl WebAuth {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_owned(),
            sessions: Mutex::new(HashMap::new()),
            attempts: Mutex::new(Attempts::default()),
            hashing: tokio::sync::Semaphore::new(1),
        }
    }

    fn auth_file(&self) -> Result<AuthFile, AuthError> {
        AuthFile::load(&self.data_dir).map_err(|error| AuthError::Internal(format!("{error:#}")))
    }

    pub fn setup_required(&self) -> bool {
        self.auth_file()
            .map(|auth| auth.password_hash.is_none())
            .unwrap_or(true)
    }

    /// Counts an attempt before it is checked, so parallel guesses cannot
    /// slip past the limit.
    fn attempt(&self, source: Option<IpAddr>) -> Result<(), AuthError> {
        let now = Instant::now();
        let mut attempts = lock(&self.attempts);
        let all = &mut attempts.all;
        if all
            .1
            .is_none_or(|start| now.duration_since(start) >= ATTEMPT_WINDOW)
        {
            *all = (0, Some(now));
        }
        if all.0 >= ATTEMPTS_IN_ALL {
            return Err(AuthError::TooMany);
        }
        if let Some(source) = source {
            attempts
                .per_source
                .retain(|_, (_, start)| now.duration_since(*start) < ATTEMPT_WINDOW);
            if attempts.per_source.len() > 4096 {
                return Err(AuthError::TooMany);
            }
            let entry = attempts.per_source.entry(source).or_insert((0, now));
            if entry.0 >= ATTEMPTS_PER_SOURCE {
                return Err(AuthError::TooMany);
            }
            entry.0 += 1;
        }
        attempts.all.0 += 1;
        Ok(())
    }

    fn forget_attempts(&self, source: Option<IpAddr>) {
        if let Some(source) = source {
            lock(&self.attempts).per_source.remove(&source);
        }
    }

    /// Starts a session; returns its token.
    fn open_session(&self, remember: bool, revision: u64) -> Result<String, AuthError> {
        let token = new_token()?;
        let now = Instant::now();
        let mut sessions = lock(&self.sessions);
        sessions.retain(|_, session| session_alive(session, now, revision));
        if sessions.len() >= 256 {
            // The oldest goes.
            if let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, session)| session.created)
                .map(|(key, _)| key.clone())
            {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(
            sha256_hex(&token),
            Session {
                created: now,
                used: now,
                remember,
                revision,
            },
        );
        Ok(token)
    }

    /// Whether `token` is a live session (and marks it used).
    pub fn check(&self, token: &str) -> bool {
        let revision = self
            .auth_file()
            .map(|auth| auth.revision)
            .unwrap_or(u64::MAX);
        let now = Instant::now();
        let mut sessions = lock(&self.sessions);
        match sessions.get_mut(&sha256_hex(token)) {
            Some(session) if session_alive(session, now, revision) => {
                session.used = now;
                true
            }
            Some(_) => {
                sessions.remove(&sha256_hex(token));
                false
            }
            None => false,
        }
    }

    pub fn sign_out(&self, token: &str) {
        lock(&self.sessions).remove(&sha256_hex(token));
    }

    pub fn sign_out_everyone(&self) {
        lock(&self.sessions).clear();
    }

    async fn verify(&self, password: String, hash: String) -> Result<bool, AuthError> {
        let _permit = self
            .hashing
            .acquire()
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))?;
        tokio::task::spawn_blocking(move || verify_password(&password, &hash))
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))
    }

    pub async fn sign_in(
        &self,
        source: Option<IpAddr>,
        password: &str,
        remember: bool,
    ) -> Result<String, AuthError> {
        self.attempt(source)?;
        let auth = self.auth_file()?;
        let Some(hash) = auth.password_hash else {
            return Err(AuthError::SetupRequired);
        };
        if !self.verify(password.to_owned(), hash).await? {
            return Err(AuthError::Wrong);
        }
        self.forget_attempts(source);
        self.open_session(remember, auth.revision)
    }

    /// First visit: the setup code, then the new password.
    pub async fn set_up(
        &self,
        source: Option<IpAddr>,
        code: &str,
        password: &str,
        remember: bool,
    ) -> Result<String, AuthError> {
        self.attempt(source)?;
        let mut auth = self.auth_file()?;
        if auth.password_hash.is_some() {
            return Err(AuthError::AlreadySet);
        }
        let valid = auth
            .setup_code_until
            .is_some_and(|until| until > unix_now())
            && auth.setup_code_hash.as_deref() == Some(sha256_hex(&normalize_code(code)).as_str());
        if !valid {
            return Err(AuthError::Wrong);
        }
        check_password(password).map_err(AuthError::Invalid)?;
        let password = password.to_owned();
        let hash = tokio::task::spawn_blocking(move || hash_password(&password))
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))?
            .map_err(|error| AuthError::Internal(format!("{error:#}")))?;
        auth.password_hash = Some(hash);
        auth.setup_code_hash = None;
        auth.setup_code_until = None;
        auth.revision += 1;
        auth.save(&self.data_dir)
            .map_err(|error| AuthError::Internal(format!("{error:#}")))?;
        self.forget_attempts(source);
        self.sign_out_everyone();
        self.open_session(remember, auth.revision)
    }

    /// Changes the password; every other session ends.
    pub async fn change_password(
        &self,
        source: Option<IpAddr>,
        current: &str,
        new: &str,
    ) -> Result<String, AuthError> {
        self.attempt(source)?;
        let auth = self.auth_file()?;
        let Some(hash) = auth.password_hash.clone() else {
            return Err(AuthError::SetupRequired);
        };
        if !self.verify(current.to_owned(), hash).await? {
            return Err(AuthError::Wrong);
        }
        check_password(new).map_err(AuthError::Invalid)?;
        set_password(&self.data_dir, new)
            .map_err(|error| AuthError::Internal(format!("{error:#}")))?;
        self.forget_attempts(source);
        self.sign_out_everyone();
        let revision = self.auth_file()?.revision;
        self.open_session(false, revision)
    }
}

fn session_alive(session: &Session, now: Instant, revision: u64) -> bool {
    if session.revision != revision {
        return false;
    }
    let max = if session.remember {
        REMEMBERED_MAX
    } else {
        SESSION_MAX
    };
    now.duration_since(session.created) < max
        && (session.remember || now.duration_since(session.used) < SESSION_IDLE)
}

/// Whether a `Host` header names this page in a way a DNS rebinding attack
/// cannot: an IP address, `localhost`, a `.local` name, or one listed in
/// `[web] hosts`.
pub fn host_allowed(host: &str, extra: &[String]) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.rsplit_once(':').map_or(host, |(name, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                name
            } else {
                host
            }
        }),
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    !name.is_empty()
        && (name.parse::<IpAddr>().is_ok()
            || name == "localhost"
            || name.ends_with(".local")
            || extra
                .iter()
                .any(|allowed| allowed.trim_end_matches('.').eq_ignore_ascii_case(&name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_addresses_stay_home() {
        assert_eq!(Listen::parse("lan").unwrap(), Listen::Lan(DEFAULT_PORT));
        assert_eq!(Listen::parse("lan:8080").unwrap(), Listen::Lan(8080));
        assert_eq!(Listen::parse("0.0.0.0:7000").unwrap(), Listen::Lan(7000));
        assert_eq!(
            Listen::parse("127.0.0.1:7272").unwrap(),
            Listen::Addr("127.0.0.1:7272".parse().unwrap())
        );
        assert!(Listen::parse("192.168.1.10:7272").is_ok());
        assert!(Listen::parse("[fd00::1]:7272").is_ok());
        assert!(Listen::parse("203.0.113.5:7272").is_err());
        assert!(Listen::parse("[2408:8000::1]:7272").is_err());
        assert!(Listen::parse("lanx").is_err());
        assert!(Listen::parse("127.0.0.1").is_err());
        assert_eq!(Listen::Lan(1).binds().len(), 2);
    }

    #[test]
    fn hosts_resist_rebinding() {
        let extra = vec!["nas.example.lan".to_owned()];
        for ok in [
            "192.168.1.10:7272",
            "127.0.0.1",
            "[::1]:7272",
            "localhost:7272",
            "mynas.local",
            "NAS.example.lan:7272",
        ] {
            assert!(host_allowed(ok, &extra), "{ok}");
        }
        for bad in [
            "evil.example.com",
            "evil.example.com:7272",
            "",
            "nas.example.lan.evil.com",
        ] {
            assert!(!host_allowed(bad, &extra), "{bad}");
        }
    }

    #[test]
    fn setup_codes_are_long_and_forgiving() {
        let code = new_setup_code().unwrap();
        assert_eq!(code.len(), 12);
        assert_eq!(normalize_code(&code).len(), 10);
        assert_eq!(normalize_code("7kqm-x2pd-ht"), "7KQMX2PDHT");
        assert_eq!(normalize_code("O0 Il"), "0011");
        assert_ne!(new_setup_code().unwrap(), code);
    }

    #[tokio::test]
    async fn setup_then_sign_in_with_limits() {
        let dir = tempfile::tempdir().unwrap();
        let auth = WebAuth::new(dir.path());
        assert!(auth.setup_required());
        let source = Some("192.168.1.20".parse().unwrap());
        assert_eq!(
            auth.sign_in(source, "anything at all", false).await,
            Err(AuthError::SetupRequired)
        );
        let (code, _) = issue_setup_code(dir.path()).unwrap();
        assert_eq!(
            auth.set_up(source, "WRONG-CODE-00", "long enough password", false)
                .await,
            Err(AuthError::Wrong)
        );
        assert!(matches!(
            auth.set_up(source, &code, "short", false).await,
            Err(AuthError::Invalid(_))
        ));
        let token = auth
            .set_up(source, &code.to_lowercase(), "long enough password", false)
            .await
            .unwrap();
        assert!(auth.check(&token));
        assert!(!auth.setup_required());
        // The code worked once.
        assert_eq!(
            auth.set_up(source, &code, "another long password", false)
                .await,
            Err(AuthError::AlreadySet)
        );
        assert_eq!(
            auth.sign_in(source, "wrong password!", false).await,
            Err(AuthError::Wrong)
        );
        let second = auth
            .sign_in(source, "long enough password", true)
            .await
            .unwrap();
        assert!(auth.check(&second));
        // Changing the password ends the other sessions.
        let third = auth
            .change_password(source, "long enough password", "a new long password")
            .await
            .unwrap();
        assert!(!auth.check(&token) && !auth.check(&second) && auth.check(&third));
        // A reset from this machine ends every session.
        reset_password(dir.path()).unwrap();
        assert!(!auth.check(&third));
        assert!(auth.setup_required());

        // Five tries per source, twenty in all.
        let other = Some("192.168.1.21".parse().unwrap());
        set_password(dir.path(), "the right password").unwrap();
        for _ in 0..ATTEMPTS_PER_SOURCE {
            assert_eq!(
                auth.sign_in(other, "nope nope nope", false).await,
                Err(AuthError::Wrong)
            );
        }
        assert_eq!(
            auth.sign_in(other, "the right password", false).await,
            Err(AuthError::TooMany)
        );
        for n in 0..30u8 {
            let _ = auth
                .sign_in(Some(IpAddr::from([10, 0, 0, n])), "nope nope nope", false)
                .await;
        }
        assert_eq!(
            auth.sign_in(
                Some("10.9.9.9".parse().unwrap()),
                "the right password",
                false
            )
            .await,
            Err(AuthError::TooMany)
        );
    }

    #[test]
    fn opening_is_limited_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        assert!(open_for(dir.path(), MAX_OPEN_SECS + 1).is_err());
        let until = open_for(dir.path(), 3600).unwrap().unwrap();
        let state = WebState::load(dir.path());
        assert_eq!(state.open_now(until - 1), Some(until));
        assert_eq!(state.open_now(until), None);
        assert_eq!(open_for(dir.path(), 0).unwrap(), None);
        assert_eq!(WebState::load(dir.path()).open_until, None);
    }
}
