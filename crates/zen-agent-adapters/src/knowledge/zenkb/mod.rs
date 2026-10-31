mod config;
mod contracts;
pub use contracts::validate_contract_version as validate_zenkb_contract_version;
pub use contracts::*;

pub use config::{
    load_knowledge_credential_definitions, parse_zenkb_configs,
    validate_endpoint as validate_zenkb_endpoint, ParsedZenKbConfigs, ValidatedZenKbConfig,
    ZenKbProfileAuthorizations,
};

mod checker;
mod transport;
pub use checker::ZenKbKnowledgeBackendChecker;
pub use transport::ZenKbTransport;

use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use zen_agent_domain::{
    KnowledgeBackendCapabilities, KnowledgeBackendFailureKind, KnowledgeBackendId,
    KnowledgeRequestScope,
};
use zen_agent_ports::{CredentialPoolPort, ExternalSourceTrustPolicyStorePort};

pub struct ZenKbKnowledgeRetriever {
    pub(crate) config: Arc<ValidatedZenKbConfig>,
    pub(crate) authorization_root: PathBuf,
    pub(crate) transport: ZenKbTransport,
}
impl ZenKbKnowledgeRetriever {
    pub fn new(
        config: Arc<ValidatedZenKbConfig>,
        authorization_root: PathBuf,
        credentials: Arc<dyn CredentialPoolPort>,
        trust_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Result<Self> {
        let authorization_root = validated_root(authorization_root)?;
        let transport = ZenKbTransport::new(config.clone(), credentials, trust_store)?;
        Ok(Self {
            config,
            authorization_root,
            transport,
        })
    }
    pub async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        KnowledgeBackendCapabilities::new(
            true,
            true,
            true,
            false,
            true,
            false,
            true,
            self.config.max_query_bytes,
            self.config.max_top_k,
            self.config.max_result_count,
            self.config.max_result_bytes,
        )
    }
}
fn validated_root(root: PathBuf) -> Result<PathBuf> {
    let root = std::fs::canonicalize(root)
        .map_err(|_| transport::failure(KnowledgeBackendFailureKind::ScopeDenied))?;
    if !root.is_dir() {
        return Err(transport::failure(KnowledgeBackendFailureKind::ScopeDenied));
    }
    Ok(root)
}
pub(crate) fn validate_scope(
    config: &ValidatedZenKbConfig,
    root: &Path,
    scope: &KnowledgeRequestScope,
    backend_id: &KnowledgeBackendId,
) -> Result<()> {
    if backend_id != &config.backend_id
        || !scope.allowed_backend_ids().contains(backend_id)
        || std::fs::canonicalize(scope.authorization_root())
            .ok()
            .as_deref()
            != Some(root)
    {
        return Err(transport::failure(KnowledgeBackendFailureKind::ScopeDenied));
    }
    Ok(())
}
