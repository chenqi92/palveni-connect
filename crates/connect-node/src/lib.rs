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
pub mod node;
pub mod services;

pub use config::{NodeConfig, ServiceConfig};
pub use node::{Node, NodeOptions, NodeStatus};
