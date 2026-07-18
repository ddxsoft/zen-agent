//! ACP stdio bridge for Zen Agent.
pub mod config;
pub mod connection;
pub mod error;
pub mod methods;
pub use connection::run_stdio;
