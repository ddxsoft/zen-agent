pub mod api;
pub mod diagnostics;
pub mod service;
pub mod snapshot;

pub mod workflow {
    pub mod archivist;
    pub mod deposition;
    pub mod evidence_ingestion;
    pub mod on_demand_recall;
    pub mod retrieval;
    pub mod write;
}
