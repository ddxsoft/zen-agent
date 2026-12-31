use super::*;
use std::time::Duration;
use zen_agent_app::KnowledgePromptRetrievalOverrides;
use zen_agent_domain::{KnowledgeRequestScope, KnowledgeStaticValidationError};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
};

const LIMIT_MS: i64 = 100;

// Block only this test's current-thread runtime. Tokio polls the inner future
// before the timer, so both operations can return Ready in a single late poll.
struct LateResponse(KnowledgeSearchResult);

#[async_trait]
impl KnowledgeRetrieverPort for LateResponse {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        let remaining = (query.deadline - OffsetDateTime::now_utc())
            .try_into()
            .unwrap_or(Duration::ZERO);
        std::thread::sleep(remaining + Duration::from_millis(1));
        Ok(self.0.clone())
    }

    async fn fetch(&self, _: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

struct LateLookup(StaticKnowledgeBackendRegistry);

#[async_trait]
impl KnowledgeBackendRegistryPort for LateLookup {
    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        self.0.list_descriptors(scope).await
    }

    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        self.0.inspect_descriptor(scope, id).await
    }

    async fn resolve_workspace_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        self.0.resolve_workspace_descriptors(scope).await
    }

    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        std::thread::sleep(Duration::from_millis(LIMIT_MS as u64 + 1));
        self.0.resolve_retriever(scope, id).await
    }

    async fn static_validation_errors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        self.0.static_validation_errors(scope).await
    }
}

async fn check_timeout(deps: RuntimeKnowledgeDeps) -> Result<KnowledgeRetrievalCompletedPayload> {
    let deps = deps.with_prompt_retrieval_overrides(KnowledgePromptRetrievalOverrides {
        timeout_ms: Some(LIMIT_MS),
        score_threshold: Some(0.95),
        top_k: None,
        include_citations: None,
    });
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_memory_aware_with_max_context_units(Some(100_000))
        .await?;
    submit(&app, "setup", true).await
}

async fn late_response(mut result: KnowledgeSearchResult) -> Result<()> {
    let seen = Arc::default();
    result.diagnostics.backend_request_id = Some("request-1".into());
    let backend = registration(true, 4096, Arc::new(LateResponse(result)), &seen);
    let payload = check_timeout(deps(vec![backend])?).await?;
    assert_eq!(seen.inputs.lock().unwrap().len(), 1);
    assert_eq!(payload.timeout_backend_count, 1);
    assert_eq!(payload.zero_match_backend_count, 0);
    assert_eq!(payload.selected_hit_count, 0);
    assert_eq!(
        payload.backend_diagnostics[0].backend_request_id.as_deref(),
        Some("request-1")
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn late_zero_match_cannot_satisfy_required_source() -> Result<()> {
    late_response(KnowledgeSearchResult::new(
        vec![],
        KnowledgeSearchDiagnostics {
            backend_request_id: None,
            state: KnowledgeSearchState::ZeroMatch,
            reason_code: KnowledgeReasonCode::SearchZeroMatch,
            message: None,
            candidate_count: 0,
            returned_count: 0,
            truncated: false,
        },
    )?)
    .await
}

#[tokio::test(flavor = "current_thread")]
async fn late_low_score_hit_cannot_satisfy_required_source() -> Result<()> {
    late_response(result_with_excerpt("REQUIRED_FIXTURE")).await
}

#[tokio::test(flavor = "current_thread")]
async fn late_lookup_must_not_start_another_request() -> Result<()> {
    let seen = Arc::default();
    let backend = registration(true, 4096, Arc::new(FailingRetriever), &seen);
    let id = backend.descriptor.backend_id.clone();
    let registry = Arc::new(LateLookup(StaticKnowledgeBackendRegistry::new(
        vec![backend],
        vec![],
    )));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowTrusted),
    ));
    let payload = check_timeout(RuntimeKnowledgeDeps::new(registry, coordinator, [id])?).await?;
    assert!(seen.inputs.lock().unwrap().is_empty(), "late backend call");
    assert_eq!(payload.timeout_backend_count, 1);
    Ok(())
}
