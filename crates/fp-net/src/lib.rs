//! Sharing: device identity, discovery, pairing, wire protocol, transfer engine.
//!
//! See `node.rs` for the security model and `wire.rs` for the protocol.

pub mod awake;
pub mod discovery;
pub mod identity;
pub mod node;
pub mod paths;
pub mod selection;
pub mod sys;
pub mod tls;
pub mod wire;

pub use identity::KeyStore;
pub use node::{Fault, Node, NodeConfig, Trash, Tuning, DEFAULT_PORT};
pub use selection::Selection;
