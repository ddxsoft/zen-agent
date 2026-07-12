pub mod api;
pub mod diagnostics;
pub mod service;
pub mod skill_effectiveness;
pub mod snapshot;

pub mod workflow {
    pub mod experience;
    pub mod intent_routing;
    pub mod profile_projection;
    pub mod skill_candidate;
    pub mod skill_registry;
    pub mod skill_rollout;
    pub mod terminal_projection;
}
