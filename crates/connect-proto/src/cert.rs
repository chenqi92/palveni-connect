//! Node lock: device certificates signed by keys the node's owner holds.
//!
//! Grants are signed by the control server, so whoever takes over the
//! control server can mint grants. A node with the lock on also requires a
//! certificate for the connecting device's key, signed by one of the lock
//! keys pinned in the node's own configuration. Lock keys live on the owner's
//! devices and never on the control server: a compromised control server can
//! still withhold or revoke access, but it can no longer grant any.
//!
//! The idea follows Tailscale's Tailnet Lock: trust in new devices comes
//! from signatures by keys the owner controls, not from the coordinator.
//!
//! Token format: `pcc1.<base64url(payload JSON)>.<base64url(signature)>`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::grant::{CLOCK_SKEW_SECS, ServiceScope};
use crate::identity::{EndpointKey, SecretIdentity};

pub const CERTIFICATE_VERSION: u32 = 1;
const TOKEN_PREFIX: &str = "pcc1";
const SIGNING_CONTEXT: &[u8] = b"palveni-connect device certificate v1\0";
const MAX_TOKEN_LEN: usize = 4 * 1024;
/// A client presents at most this many certificates in one hello.
pub const MAX_CERTIFICATES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CertificateError {
    #[error("the certificate is malformed")]
    Malformed,
    #[error("the certificate signature does not verify")]
    BadSignature,
    #[error("the certificate is signed by a key this node does not trust")]
    UntrustedSigner,
    #[error("certificate version {0} is not supported")]
    UnsupportedVersion(u32),
    #[error("the certificate is for another device")]
    WrongDevice,
    #[error("the certificate does not cover this node")]
    WrongNode,
    #[error("the certificate is not valid yet")]
    NotYetValid,
    #[error("the certificate has expired")]
    Expired,
    #[error("cannot encode the certificate: {0}")]
    Encode(String),
}

/// "The device with this key may open these services on my locked nodes."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCertificate {
    pub v: u32,
    /// The lock key that signed.
    pub signer: EndpointKey,
    /// The certified device key.
    pub device: EndpointKey,
    /// Free-form label, e.g. "Alice's iPhone".
    pub label: String,
    /// Services the device may open on locked nodes; a grant can narrow
    /// this further but never widen it.
    pub services: ServiceScope,
    /// Locked nodes it is valid for; empty means every node trusting the signer.
    pub nodes: Vec<EndpointKey>,
    pub issued_at: u64,
    pub expires_at: Option<u64>,
}

fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(SIGNING_CONTEXT.len() + payload.len());
    input.extend_from_slice(SIGNING_CONTEXT);
    input.extend_from_slice(payload);
    input
}

impl DeviceCertificate {
    /// Signs with a lock key; `signer` must be that key's public half.
    pub fn sign(&self, lock_key: &SecretIdentity) -> Result<String, CertificateError> {
        if self.signer != lock_key.public() {
            return Err(CertificateError::Encode(
                "the signer field must name the signing key".into(),
            ));
        }
        let payload =
            serde_json::to_vec(self).map_err(|e| CertificateError::Encode(e.to_string()))?;
        let signature = lock_key.sign(&signing_input(&payload));
        Ok(format!(
            "{TOKEN_PREFIX}.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    /// Checks the certificate against the authenticated device, this node
    /// and the time (Unix seconds).
    pub fn check(
        &self,
        device: &EndpointKey,
        node: &EndpointKey,
        now: u64,
    ) -> Result<(), CertificateError> {
        if self.device != *device {
            return Err(CertificateError::WrongDevice);
        }
        if !self.nodes.is_empty() && !self.nodes.contains(node) {
            return Err(CertificateError::WrongNode);
        }
        if self.issued_at > now.saturating_add(CLOCK_SKEW_SECS) {
            return Err(CertificateError::NotYetValid);
        }
        if self.expires_at.is_some_and(|at| now >= at) {
            return Err(CertificateError::Expired);
        }
        Ok(())
    }
}

/// Verifies the signature against the lock keys a node trusts.
pub fn verify_certificate(
    token: &str,
    trusted: &[EndpointKey],
) -> Result<DeviceCertificate, CertificateError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(CertificateError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(TOKEN_PREFIX), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(CertificateError::Malformed);
    };
    let payload = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| CertificateError::Malformed)?;
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| CertificateError::Malformed)?;
    let certificate: DeviceCertificate =
        serde_json::from_slice(&payload).map_err(|_| CertificateError::Malformed)?;
    if !trusted.contains(&certificate.signer) {
        return Err(CertificateError::UntrustedSigner);
    }
    certificate
        .signer
        .verify(&signing_input(&payload), &signature)
        .map_err(|_| CertificateError::BadSignature)?;
    if certificate.v != CERTIFICATE_VERSION {
        return Err(CertificateError::UnsupportedVersion(certificate.v));
    }
    if !certificate.services.is_well_formed() || certificate.label.chars().count() > 128 {
        return Err(CertificateError::Malformed);
    }
    Ok(certificate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn certificate(signer: &SecretIdentity, device: &SecretIdentity) -> DeviceCertificate {
        DeviceCertificate {
            v: CERTIFICATE_VERSION,
            signer: signer.public(),
            device: device.public(),
            label: "phone".into(),
            services: ServiceScope::only(["navidrome"]),
            nodes: Vec::new(),
            issued_at: 1_000,
            expires_at: Some(2_000),
        }
    }

    #[test]
    fn certificates_bind_signer_device_node_and_time() {
        let lock = SecretIdentity::from_secret_bytes(&[1; 32]);
        let other_lock = SecretIdentity::from_secret_bytes(&[2; 32]);
        let device = SecretIdentity::from_secret_bytes(&[3; 32]);
        let stranger = SecretIdentity::from_secret_bytes(&[4; 32]);
        let node = SecretIdentity::from_secret_bytes(&[5; 32]).public();
        let token = certificate(&lock, &device).sign(&lock).unwrap();

        let verified = verify_certificate(&token, &[lock.public()]).unwrap();
        assert!(verified.check(&device.public(), &node, 1_500).is_ok());
        assert_eq!(
            verified.check(&stranger.public(), &node, 1_500),
            Err(CertificateError::WrongDevice)
        );
        assert_eq!(
            verified.check(&device.public(), &node, 2_000),
            Err(CertificateError::Expired)
        );
        assert_eq!(
            verify_certificate(&token, &[other_lock.public()]),
            Err(CertificateError::UntrustedSigner)
        );

        // Limited to one node.
        let mut limited = certificate(&lock, &device);
        limited.nodes = vec![stranger.public()];
        let limited = verify_certificate(&limited.sign(&lock).unwrap(), &[lock.public()]).unwrap();
        assert_eq!(
            limited.check(&device.public(), &node, 1_500),
            Err(CertificateError::WrongNode)
        );

        // Claiming a trusted signer without its key fails.
        let mut forged = certificate(&lock, &device);
        forged.signer = lock.public();
        assert!(forged.sign(&other_lock).is_err());
        let payload = serde_json::to_vec(&forged).unwrap();
        let signature = other_lock.sign(&signing_input(&payload));
        let forged = format!(
            "pcc1.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature)
        );
        assert_eq!(
            verify_certificate(&forged, &[lock.public()]),
            Err(CertificateError::BadSignature)
        );
        assert_eq!(
            verify_certificate("pcc1.x", &[lock.public()]),
            Err(CertificateError::Malformed)
        );
    }
}
