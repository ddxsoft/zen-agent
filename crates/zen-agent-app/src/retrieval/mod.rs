// Retrieval runtime components share bounded stores with explicit test observers.
#![allow(dead_code)]
pub(crate) mod admission;
pub(crate) mod audit;
pub(crate) mod budget;
pub(crate) mod contract;
pub(crate) mod guard;
pub(crate) mod guard_actions;
pub(crate) mod knowledge_projection;
pub(crate) mod knowledge_references;
pub(crate) mod projection;
pub(crate) mod runtime;
pub(crate) mod snapshots;
