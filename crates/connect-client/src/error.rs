//! Errors the client reports to the app.

use palveni_connect_proto::wire::RefusalCode;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Not signed in, or the session expired.
    #[error("sign-in required")]
    Unauthorized,
    #[error("not found")]
    NotFound,
    #[error("not allowed: {0}")]
    Forbidden(String),
    #[error("the control server answered {status} ({code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// The node refused a tunnel or a stream.
    #[error("the node refused ({code:?}): {message}")]
    Refused { code: RefusalCode, message: String },
    #[error("the tunnel closed: {0}")]
    Closed(String),
    #[error("timed out: {0}")]
    Timeout(&'static str),
    #[error("{0}")]
    Invalid(String),
    /// The loopback port asked for is taken by another program.
    #[error("port {0} is already in use")]
    PortInUse(u16),
    /// A node's short code (its first 8 symbols) was typed on another
    /// network than the node's: type the full code the node shows, or add
    /// the node with an enrollment key (`different_network`).
    #[error("{0}")]
    DifferentNetwork(String),
    /// The node's code already added it to another account. If that was not
    /// the person typing it, someone else got there first: the node's
    /// identity should be reset on the node, and the node enrolled again
    /// (`code_used`).
    #[error("{0}")]
    CodeUsed(String),
    #[error("network error: {0}")]
    Transport(String),
}

impl ClientError {
    pub(crate) fn transport(error: impl std::fmt::Display) -> Self {
        Self::Transport(error.to_string())
    }

    /// Whether retrying later may succeed without the user doing anything.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Transport(_) | Self::Timeout(_) | Self::Closed(_) => true,
            Self::Refused { code, .. } => matches!(
                code,
                RefusalCode::DirectPathRequired | RefusalCode::TargetUnreachable
            ),
            Self::Api { status, .. } => *status >= 500,
            _ => false,
        }
    }
}
