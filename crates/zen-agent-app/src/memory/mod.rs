pub mod api;
pub mod diagnostics;
pub mod privacy;
pub mod service;
pub mod snapshot;
pub mod semantic;

pub mod workflow {
    pub mod archivist;
    pub(crate) mod archivist_page;
    pub(crate) mod archivist_source;
    pub mod deposition;
    pub mod evidence_ingestion;
    pub mod importance;
    pub mod on_demand_recall;
    pub(crate) mod recall_execution;
    pub mod recall_fusion;
    pub mod recall_scoring;
    pub(crate) mod redaction;
    pub mod retrieval;
    pub mod write;
}
