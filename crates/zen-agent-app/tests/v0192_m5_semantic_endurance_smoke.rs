#[path = "support/v0192_m5_semantic.rs"]
mod support;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::{execute_semantic_fold_for_test, SemanticAttemptRegistry};
use zen_agent_domain::{
    ChatCompletionRequest, SemanticFoldAttemptState, SemanticFoldFallbackReason,
    SemanticFoldPolicy, SemanticRouteIdentity,
};
use zen_agent_ports::{
    ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage, SemanticRenderPortOutcome,
    SemanticRenderPortResult, SemanticRendererPort,
};

use support::{config, fixture, SemanticTestStore, StoreMode, TestOutcome, TestRenderer};

#[tokio::test]
async fn one_hundred_successes_remain_bounded_monotonic_and_isolated() -> Result<()> {
    let (deterministic, rebuild, facts) = fixture()?;
    let renderer = TestRenderer::new(TestOutcome::Safe);
    let store = SemanticTestStore::new(StoreMode::Normal);
    let expected_frontier = deterministic.evidence.candidate_frontier;
    for ordinal in 0..100 {
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &store,
            None,
            "workspace-m5",
            &format!("success-{ordinal}"),
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(result.attempt_state, SemanticFoldAttemptState::Succeeded);
        assert_eq!(result.semantic_provider_call_count, 1);
        assert_eq!(result.selected_draft.base, deterministic.base);
        assert_eq!(
            result.selected_draft.checkpoint_delta,
            deterministic.checkpoint_delta
        );
        assert_eq!(
            result.selected_draft.evidence.candidate_frontier,
            expected_frontier
        );
        assert_eq!(
            result
                .selected_draft
                .candidate_messages
                .iter()
                .filter(|message| message.content == "current-user")
                .count(),
            1
        );
    }
    assert_eq!(renderer.calls.load(Ordering::SeqCst), 100);
    assert_eq!(store.semantic_writes.load(Ordering::SeqCst), 100);
    assert_eq!(store.non_semantic_writes.load(Ordering::SeqCst), 0);
    Ok(())
}

struct AlternatingFaultRenderer {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl SemanticRendererPort for AlternatingFaultRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        support::route()
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        _expected_route: &SemanticRouteIdentity,
        _attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        assert!(request.tools.is_empty());
        let ordinal = self.calls.fetch_add(1, Ordering::SeqCst);
        if ordinal % 2 == 1 {
            tokio::time::sleep(std::time::Duration::from_millis(
                SemanticFoldPolicy::v0192_canary().timeout_ms + 100,
            ))
            .await;
            unreachable!("timeout must cancel the renderer")
        }
        Ok(SemanticRenderPortResult {
            outcome: SemanticRenderPortOutcome::InvalidSchema,
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(1),
                output_tokens: Some(1),
                total_tokens: Some(2),
            }),
            latency_micros: 1,
        })
    }
}

#[tokio::test(start_paused = true)]
async fn one_hundred_alternating_faults_open_breaker_without_retry_amplification() -> Result<()> {
    let (deterministic, rebuild, facts) = fixture()?;
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = AlternatingFaultRenderer {
        calls: calls.clone(),
    };
    let store = SemanticTestStore::new(StoreMode::Normal);
    for ordinal in 0..100 {
        let result = execute_semantic_fold_for_test(
            &config(false),
            Some(&renderer),
            &store,
            None,
            "workspace-m5",
            &format!("fault-{ordinal}"),
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(result.selected_draft, deterministic);
        assert_eq!(result.attempt_state, SemanticFoldAttemptState::FellBack);
        assert!(matches!(
            result.fallback_reason,
            Some(
                SemanticFoldFallbackReason::InvalidSchema
                    | SemanticFoldFallbackReason::Timeout
                    | SemanticFoldFallbackReason::BreakerOpen
            )
        ));
        assert!(result.semantic_provider_call_count <= 1);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(store.semantic_writes.load(Ordering::SeqCst), 3);
    assert_eq!(store.non_semantic_writes.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.breaker().expect("open breaker").state,
        zen_agent_domain::SemanticFoldBreakerState::Open
    );
    Ok(())
}

#[tokio::test]
async fn one_hundred_killed_attempts_make_zero_calls_and_zero_store_writes() -> Result<()> {
    let (deterministic, rebuild, facts) = fixture()?;
    let renderer = TestRenderer::new(TestOutcome::Safe);
    let store = SemanticTestStore::new(StoreMode::Normal);
    for ordinal in 0..100 {
        let result = execute_semantic_fold_for_test(
            &config(true),
            Some(&renderer),
            &store,
            None,
            "workspace-m5",
            &format!("killed-{ordinal}"),
            &rebuild,
            deterministic.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(result.selected_draft, deterministic);
        assert_eq!(result.attempt_state, SemanticFoldAttemptState::NotEvaluated);
        assert_eq!(result.semantic_provider_call_count, 0);
    }
    assert_eq!(renderer.calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.semantic_writes.load(Ordering::SeqCst), 0);
    assert_eq!(store.non_semantic_writes.load(Ordering::SeqCst), 0);
    Ok(())
}
