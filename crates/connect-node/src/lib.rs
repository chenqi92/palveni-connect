//! Palveni Connect home node.
//!
//! Runs next to the services it exposes (on a NAS, a home server or in a
//! container). It enrolls into its owner's account once, then tells the
//! control server its home relay (never its network addresses) and serves
//! tunnels from the owner's apps and from people the owner shared it with.

pub mod config;
pub mod control;
pub mod enroll;
pub mod lock;
pub mod netinfo;
pub mod node;
pub mod services;

#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
pub mod logs;
#[cfg(feature = "host")]
pub mod probe;
#[cfg(feature = "host")]
pub mod update;

#[cfg(feature = "cli")]
pub mod api;
#[cfg(feature = "cli")]
pub mod autostart;
#[cfg(feature = "cli")]
pub mod console;
#[cfg(feature = "cli")]
pub mod desktop;
#[cfg(feature = "cli")]
pub mod local;
#[cfg(feature = "cli")]
pub mod web;
#[cfg(feature = "cli")]
pub mod webserver;

pub use config::{NodeConfig, ServiceConfig};
pub use node::{NetworkSummary, Node, NodeOptions, NodeStatus, RelayLatency};

pub(crate) fn unix_now_secs() -> u64 {
    palveni_connect_proto::time::unix_now()
}
