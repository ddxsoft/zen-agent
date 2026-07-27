use std::path::PathBuf;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendCapabilities, KnowledgeBackendDescriptor,
    KnowledgeBackendLocation, KnowledgeBackendSourceScope, KnowledgeDocument, KnowledgeQuery,
    KnowledgeReasonCode, KnowledgeReasonMessage, KnowledgeReference, KnowledgeSearchDiagnostics,
    KnowledgeSearchResult, KnowledgeSearchState,
};
use zen_agent_ports::KnowledgeRetrieverPort;

use super::{
    filesystem_rank::rank_filesystem_chunks,
    filesystem_scan::{discover_files, extract_chunks, TokioFilesystemContentReader},
};

const CONFIGURATION_REJECTED: &str = "filesystem knowledge backend configuration rejected";
const SCOPE_REJECTED: &str = "filesystem knowledge scope rejected";
const SCAN_OMITTED: &str = "filesystem knowledge scan omitted entries";

#[derive(Clone)]
pub struct FilesystemKnowledgeRetriever {
    descriptor: KnowledgeBackendDescriptor,
    authorization_root: PathBuf,
    backend_root: PathBuf,
}

pub fn filesystem_knowledge_capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, false, true, true, true, 4_096, 50, 50, 262_144,
    )
    .expect("filesystem capability constants are valid")
}

impl FilesystemKnowledgeRetriever {
    pub fn new(
        descriptor: KnowledgeBackendDescriptor,
        authorization_root: PathBuf,
    ) -> Result<Self> {
        let configured_root = match &descriptor.location {
            KnowledgeBackendLocation::FilesystemRoot(root) => root,
            KnowledgeBackendLocation::Endpoint(_) => return Err(configuration_error()),
        };
        if descriptor.adapter_kind != KnowledgeAdapterKind::new("filesystem").expect("valid kind")
            || descriptor.source_scope != KnowledgeBackendSourceScope::Workspace
            || !descriptor.credential_refs.is_empty()
            || descriptor.trust_policy_id.is_some()
            || descriptor.access_policy.allow_network
            || descriptor.access_policy.allow_local_process
            || descriptor.capabilities != filesystem_knowledge_capabilities()
        {
            return Err(configuration_error());
        }

        let authorization_root =
            std::fs::canonicalize(authorization_root).map_err(|_| configuration_error())?;
        let backend_root =
            std::fs::canonicalize(configured_root).map_err(|_| configuration_error())?;
        if !authorization_root.is_dir()
            || !backend_root.is_dir()
            || !backend_root.starts_with(&authorization_root)
        {
            return Err(configuration_error());
        }

        Ok(Self {
            descriptor,
            authorization_root,
            backend_root,
        })
    }

    fn validate_query_scope(&self, query: &KnowledgeQuery) -> Result<()> {
        let request_root =
            std::fs::canonicalize(query.scope.authorization_root()).map_err(|_| scope_error())?;
        if request_root != self.authorization_root
            || !query
                .scope
                .allowed_backend_ids()
                .contains(&self.descriptor.backend_id)
            || query
                .backend_ids
                .iter()
                .any(|backend_id| backend_id != &self.descriptor.backend_id)
        {
            return Err(scope_error());
        }
        Ok(())
    }
}

fn configuration_error() -> anyhow::Error {
    anyhow!(CONFIGURATION_REJECTED)
}

fn scope_error() -> anyhow::Error {
    anyhow!(SCOPE_REJECTED)
}

fn timeout_result() -> Result<KnowledgeSearchResult> {
    KnowledgeSearchResult::new(
        Vec::new(),
        KnowledgeSearchDiagnostics {
            state: KnowledgeSearchState::Timeout,
            reason_code: KnowledgeReasonCode::BackendTimeout,
            message: None,
            candidate_count: 0,
            returned_count: 0,
            truncated: false,
        },
    )
}

#[async_trait]
impl KnowledgeRetrieverPort for FilesystemKnowledgeRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(filesystem_knowledge_capabilities())
    }

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.validate_query_scope(&query)?;
        if query.deadline <= OffsetDateTime::now_utc() {
            return timeout_result();
        }
        let report =
            discover_files(&self.authorization_root, &self.backend_root, query.deadline).await;
        if report.timed_out {
            return timeout_result();
        }
        let extraction = extract_chunks(
            self.descriptor.backend_id.as_str(),
            &report,
            query.deadline,
            &TokioFilesystemContentReader,
        )
        .await;
        if extraction.timed_out {
            return timeout_result();
        }
        let ranked = rank_filesystem_chunks(&self.descriptor, extraction.chunks, &query);
        let omitted = report.omission_count > 0 || extraction.omission_count > 0;
        let (state, reason_code, message) = if omitted {
            (
                KnowledgeSearchState::Degraded,
                KnowledgeReasonCode::SearchDegraded,
                Some(KnowledgeReasonMessage::new(SCAN_OMITTED)?),
            )
        } else if ranked.hits.is_empty() {
            (
                KnowledgeSearchState::ZeroMatch,
                KnowledgeReasonCode::SearchZeroMatch,
                None,
            )
        } else {
            (
                KnowledgeSearchState::Ready,
                KnowledgeReasonCode::SearchReady,
                None,
            )
        };
        let returned_count = ranked.hits.len();
        KnowledgeSearchResult::new(
            ranked.hits,
            KnowledgeSearchDiagnostics {
                state,
                reason_code,
                message,
                candidate_count: ranked.candidate_count,
                returned_count,
                truncated: report.truncated || extraction.truncated || ranked.truncated,
            },
        )
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}
