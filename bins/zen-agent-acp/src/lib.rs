//! ACP stdio bridge for Zen Agent.
pub mod config;
pub mod connection;
pub mod error;
pub mod methods;
pub mod session_runtime;
pub use connection::run_stdio;
