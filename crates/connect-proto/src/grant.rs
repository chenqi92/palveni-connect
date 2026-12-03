//! Connection grants.
//!
//! A grant is the control server's signed statement "client device C of user
//! U may open these services on node N until T". The home node verifies it
//! offline against the server key it pinned at enrollment, and checks that the
//! client key in the grant is the key the QUIC handshake authenticated. A grant
//! is therefore useless to anyone who does not hold the client's secret key,
//! and a grant for one node is useless on every other node.
//!
//! Token format: `pcg1.<base64url(payload JSON)>.<base64url(signature)>`.
//! The signature covers a fixed context string followed by the exact payload
//! bytes, so no JSON canonicalisation is involved.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::identity::{EndpointKey, SecretIdentity};
use crate::is_valid_service_id;

pub const GRANT_VERSION: u32 = 1;
const TOKEN_PREFIX: &str = "pcg1";
const SIGNING_CONTEXT: &[u8] = b"palveni-connect grant v1\0";
/// Nodes refuse grants that claim a longer lifetime than this.
pub const MAX_GRANT_LIFETIME_SECS: u64 = 3600;
/// Tolerated clock difference between the control server and a node.
pub const CLOCK_SKEW_SECS: u64 = 60;
const MAX_TOKEN_LEN: usize = 8 * 1024;
const ALL: &str = "*";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrantError {
    #[error("the grant is malformed")]
    Malformed,
    #[error("the grant signature does not verify")]
    BadSignature,
    #[error("grant version {0} is not supported")]
    UnsupportedVersion(u32),
    #[error("the grant was issued by another server")]
    WrongIssuer,
    #[error("the grant lifetime is invalid")]
    InvalidLifetime,
    #[error("the grant is not valid yet")]
    NotYetValid,
    #[error("the grant has expired")]
    Expired,
    #[error("the grant is for another node")]
    WrongNode,
    #[error("the grant is for another client")]
    WrongClient,
    #[error("cannot encode the grant: {0}")]
    Encode(String),
}

/// The services a grant or share covers: either every service of the node
/// (`["*"]`) or an explicit list of service ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServiceScope(Vec<String>);

impl ServiceScope {
    pub fn all() -> Self {
        Self(vec![ALL.to_owned()])
    }

    /// An explicit list, sorted and de-duplicated.
    pub fn only<I, S>(ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut ids: Vec<String> = ids.into_iter().map(Into::into).collect();
        ids.sort();
        ids.dedup();
        Self(ids)
    }

    pub fn is_all(&self) -> bool {
        self.0.iter().any(|id| id == ALL)
    }

    pub fn allows(&self, service: &str) -> bool {
        self.is_all() || self.0.iter().any(|id| id == service)
    }

    pub fn ids(&self) -> &[String] {
        &self.0
    }

    /// Well-formed: non-empty, and either exactly `["*"]` or valid service ids.
    pub fn is_well_formed(&self) -> bool {
        match self.0.as_slice() {
            [] => false,
            [only] if only == ALL => true,
            ids => ids.iter().all(|id| is_valid_service_id(id)),
        }
    }

    /// What a caller holding `self` gets when asking for `requested`.
    ///
    /// `None` (no preference) or `["*"]` mean "everything I may use" and
    /// return `self`. An explicit list must be covered by `self`; otherwise
    /// the request asks for more than was granted and `None` is returned.
    pub fn narrow(&self, requested: Option<&ServiceScope>) -> Option<ServiceScope> {
        match requested {
            None => Some(self.clone()),
            Some(requested) if requested.is_all() => Some(self.clone()),
            Some(requested) => requested
                .0
                .iter()
                .all(|id| self.allows(id))
                .then(|| requested.clone()),
        }
    }
}

/// Claims carried by a grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantClaims {
    /// Format version; a node refuses versions it does not know.
    pub v: u32,
    /// The control server's signing key.
    pub iss: EndpointKey,
    /// Unique grant id, for logs.
    pub jti: String,
    /// Issued at, Unix seconds.
    pub iat: u64,
    /// Expires at, Unix seconds.
    pub exp: u64,
    /// The node's endpoint key.
    pub node: EndpointKey,
    /// The node's device id at the control server.
    pub node_device: String,
    /// The client's endpoint key; must equal the authenticated QUIC peer.
    pub client: EndpointKey,
    /// The client's device id at the control server.
    pub client_device: String,
    /// The user the client device belongs to.
    pub user: String,
    /// The user who owns the node.
    pub owner: String,
    /// Services the client may open.
    pub services: ServiceScope,
    /// Whether the owner's allowance lets this tunnel carry data over a relay.
    /// When false the node only serves the tunnel over a direct path.
    pub relay: bool,
    /// The device belongs to the node's owner (`user` is `owner`). An
    /// unlocked node accepts its first lock over a tunnel only from such a
    /// device, and only shortly after enrolling; an existing lock never
    /// changes because of it. Left out when false, so grants for everyone
    /// else read exactly as before; older nodes ignore it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_owner: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl GrantClaims {
    /// Signs the claims with the control server's key.
    pub fn sign(&self, key: &SecretIdentity) -> Result<String, GrantError> {
        let payload = serde_json::to_vec(self).map_err(|e| GrantError::Encode(e.to_string()))?;
        let signature = key.sign(&signing_input(&payload));
        Ok(format!(
            "{TOKEN_PREFIX}.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    /// Checks the lifetime against `now` (Unix seconds).
    pub fn check_time(&self, now: u64) -> Result<(), GrantError> {
        if self.exp <= self.iat || self.exp - self.iat > MAX_GRANT_LIFETIME_SECS {
            return Err(GrantError::InvalidLifetime);
        }
        if self.iat > now.saturating_add(CLOCK_SKEW_SECS) {
            return Err(GrantError::NotYetValid);
        }
        if now >= self.exp.saturating_add(CLOCK_SKEW_SECS) {
            return Err(GrantError::Expired);
        }
        Ok(())
    }

    /// Checks that the grant is for this node and for the authenticated peer.
    pub fn check_binding(
        &self,
        node: &EndpointKey,
        node_device: &str,
        authenticated_client: &EndpointKey,
    ) -> Result<(), GrantError> {
        if self.node != *node || self.node_device != node_device {
            return Err(GrantError::WrongNode);
        }
        if self.client != *authenticated_client {
            return Err(GrantError::WrongClient);
        }
        Ok(())
    }
}

/// Verifies the signature and version of a grant issued by `issuer`.
///
/// Time and binding are separate checks ([`GrantClaims::check_time`],
/// [`GrantClaims::check_binding`]) because the node re-checks the time for
/// every stream it opens.
pub fn verify_grant(token: &str, issuer: &EndpointKey) -> Result<GrantClaims, GrantError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(GrantError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(TOKEN_PREFIX), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(GrantError::Malformed);
    };
    let payload = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| GrantError::Malformed)?;
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| GrantError::Malformed)?;
    issuer
        .verify(&signing_input(&payload), &signature)
        .map_err(|_| GrantError::BadSignature)?;
    let claims: GrantClaims =
        serde_json::from_slice(&payload).map_err(|_| GrantError::Malformed)?;
    if claims.v != GRANT_VERSION {
        return Err(GrantError::UnsupportedVersion(claims.v));
    }
    if claims.iss != *issuer {
        return Err(GrantError::WrongIssuer);
    }
    if !claims.services.is_well_formed() {
        return Err(GrantError::Malformed);
    }
    Ok(claims)
}

fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(SIGNING_CONTEXT.len() + payload.len());
    input.extend_from_slice(SIGNING_CONTEXT);
    input.extend_from_slice(payload);
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(seed: u8) -> SecretIdentity {
        SecretIdentity::from_secret_bytes(&[seed; 32])
    }

    fn claims(server: &SecretIdentity) -> GrantClaims {
        GrantClaims {
            v: GRANT_VERSION,
            iss: server.public(),
            jti: "g1".into(),
            iat: 1_000,
            exp: 1_600,
            node: identity(2).public(),
            node_device: "node-1".into(),
            client: identity(3).public(),
            client_device: "phone-1".into(),
            user: "u-bob".into(),
            owner: "u-alice".into(),
            services: ServiceScope::only(["navidrome"]),
            relay: false,
            is_owner: false,
        }
    }

    #[test]
    fn the_owner_flag_is_additive() {
        let server = identity(1);
        let plain = claims(&server);
        let json = serde_json::to_value(&plain).unwrap();
        assert!(json.get("isOwner").is_none(), "unchanged for non-owners");
        let owner = GrantClaims {
            is_owner: true,
            ..plain.clone()
        };
        let token = owner.sign(&server).unwrap();
        assert!(verify_grant(&token, &server.public()).unwrap().is_owner);
        // A grant from an older server (no flag) is not an owner grant.
        let old = plain.sign(&server).unwrap();
        assert!(!verify_grant(&old, &server.public()).unwrap().is_owner);
    }

    #[test]
    fn signed_grants_verify_and_bind() {
        let server = identity(1);
        let claims = claims(&server);
        let token = claims.sign(&server).unwrap();
        let verified = verify_grant(&token, &server.public()).unwrap();
        assert_eq!(verified, claims);
        verified.check_time(1_200).unwrap();
        verified
            .check_binding(&identity(2).public(), "node-1", &identity(3).public())
            .unwrap();
        assert_eq!(
            verified.check_binding(&identity(9).public(), "node-1", &identity(3).public()),
            Err(GrantError::WrongNode)
        );
        assert_eq!(
            verified.check_binding(&identity(2).public(), "node-2", &identity(3).public()),
            Err(GrantError::WrongNode)
        );
        assert_eq!(
            verified.check_binding(&identity(2).public(), "node-1", &identity(9).public()),
            Err(GrantError::WrongClient)
        );
    }

    #[test]
    fn tampering_and_foreign_issuers_are_rejected() {
        let server = identity(1);
        let token = claims(&server).sign(&server).unwrap();

        // Another key cannot vouch for this server.
        let forger = identity(8);
        let mut forged = claims(&server);
        forged.services = ServiceScope::all();
        let forged = forged.sign(&forger).unwrap();
        assert_eq!(
            verify_grant(&forged, &server.public()),
            Err(GrantError::BadSignature)
        );

        // Swapping the payload of a genuine token breaks the signature.
        let other_payload = claims(&forger).sign(&server).unwrap();
        let mut spliced: Vec<&str> = token.split('.').collect();
        spliced[1] = other_payload.split('.').nth(1).unwrap();
        assert_eq!(
            verify_grant(&spliced.join("."), &server.public()),
            Err(GrantError::BadSignature)
        );

        // Correct signature, but the payload names another issuer.
        let mislabeled = claims(&forger).sign(&server).unwrap();
        assert_eq!(
            verify_grant(&mislabeled, &server.public()),
            Err(GrantError::WrongIssuer)
        );

        for malformed in ["", "pcg1", "pcg1.a.b.c", "xyz.a.b", "pcg1.@@.@@"] {
            assert_eq!(
                verify_grant(malformed, &server.public()),
                Err(GrantError::Malformed)
            );
        }
    }

    #[test]
    fn lifetimes() {
        let server = identity(1);
        let mut c = claims(&server);
        assert_eq!(
            c.check_time(1_000 - CLOCK_SKEW_SECS - 1),
            Err(GrantError::NotYetValid)
        );
        c.check_time(1_000 - CLOCK_SKEW_SECS).unwrap();
        c.check_time(1_600 + CLOCK_SKEW_SECS - 1).unwrap();
        assert_eq!(
            c.check_time(1_600 + CLOCK_SKEW_SECS),
            Err(GrantError::Expired)
        );
        c.exp = c.iat;
        assert_eq!(c.check_time(1_000), Err(GrantError::InvalidLifetime));
        c.exp = c.iat + MAX_GRANT_LIFETIME_SECS + 1;
        assert_eq!(c.check_time(1_000), Err(GrantError::InvalidLifetime));
    }

    #[test]
    fn scopes() {
        let all = ServiceScope::all();
        let music = ServiceScope::only(["navidrome", "webdav", "navidrome"]);
        assert_eq!(music.ids(), ["navidrome", "webdav"]);
        assert!(all.allows("smb") && music.allows("webdav") && !music.allows("smb"));
        assert_eq!(music.narrow(None), Some(music.clone()));
        assert_eq!(music.narrow(Some(&all)), Some(music.clone()));
        assert_eq!(
            music.narrow(Some(&ServiceScope::only(["webdav"]))),
            Some(ServiceScope::only(["webdav"]))
        );
        assert_eq!(music.narrow(Some(&ServiceScope::only(["smb"]))), None);
        assert_eq!(
            all.narrow(Some(&ServiceScope::only(["smb"]))),
            Some(ServiceScope::only(["smb"]))
        );
        assert!(all.is_well_formed() && music.is_well_formed());
        assert!(!ServiceScope::only(Vec::<String>::new()).is_well_formed());
        assert!(!ServiceScope::only(["*", "smb"]).is_well_formed());
        assert!(!ServiceScope::only(["Bad Id"]).is_well_formed());
    }
}
