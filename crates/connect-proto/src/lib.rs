//! Palveni Connect wire formats.
//!
//! Shared by the control server, home nodes and the client apps. The client
//! apps link this crate, so it carries no networking stack of its own.
//!
//! Three parties trust each other in a fixed way:
//!
//! * The **control server** knows accounts, devices and shares. It signs a
//!   short-lived [`grant`] that lets one client device reach some services of
//!   one home node.
//! * A **home node** pins the server key when it enrolls. It admits a tunnel
//!   only when the grant verifies offline, names this node, and names the
//!   client key that the QUIC handshake has just authenticated.
//! * A **relay** forwards ciphertext between endpoints. It never sees grants
//!   or payloads, only endpoint keys proven by its own handshake.

pub mod api;
pub mod cert;
pub mod enroll_code;
pub mod family;
pub mod grant;
pub mod identity;
pub mod lock;
pub mod proof;
pub mod routing;
pub mod ticket;
pub mod time;
pub mod wire;

pub use grant::{GrantClaims, GrantError, ServiceScope, verify_grant};
pub use identity::{EndpointKey, IdentityError, SecretIdentity, write_private_file};

/// Service identifiers are chosen by the node owner and appear in grants.
///
/// Lowercase ASCII letters, digits, `-` and `_`, starting with a letter or
/// digit, at most 32 characters.
pub fn is_valid_service_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || *b == b'-' || *b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_ids() {
        for ok in ["navidrome", "smb", "web-dav", "jellyfin_8096", "0"] {
            assert!(is_valid_service_id(ok), "{ok}");
        }
        for bad in ["", "-x", "Navidrome", "a b", "*", "x".repeat(33).as_str()] {
            assert!(!is_valid_service_id(bad), "{bad}");
        }
    }
}
