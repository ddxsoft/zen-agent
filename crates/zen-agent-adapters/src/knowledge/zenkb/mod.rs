mod config;
mod contracts;
pub use contracts::validate_contract_version as validate_zenkb_contract_version;
pub use contracts::*;

pub use config::{
    load_knowledge_credential_definitions, normalize_workbench_zenkb_endpoint, parse_zenkb_configs,
    validate_endpoint as validate_zenkb_endpoint, ParsedZenKbConfigs, ValidatedZenKbConfig,
    ZenKbProfileAuthorizations,
};

mod checker;
mod transport;
pub use checker::ZenKbKnowledgeBackendChecker;
pub use transport::{ZenKbProbeTransport, ZenKbTransport};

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
    pub(crate) bindings: bindings::ZenKbBindingStore,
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
            bindings: bindings::ZenKbBindingStore::default(),
        })
    }
    pub async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        // Current permission readiness without reading a secret, DNS or HTTP.
        self.transport
            .check_authorization(transport::RequestBudget::new(
                time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
            )?)
            .await?;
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
    let canonical_scope = std::fs::canonicalize(scope.authorization_root()).ok();
    let root_allowed = canonical_scope
        .as_deref()
        .is_some_and(|candidate| candidate == root || candidate.starts_with(root));
    if backend_id != &config.backend_id
        || !scope.allowed_backend_ids().contains(backend_id)
        || !root_allowed
    {
        return Err(transport::failure(KnowledgeBackendFailureKind::ScopeDenied));
    }
    Ok(())
}

mod bindings;

mod mapping;

impl ZenKbKnowledgeRetriever {
    pub async fn search(
        &self,
        query: zen_agent_domain::KnowledgeQuery,
    ) -> Result<zen_agent_domain::KnowledgeSearchResult> {
        use transport::{failure, RequestBudget};
        use zen_agent_domain::KnowledgeBackendFailureKind as Kind;
        validate_scope(
            &self.config,
            &self.authorization_root,
            &query.scope,
            &self.config.backend_id,
        )?;
        if !self.config.policy.enabled
            || query
                .backend_ids
                .iter()
                .any(|id| id != &self.config.backend_id)
            || query.text.as_str().len() > self.config.max_query_bytes
            || query.top_k == 0
            || query.top_k > self.config.max_top_k
            || query.top_k > 20
            || query.token_budget == 0
            || query.token_budget > 8192
        {
            return Err(failure(Kind::ScopeDenied));
        }
        if !query.metadata_filter.is_empty() {
            return Err(failure(Kind::UnsupportedFilter));
        }
        let collection_ids = if query.source_ids.is_empty() {
            self.config.collection_ids.clone()
        } else {
            let mut ids = std::collections::BTreeSet::new();
            for source in &query.source_ids {
                let id = uuid::Uuid::parse_str(source.as_str())
                    .map_err(|_| failure(Kind::ScopeDenied))?;
                if !self.config.collection_ids.contains(&id) || !ids.insert(id) {
                    return Err(failure(Kind::ScopeDenied));
                }
            }
            ids.into_iter().collect()
        };
        let budget = RequestBudget::new(query.deadline)?;
        let caps = self.transport.capabilities_in(budget).await?;
        if query.text.as_str().len() as u64 > caps.limits["query_bytes"]
            || query.top_k as u64 > caps.limits["max_top_k"]
        {
            return Err(failure(Kind::ScopeDenied));
        }
        let body = ZenKbSearchRequest {
            query: query.text.as_str().into(),
            collection_ids: collection_ids.clone(),
            top_k: query.top_k,
            text_budget_bytes: self
                .config
                .max_result_bytes
                .min(caps.limits["search_text_bytes"] as usize),
            deadline_ms: 1,
            filters: None,
            allow_degraded: self.config.allow_degraded,
        };
        let response = self.transport.search_in(body, &caps, budget).await?;
        if response.hits.len() > query.top_k {
            return Err(failure(Kind::InvalidResponse));
        }
        budget.remaining()?;
        let mut limits = (*self.config).clone();
        limits.collection_ids = collection_ids;
        limits.max_result_count = limits.max_result_count.min(query.top_k);
        limits.max_result_bytes = limits
            .max_result_bytes
            .min(caps.limits["search_response_bytes"] as usize);
        let mapped = mapping::map_search_scoped(
            &limits,
            response,
            &self.bindings,
            time::OffsetDateTime::now_utc(),
            &query.scope.cache_namespace(),
        )?;
        budget.remaining()?;
        Ok(mapped)
    }
}

#[async_trait::async_trait]
impl zen_agent_ports::KnowledgeRetrieverPort for ZenKbKnowledgeRetriever {
    fn supports_source_scope(&self) -> bool {
        true
    }
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        ZenKbKnowledgeRetriever::capabilities(self).await
    }
    async fn search(
        &self,
        query: zen_agent_domain::KnowledgeQuery,
    ) -> Result<zen_agent_domain::KnowledgeSearchResult> {
        ZenKbKnowledgeRetriever::search(self, query).await
    }
    async fn fetch(
        &self,
        reference: zen_agent_domain::KnowledgeReference,
    ) -> Result<Option<zen_agent_domain::KnowledgeDocument>> {
        self.fetch_with_request(zen_agent_ports::KnowledgeFetchRequest {
            scope: None,
            reference,
            deadline: time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
        })
        .await
    }
    async fn fetch_with_request(
        &self,
        request: zen_agent_ports::KnowledgeFetchRequest,
    ) -> Result<Option<zen_agent_domain::KnowledgeDocument>> {
        if !self.config.policy.enabled {
            return Err(transport::failure(KnowledgeBackendFailureKind::ScopeDenied));
        }
        if let Some(scope) = &request.scope {
            validate_scope(
                &self.config,
                &self.authorization_root,
                scope,
                &self.config.backend_id,
            )?;
        }
        let budget = transport::RequestBudget::new(request.deadline)?;
        let binding = self.bindings.lookup_scoped(
            &request
                .scope
                .as_ref()
                .map(KnowledgeRequestScope::cache_namespace)
                .unwrap_or_default(),
            &request.reference,
            time::OffsetDateTime::now_utc(),
        )?;
        let caps = self.transport.capabilities_in(budget).await?;
        let Some(response) = self
            .transport
            .resolve_in(&binding.citation.reference, &caps, budget)
            .await?
        else {
            return Ok(None);
        };
        budget.remaining()?;
        let document = mapping::validate_resolved(&request.reference, &binding, response)?;
        budget.remaining()?;
        Ok(Some(document))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use uuid::Uuid;
    use zen_agent_domain::{
        CredentialReference, ExternalSourceTrustPolicyId, KnowledgeBackendPolicy,
        KnowledgeBackendSourceScope, KnowledgePromptRetrievalPolicy, KnowledgeTitle,
    };

    #[test]
    fn validate_scope_allows_per_session_subdirectory_and_rejects_sibling_escape() {
        let base = std::env::temp_dir().join(format!("zenkb-scope-{}", Uuid::new_v4()));
        let workspace_root = base.join("workspaces");
        let session_dir = workspace_root.join("sessions").join("sess-1");
        let sibling_evil = base.join("workspaces-evil");
        std::fs::create_dir_all(&session_dir).unwrap();
        std::fs::create_dir_all(&sibling_evil).unwrap();

        let backend_id = KnowledgeBackendId::new("zenkb.team").unwrap();
        let config = ValidatedZenKbConfig {
            backend_id: backend_id.clone(),
            display_name: KnowledgeTitle::new("Team KB").unwrap(),
            endpoint: url::Url::parse("https://kb.example.com").unwrap(),
            expected_instance_id: Uuid::new_v4(),
            allowed_addresses: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
            collection_ids: vec![Uuid::new_v4()],
            credential_ref: CredentialReference::new("credential.kb.team").unwrap(),
            credential_env: "ZENKB_TEST_TOKEN".into(),
            trust_policy_ref: ExternalSourceTrustPolicyId(Uuid::new_v4()),
            policy: KnowledgeBackendPolicy {
                enabled: true,
                required: false,
                prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
            },
            allow_network: true,
            allow_local_process: false,
            allow_degraded: false,
            allow_protected_secret: false,
            allow_unauthenticated_workbench: false,
            max_query_bytes: 512,
            max_top_k: 5,
            max_result_count: 5,
            max_result_bytes: 4096,
            source_scope: KnowledgeBackendSourceScope::Workspace,
        };
        let canonical_root = std::fs::canonicalize(&workspace_root).unwrap();
        let owner = zen_agent_domain::RetrievalOwner {
            user_id: zen_agent_domain::UserId(Uuid::new_v4()),
            project_id: Some(zen_agent_domain::ProjectId(Uuid::new_v4())),
            workspace_id: "ws-1".into(),
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            task_id: Uuid::new_v4().to_string(),
            turn_id: Uuid::new_v4().to_string(),
            authorization_digest: "digest".into(),
        };

        let session_scope = KnowledgeRequestScope::from_team_context(
            owner.clone(),
            session_dir,
            vec![backend_id.clone()],
        )
        .unwrap();
        assert!(validate_scope(&config, &canonical_root, &session_scope, &backend_id).is_ok());

        let exact_scope = KnowledgeRequestScope::from_team_context(
            owner.clone(),
            workspace_root,
            vec![backend_id.clone()],
        )
        .unwrap();
        assert!(validate_scope(&config, &canonical_root, &exact_scope, &backend_id).is_ok());

        let sibling_scope =
            KnowledgeRequestScope::from_team_context(owner, sibling_evil, vec![backend_id.clone()])
                .unwrap();
        assert!(validate_scope(&config, &canonical_root, &sibling_scope, &backend_id).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}
