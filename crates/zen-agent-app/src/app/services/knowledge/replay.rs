//! Private receipts for sources whose excerpts can survive in assistant text or a summary.
//! The public retrieval event contains counts only. No raw reference, query or excerpt
//! is needed to establish whether the original source is still in scope.
use super::KnowledgeService;
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendLocation, KnowledgePromptRetrievalPolicy,
    KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSourceId, SessionRecord,
};
use zen_agent_ports::TeamKnowledgeStorePort;

pub(super) fn source_receipt(
    scope: &KnowledgeRequestScope,
    backend: &KnowledgeBackendDescriptor,
    source: &KnowledgeSourceId,
) -> Result<String> {
    // Personal has a backend grant. Team grants are scoped to individual project sources.
    let project_source = scope.retrieval_owner().map(|_| source);
    receipt(scope, backend, project_source)
}

fn receipt(
    scope: &KnowledgeRequestScope,
    backend: &KnowledgeBackendDescriptor,
    source: Option<&KnowledgeSourceId>,
) -> Result<String> {
    let encoded = serde_json::to_vec(&(
        "knowledge-replay-v1",
        scope.session_id(),
        scope.workspace_id(),
        scope.authorization_root(),
        scope.cache_namespace(),
        backend,
        source,
    ))?;
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

impl KnowledgeService {
    /// Rebuild the set once per authorization check, never once per historical hit.
    pub(crate) async fn authorized_prompt_sources(
        &self,
        session: &SessionRecord,
        team: Option<&dyn TeamKnowledgeStorePort>,
    ) -> Result<BTreeSet<String>> {
        let runtime = self.deps.runtime.snapshot();
        let scope = self.replay_scope(session, &runtime).await?;
        let mut current = BTreeSet::new();
        for backend in runtime.registry.list_descriptors(&scope).await? {
            if !scope.allowed_backend_ids().contains(&backend.backend_id)
                || !backend.policy.enabled
                || backend.policy.prompt_retrieval != KnowledgePromptRetrievalPolicy::Automatic
            {
                continue;
            }
            if let KnowledgeBackendLocation::FilesystemRoot(path) = &backend.location {
                if !std::fs::canonicalize(path)?
                    .starts_with(std::fs::canonicalize(scope.authorization_root())?)
                {
                    continue;
                }
            }
            match scope.retrieval_owner() {
                Some(owner) => {
                    let project = owner
                        .project_id
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("replay.source_denied"))?;
                    let sources = team
                        .ok_or_else(|| anyhow::anyhow!("replay.source_denied"))?
                        .list_project_knowledge_sources(
                            project,
                            &owner.user_id,
                            &backend.backend_id,
                        )
                        .await?;
                    for source in sources {
                        current.insert(receipt(&scope, &backend, Some(&source))?);
                    }
                }
                None => {
                    current.insert(receipt(&scope, &backend, None)?);
                }
            }
        }
        Ok(current)
    }

    pub(super) async fn replay_scope(
        &self,
        session: &SessionRecord,
        runtime: &super::RuntimeKnowledgeDeps,
    ) -> Result<KnowledgeRequestScope> {
        const DENIED: &str = "replay.source_denied";
        let scope = self
            .resolve_scope_in(&session.session_id, KnowledgeRequestOrigin::Prompt, runtime)
            .await?;
        ensure!(
            scope.workspace_id().0 == session.workspace_id
                && scope.authorization_root() == session.authorization_root
                && scope.session_id() == Some(&session.session_id)
                && scope
                    .retrieval_owner()
                    .map(|owner| (owner.user_id, owner.project_id))
                    == (session.owner_id != zen_agent_domain::UserId::local_single_user())
                        .then_some((session.owner_id, session.project_id)),
            DENIED
        );
        Ok(scope)
    }
}
