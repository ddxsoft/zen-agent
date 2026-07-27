mod filesystem;
mod filesystem_rank;
mod filesystem_scan;
mod registry;

pub use filesystem::{filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever};
pub use registry::{
    filesystem_knowledge_registration, EmptyKnowledgeBackendRegistry, KnowledgeBackendRegistration,
    StaticKnowledgeBackendRegistry,
};
