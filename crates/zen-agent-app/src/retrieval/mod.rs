// Retrieval runtime components share bounded stores with explicit test observers.
#![allow(dead_code)]
pub(crate) mod admission;
pub(crate) mod audit;
pub(crate) mod budget;
mod cache;
pub(crate) mod contract;
mod feedback_tools;
pub(crate) mod guard;
pub(crate) mod guard_actions;
pub(crate) mod knowledge_projection;
pub(crate) mod knowledge_references;
mod knowledge_tracking;
pub(crate) mod projection;
pub(crate) mod research_dispatch;
pub(crate) mod research_evidence;
pub(crate) mod research_grant;
pub(crate) mod research_run;
pub(crate) mod runtime;
pub(crate) mod snapshots;
mod search_routing;
