mod config;
mod filesystem;
mod filesystem_rank;
mod filesystem_scan;
mod filesystem_terms;
mod registry;

pub use config::{
    load_knowledge_backend_configs, KnowledgeConfigLoadReport, KnowledgeConfigSourceEvidence,
};
pub use filesystem::{
    filesystem_knowledge_capabilities, FilesystemKnowledgeBackendChecker,
    FilesystemKnowledgeRetriever,
};
pub use registry::{
    filesystem_knowledge_registration, EmptyKnowledgeBackendRegistry,
    KnowledgeBackendCheckRegistration, KnowledgeBackendRegistration, StaticKnowledgeBackendChecker,
    StaticKnowledgeBackendRegistry,
};
