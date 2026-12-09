//! Palveni Connect client: what an app links to reach home nodes.
//!
//! 1. Sign in with [`ControlApi`] and register the app install once with its
//!    own key ([`ControlApi::register_device`]).
//! 2. Open a [`Connector`] with the device key and the relay directory.
//! 3. Open a [`Tunnel`] to a node and either open raw streams or
//!    [`Tunnel::forward`] a service to a loopback port that the existing
//!    network code can use unchanged.
//!
//! [`lock`] covers the node lock: owner-held keys, device certificates and
//! locking a node without going through the control server.

pub mod control;
pub mod error;
pub mod lock;
mod netbind;
pub mod tunnel;

pub use control::ControlApi;
pub use error::ClientError;
pub use tunnel::{
    Connector, ConnectorOptions, Forward, IdleLimits, PathInfo, PathKind, ServiceEndpoint, Tunnel,
};
