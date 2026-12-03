//! Ed25519 identities.
//!
//! Every app install, home node and control server owns one key pair. The
//! public key is the endpoint's address on the overlay (it is also the iroh
//! `EndpointId`), so it is written the same way iroh writes it: 64 lowercase
//! hex characters.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const KEY_LENGTH: usize = 32;
pub const SIGNATURE_LENGTH: usize = 64;
/// Same text format as Palveni Server's Link identity, so one file can serve both.
const KEY_FILE_PREFIX: &str = "palveni-ed25519-secret-v1:";

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("system random source failed: {0}")]
    Random(String),
    #[error("cannot access key file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("key file {0} is not a Palveni identity")]
    Malformed(PathBuf),
    #[error("`{0}` is not a valid endpoint key")]
    InvalidKey(String),
    #[error("the signature does not verify")]
    BadSignature,
}

/// Public key of an endpoint.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EndpointKey([u8; KEY_LENGTH]);

impl EndpointKey {
    /// Accepts only bytes that decode to an Ed25519 point.
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Result<Self, IdentityError> {
        VerifyingKey::from_bytes(&bytes)
            .map(|_| Self(bytes))
            .map_err(|_| IdentityError::InvalidKey(hex::encode(bytes)))
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }

    /// Strict Ed25519 verification (rejects malleable and small-order forms).
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), IdentityError> {
        let key = VerifyingKey::from_bytes(&self.0)
            .map_err(|_| IdentityError::InvalidKey(self.to_string()))?;
        let signature: [u8; SIGNATURE_LENGTH] = signature
            .try_into()
            .map_err(|_| IdentityError::BadSignature)?;
        key.verify_strict(message, &Signature::from_bytes(&signature))
            .map_err(|_| IdentityError::BadSignature)
    }
}

impl FromStr for EndpointKey {
    type Err = IdentityError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || IdentityError::InvalidKey(text.chars().take(80).collect());
        if text.len() != KEY_LENGTH * 2 {
            return Err(invalid());
        }
        let mut bytes = [0u8; KEY_LENGTH];
        hex::decode_to_slice(text, &mut bytes).map_err(|_| invalid())?;
        Self::from_bytes(bytes)
    }
}

impl fmt::Display for EndpointKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

impl fmt::Debug for EndpointKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EndpointKey({})", &hex::encode(self.0)[..12])
    }
}

impl Serialize for EndpointKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for EndpointKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A secret Ed25519 key.
pub struct SecretIdentity {
    signing: SigningKey,
}

impl SecretIdentity {
    pub fn generate() -> Result<Self, IdentityError> {
        let mut bytes = [0u8; KEY_LENGTH];
        getrandom::fill(&mut bytes).map_err(|e| IdentityError::Random(e.to_string()))?;
        Ok(Self::from_secret_bytes(&bytes))
    }

    pub fn from_secret_bytes(bytes: &[u8; KEY_LENGTH]) -> Self {
        Self {
            signing: SigningKey::from_bytes(bytes),
        }
    }

    /// The raw secret, for handing to the transport (iroh `SecretKey`).
    pub fn secret_bytes(&self) -> [u8; KEY_LENGTH] {
        self.signing.to_bytes()
    }

    pub fn public(&self) -> EndpointKey {
        EndpointKey(self.signing.verifying_key().to_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; SIGNATURE_LENGTH] {
        self.signing.sign(message).to_bytes()
    }

    /// Loads the key at `path`, creating it (mode 0600) when it does not exist.
    pub fn load_or_create(path: &Path) -> Result<Self, IdentityError> {
        match Self::load(path) {
            Ok(identity) => Ok(identity),
            Err(IdentityError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                let identity = Self::generate()?;
                identity.save_new(path)?;
                Ok(identity)
            }
            Err(error) => Err(error),
        }
    }

    pub fn load(path: &Path) -> Result<Self, IdentityError> {
        let text = fs::read_to_string(path).map_err(|source| IdentityError::Io {
            path: path.to_owned(),
            source,
        })?;
        let encoded = text
            .trim()
            .strip_prefix(KEY_FILE_PREFIX)
            .ok_or_else(|| IdentityError::Malformed(path.to_owned()))?;
        let mut bytes = [0u8; KEY_LENGTH];
        hex::decode_to_slice(encoded, &mut bytes)
            .map_err(|_| IdentityError::Malformed(path.to_owned()))?;
        Ok(Self::from_secret_bytes(&bytes))
    }

    /// Writes the key to a file that must not exist yet.
    pub fn save_new(&self, path: &Path) -> Result<(), IdentityError> {
        let io_err = |source| IdentityError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(io_err)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(io_err)?;
        writeln!(
            file,
            "{KEY_FILE_PREFIX}{}",
            hex::encode(self.signing.to_bytes())
        )
        .and_then(|()| file.sync_all())
        .map_err(io_err)
    }
}

/// Replaces `path` with `contents`, readable only by the owner (0600 on
/// Unix). Writes a temporary file next to it and renames it into place, so a
/// crash never leaves a half-written credentials file.
pub fn write_private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let _ = fs::remove_file(&temporary);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

impl fmt::Debug for SecretIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretIdentity")
            .field("public", &self.public())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trip_and_signatures() {
        let identity = SecretIdentity::from_secret_bytes(&[7u8; 32]);
        let key = identity.public();
        let parsed: EndpointKey = key.to_string().parse().unwrap();
        assert_eq!(parsed, key);
        let signature = identity.sign(b"message");
        key.verify(b"message", &signature).unwrap();
        assert!(key.verify(b"other", &signature).is_err());
        assert!(key.verify(b"message", &signature[..63]).is_err());
        assert!("zz".repeat(32).parse::<EndpointKey>().is_err());
        assert!("ab".parse::<EndpointKey>().is_err());
    }

    #[test]
    fn key_files_are_created_once_and_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys/node.key");
        let created = SecretIdentity::load_or_create(&path).unwrap();
        let loaded = SecretIdentity::load_or_create(&path).unwrap();
        assert_eq!(created.public(), loaded.public());
        assert!(created.save_new(&path).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(&path, "not a key").unwrap();
        assert!(matches!(
            SecretIdentity::load(&path),
            Err(IdentityError::Malformed(_))
        ));
    }
}
