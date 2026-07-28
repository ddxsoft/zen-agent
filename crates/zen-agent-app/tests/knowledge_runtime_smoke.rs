use std::sync::Arc;

use zen_agent_adapters::EmptyKnowledgeBackendRegistry;
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier,
    RuntimeKnowledgeDeps, RuntimeTestBuilder,
};
use zen_agent_domain::{KnowledgeBackendDescriptor, KnowledgeHit};

struct AllowKnowledgeHits;

impl KnowledgeHitPolicy for AllowKnowledgeHits {
    fn evaluate(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        _hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Unverified,
        }
    }
}

#[tokio::test]
async fn default_runtime_uses_implicit_empty_knowledge_dependencies() -> anyhow::Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;

    assert!(!app.runtime_options_for_test().knowledge_configured);
    assert_eq!(
        app.runtime_service_names_for_test()
            .into_iter()
            .filter(|name| *name == "knowledge")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn runtime_test_builder_preserves_explicit_knowledge_dependencies() -> anyhow::Result<()> {
    let registry = Arc::new(EmptyKnowledgeBackendRegistry);
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowKnowledgeHits),
    ));
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, Vec::new())?;

    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await?;

    assert!(app.runtime_options_for_test().knowledge_configured);
    assert_eq!(
        app.runtime_service_names_for_test()
            .into_iter()
            .filter(|name| *name == "knowledge")
            .count(),
        1
    );
    Ok(())
}
