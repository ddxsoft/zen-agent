//! ACP stdio bridge for Zen Agent.
pub mod approval_projection;
pub mod cancel;
pub mod config;
pub mod connection;
pub mod error;
pub mod map;
pub mod methods;
pub mod permission;
pub mod session_runtime;
pub mod supervisor;
pub mod tool_projection;
pub mod transport;
pub mod turn;
pub mod zen_client;
pub use connection::run_stdio;
