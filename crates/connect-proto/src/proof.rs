//! Proof of key possession.
//!
//! Registering a device or enrolling a node binds an endpoint key to an
//! account. Without a proof, anyone could register someone else's public key
//! under their own account and then mint grants that name it. The endpoint
//! therefore signs a server-issued, single-use challenge together with the
//! purpose and its own key.

use crate::identity::{EndpointKey, SecretIdentity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofPurpose {
    RegisterDevice,
    EnrollNode,
}

impl ProofPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RegisterDevice => "register-device",
            Self::EnrollNode => "enroll-node",
        }
    }
}

/// The exact bytes an endpoint signs.
pub fn proof_message(purpose: ProofPurpose, challenge: &str, endpoint: &EndpointKey) -> Vec<u8> {
    format!(
        "palveni-connect/{}/v1\n{challenge}\n{endpoint}",
        purpose.as_str()
    )
    .into_bytes()
}

/// Signs a challenge; the result is sent as lowercase hex.
pub fn sign_proof(identity: &SecretIdentity, purpose: ProofPurpose, challenge: &str) -> String {
    hex::encode(identity.sign(&proof_message(purpose, challenge, &identity.public())))
}

/// Verifies a hex signature produced by [`sign_proof`].
pub fn verify_proof(
    endpoint: &EndpointKey,
    purpose: ProofPurpose,
    challenge: &str,
    signature_hex: &str,
) -> bool {
    let Ok(signature) = hex::decode(signature_hex) else {
        return false;
    };
    endpoint
        .verify(&proof_message(purpose, challenge, endpoint), &signature)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofs_are_bound_to_purpose_challenge_and_key() {
        let identity = SecretIdentity::from_secret_bytes(&[4; 32]);
        let other = SecretIdentity::from_secret_bytes(&[5; 32]);
        let signature = sign_proof(&identity, ProofPurpose::RegisterDevice, "c1");
        let key = identity.public();
        assert!(verify_proof(
            &key,
            ProofPurpose::RegisterDevice,
            "c1",
            &signature
        ));
        assert!(!verify_proof(
            &key,
            ProofPurpose::EnrollNode,
            "c1",
            &signature
        ));
        assert!(!verify_proof(
            &key,
            ProofPurpose::RegisterDevice,
            "c2",
            &signature
        ));
        assert!(!verify_proof(
            &other.public(),
            ProofPurpose::RegisterDevice,
            "c1",
            &signature
        ));
        assert!(!verify_proof(
            &key,
            ProofPurpose::RegisterDevice,
            "c1",
            "zz"
        ));
    }
}
