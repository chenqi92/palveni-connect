//! Sign-in tickets from trusted identity providers.
//!
//! An app that already has an account with another service of the same
//! operator (for example primuse-ai) asks that service for a short-lived
//! ticket and hands it to the control server, which verifies it offline with
//! the provider's public key and signs the person in. Tickets are compact
//! JWS (JWT) tokens signed with Ed25519 (`alg: EdDSA`):
//!
//! `base64url(header) . base64url(payload) . base64url(signature)`
//!
//! The signature covers the ASCII bytes of the first two parts.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::grant::CLOCK_SKEW_SECS;
use crate::identity::{EndpointKey, SecretIdentity};

const MAX_TICKET_LEN: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TicketError {
    #[error("the ticket is malformed")]
    Malformed,
    #[error("the ticket is not signed with EdDSA")]
    UnsupportedAlgorithm,
    #[error("the ticket signature does not verify")]
    BadSignature,
    #[error("the ticket was issued by someone else")]
    WrongIssuer,
    #[error("the ticket is meant for another service")]
    WrongAudience,
    #[error("the ticket lifetime is invalid")]
    InvalidLifetime,
    #[error("the ticket is not valid yet")]
    NotYetValid,
    #[error("the ticket has expired")]
    Expired,
    #[error("cannot encode the ticket: {0}")]
    Encode(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Header {
    alg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    typ: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kid: Option<String>,
}

/// What a ticket says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaims {
    pub iss: String,
    pub aud: String,
    /// The provider's stable id for the person.
    pub sub: String,
    pub iat: u64,
    pub exp: u64,
    /// Unique per ticket; the control server accepts each ticket once.
    pub jti: String,
    /// Provider-specific labels, recorded as they come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<i64>,
    /// Whether the issuer grants this person the data relay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<bool>,
}

impl TicketClaims {
    /// Signs the claims as a ticket (providers, and tests).
    pub fn sign(&self, key: &SecretIdentity, kid: Option<&str>) -> Result<String, TicketError> {
        let header = Header {
            alg: "EdDSA".to_owned(),
            typ: Some("JWT".to_owned()),
            kid: kid.map(str::to_owned),
        };
        let encode = |json: serde_json::Result<Vec<u8>>| {
            json.map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
                .map_err(|e| TicketError::Encode(e.to_string()))
        };
        let signing_input = format!(
            "{}.{}",
            encode(serde_json::to_vec(&header))?,
            encode(serde_json::to_vec(self))?
        );
        let signature = key.sign(signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }
}

/// What the verifier expects of a provider's tickets.
#[derive(Debug, Clone, Copy)]
pub struct TicketRules<'a> {
    pub key: &'a EndpointKey,
    pub issuer: &'a str,
    pub audience: &'a str,
    /// Tickets claiming a longer lifetime are refused.
    pub max_lifetime_secs: u64,
}

/// Verifies a ticket and returns its claims.
pub fn verify_ticket(
    token: &str,
    rules: &TicketRules<'_>,
    now: u64,
) -> Result<TicketClaims, TicketError> {
    if token.len() > MAX_TICKET_LEN {
        return Err(TicketError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(TicketError::Malformed);
    };
    let decode = |part: &str| {
        URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|_| TicketError::Malformed)
    };
    let parsed: Header =
        serde_json::from_slice(&decode(header)?).map_err(|_| TicketError::Malformed)?;
    if parsed.alg != "EdDSA" {
        return Err(TicketError::UnsupportedAlgorithm);
    }
    let signing_input = &token[..header.len() + 1 + payload.len()];
    rules
        .key
        .verify(signing_input.as_bytes(), &decode(signature)?)
        .map_err(|_| TicketError::BadSignature)?;
    let claims: TicketClaims =
        serde_json::from_slice(&decode(payload)?).map_err(|_| TicketError::Malformed)?;
    if claims.iss != rules.issuer {
        return Err(TicketError::WrongIssuer);
    }
    if claims.aud != rules.audience {
        return Err(TicketError::WrongAudience);
    }
    if claims.sub.is_empty()
        || claims.sub.len() > 256
        || claims.jti.is_empty()
        || claims.jti.len() > 128
    {
        return Err(TicketError::Malformed);
    }
    if claims.exp <= claims.iat || claims.exp - claims.iat > rules.max_lifetime_secs {
        return Err(TicketError::InvalidLifetime);
    }
    if claims.iat > now.saturating_add(CLOCK_SKEW_SECS) {
        return Err(TicketError::NotYetValid);
    }
    if now >= claims.exp.saturating_add(CLOCK_SKEW_SECS) {
        return Err(TicketError::Expired);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(now: u64) -> TicketClaims {
        TicketClaims {
            iss: "primuse-ai".into(),
            aud: "palveni-connect".into(),
            sub: "8d1c0f7e-account".into(),
            iat: now,
            exp: now + 300,
            jti: "abc123".into(),
            app: Some("primuse".into()),
            plan: Some("plus".into()),
            tier: Some(100),
            relay: Some(true),
        }
    }

    #[test]
    fn tickets_verify_and_bind_issuer_audience_and_time() {
        let provider = SecretIdentity::from_secret_bytes(&[3; 32]);
        let stranger = SecretIdentity::from_secret_bytes(&[4; 32]);
        let key = provider.public();
        let rules = TicketRules {
            key: &key,
            issuer: "primuse-ai",
            audience: "palveni-connect",
            max_lifetime_secs: 600,
        };
        let now = 1_800_000_000;
        let token = claims(now).sign(&provider, Some("1")).unwrap();
        assert_eq!(
            verify_ticket(&token, &rules, now + 10).unwrap(),
            claims(now)
        );

        let forged = claims(now).sign(&stranger, Some("1")).unwrap();
        assert_eq!(
            verify_ticket(&forged, &rules, now),
            Err(TicketError::BadSignature)
        );
        assert_eq!(
            verify_ticket(&token, &rules, now + 400),
            Err(TicketError::Expired)
        );
        let other_audience = TicketRules {
            audience: "someone-else",
            ..rules
        };
        assert_eq!(
            verify_ticket(&token, &other_audience, now),
            Err(TicketError::WrongAudience)
        );
        let mut long = claims(now);
        long.exp = now + 3_600;
        let long = long.sign(&provider, None).unwrap();
        assert_eq!(
            verify_ticket(&long, &rules, now),
            Err(TicketError::InvalidLifetime)
        );

        // "alg": "none" and tampered payloads are refused.
        let mut pieces: Vec<&str> = token.split('.').collect();
        let none = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        pieces[0] = &none;
        assert_eq!(
            verify_ticket(&pieces.join("."), &rules, now),
            Err(TicketError::UnsupportedAlgorithm)
        );
        let mut tampered = claims(now);
        tampered.sub = "someone else".into();
        let tampered_payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&tampered).unwrap());
        let parts: Vec<&str> = token.split('.').collect();
        let spliced = format!("{}.{}.{}", parts[0], tampered_payload, parts[2]);
        assert_eq!(
            verify_ticket(&spliced, &rules, now),
            Err(TicketError::BadSignature)
        );
    }
}
