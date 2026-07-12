use anyhow::{bail, Result};
use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::ValidatedSkillFeedbackSignal;
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SKILL_FEEDBACK_IDEMPOTENCY_WINDOW,
};

#[derive(Debug)]
struct FakeSkillEffectivenessFeedbackStore;

#[async_trait]
impl SkillEffectivenessFeedbackStorePort for FakeSkillEffectivenessFeedbackStore {
    async fn apply_skill_feedback_signal(
        &self,
        _signal: ValidatedSkillFeedbackSignal,
    ) -> Result<ApplySkillFeedbackSignalResult> {
        bail!("fake store does not apply signals")
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        _query: SkillEffectivenessFeedbackQuery,
    ) -> Result<Option<zen_agent_domain::SkillEffectivenessFeedbackSnapshot>> {
        Ok(None)
    }
}

#[test]
fn replay_window_is_explicit_and_bounded() {
    assert_eq!(SKILL_FEEDBACK_IDEMPOTENCY_WINDOW, 1024);
}

#[tokio::test]
async fn store_port_is_object_safe_and_query_is_focused() -> Result<()> {
    let store: Arc<dyn SkillEffectivenessFeedbackStorePort> =
        Arc::new(FakeSkillEffectivenessFeedbackStore);
    let result = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace-main".to_owned(),
            stable_skill_name: "skill.planner".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert!(result.is_none());
    Ok(())
}

#[test]
fn store_port_contract_excludes_raw_interaction_payloads() {
    let source = include_str!("../src/skill_effectiveness_feedback_store.rs").to_ascii_lowercase();
    for forbidden in [
        "prompt",
        "transcript",
        "assistant_response",
        "tool_output",
        "metadata_json",
        "serde_json::value",
    ] {
        assert!(!source.contains(forbidden), "forbidden token: {forbidden}");
    }
}
