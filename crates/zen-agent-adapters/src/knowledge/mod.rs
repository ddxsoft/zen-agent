mod config;
mod filesystem;
mod filesystem_rank;
mod filesystem_scan;
mod filesystem_terms;
mod registry;

pub use config::{
    load_knowledge_backend_configs, load_knowledge_backend_configs_with_dependencies,
    KnowledgeConfigLoadReport, KnowledgeConfigSourceEvidence,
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

mod zenkb;
pub use zenkb::{
    validate_zenkb_contract_version, ZenKbCapabilities, ZenKbCapabilityState, ZenKbCitation,
    ZenKbCollection, ZenKbCollectionPage, ZenKbCollectionState, ZenKbErrorCode, ZenKbErrorDetail,
    ZenKbErrorEnvelope, ZenKbLocator, ZenKbNeighbor, ZenKbRankingMethod, ZenKbResolveResponse,
    ZenKbSearchFilters, ZenKbSearchHit, ZenKbSearchRequest, ZenKbSearchResponse, ZenKbSearchStatus,
    ZenKbWarning,
};

pub use zenkb::{
    load_knowledge_credential_definitions, normalize_workbench_zenkb_endpoint, parse_zenkb_configs,
    validate_zenkb_endpoint, ParsedZenKbConfigs, ValidatedZenKbConfig, ZenKbProfileAuthorizations,
};

pub use zenkb::{
    ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever, ZenKbProbeTransport, ZenKbTransport,
};

mod team;
pub use team::TeamKnowledgeRegistry;
