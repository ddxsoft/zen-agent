#[path = "../stewardship.rs"]
mod legacy;

pub use legacy::*;

pub mod api;
pub mod diagnostics;
pub mod service;
pub mod snapshot;

pub mod workflow {
    pub mod follow_ups;
    pub mod goals;
    pub mod schedules;
    pub mod watch_triggers;
}
