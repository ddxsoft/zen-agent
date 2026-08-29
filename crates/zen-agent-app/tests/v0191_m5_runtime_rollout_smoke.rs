use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    FrontierDevelopmentPromotionInput, FrontierDevelopmentPromotionVerdict, FrontierRuntimeMode,
    FrontierRuntimePolicyOverride, FrontierRuntimePolicySource, FrontierRuntimeResolutionReason,
};
use zen_agent_ports::{
    WorkspaceFrontierRuntimePolicyEnvelope, WorkspaceFrontierRuntimePolicyOverrideRecord,
    WorkspaceFrontierRuntimePolicyStorePort,
};

#[derive(Clone, Copy)]
enum FaultyPolicyStoreBehavior {
    Malformed,
    Unsupported,
    ReadError,
}

struct FaultyPolicyStore {
    behavior: FaultyPolicyStoreBehavior,
}

#[async_trait]
impl WorkspaceFrontierRuntimePolicyStorePort for FaultyPolicyStore {
    async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: String,
        _override_policy: FrontierRuntimePolicyOverride,
        _rollback_owner_note: String,
        _updated_at: time::OffsetDateTime,
    ) -> Result<WorkspaceFrontierRuntimePolicyOverrideRecord> {
        Err(anyhow!("faulty test store does not support writes"))
    }

    async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceFrontierRuntimePolicyEnvelope>> {
        match self.behavior {
            FaultyPolicyStoreBehavior::Malformed => {
                Ok(Some(WorkspaceFrontierRuntimePolicyEnvelope::Malformed {
                    workspace_id: workspace_id.to_owned(),
                    policy_digest: "sha256:malformed".to_owned(),
                    reason_code: "malformed_workspace_override".to_owned(),
                }))
            }
            FaultyPolicyStoreBehavior::Unsupported => {
                Ok(Some(WorkspaceFrontierRuntimePolicyEnvelope::Malformed {
                    workspace_id: workspace_id.to_owned(),
                    policy_digest: "sha256:unsupported".to_owned(),
                    reason_code: "unsupported_workspace_override".to_owned(),
                }))
            }
            FaultyPolicyStoreBehavior::ReadError => Err(anyhow!("injected policy store failure")),
        }
    }

    async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: &str,
    ) -> Result<()> {
        Err(anyhow!("faulty test store does not support writes"))
    }
}

#[tokio::test]
async fn development_candidate_defaults_to_bounded_after_m5_promotion() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-default")
        .await?;

    assert_eq!(resolved.configured_mode, FrontierRuntimeMode::Bounded);
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Bounded);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::ReleaseDefault);
    assert!(resolved.mandatory_final_guard_enabled);
    assert!(!app.runtime_options_for_test().llm_compaction_enabled);
    Ok(())
}

#[tokio::test]
async fn runtime_resolves_explicit_workspace_bounded_canary() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app()
        .await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        "workspace-canary".to_owned(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:canary".to_owned(),
    )
    .await?;

    let canary = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-canary")
        .await?;
    let control = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-control")
        .await?;
    assert!(canary.is_explicit_workspace_canary());
    assert_eq!(control.effective_mode, FrontierRuntimeMode::Legacy);

    app.clear_workspace_frontier_runtime_policy_override("workspace-canary")
        .await?;
    assert!(app
        .get_workspace_frontier_runtime_policy_override("workspace-canary")
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn runtime_kill_switch_overrides_workspace_bounded() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_kill_switch(true)
        .build_app()
        .await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        "workspace-killed".to_owned(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:kill-switch".to_owned(),
    )
    .await?;

    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-killed")
        .await?;
    assert_eq!(resolved.configured_mode, FrontierRuntimeMode::Bounded);
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::KillSwitch);
    assert!(resolved.mandatory_final_guard_enabled);
    Ok(())
}

#[tokio::test]
async fn runtime_malformed_workspace_override_fails_closed() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_runtime_policy_store(Arc::new(FaultyPolicyStore {
            behavior: FaultyPolicyStoreBehavior::Malformed,
        }))
        .build_app()
        .await?;

    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-malformed")
        .await?;
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::FailClosed);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::MalformedWorkspaceOverride
    );
    Ok(())
}

#[tokio::test]
async fn runtime_policy_store_read_error_fails_closed() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_runtime_policy_store(Arc::new(FaultyPolicyStore {
            behavior: FaultyPolicyStoreBehavior::ReadError,
        }))
        .build_app()
        .await?;

    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-store-error")
        .await?;
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::FailClosed);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::PolicyStoreReadDegraded
    );
    Ok(())
}

#[tokio::test]
async fn runtime_unsupported_workspace_override_fails_closed() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_runtime_policy_store(Arc::new(FaultyPolicyStore {
            behavior: FaultyPolicyStoreBehavior::Unsupported,
        }))
        .build_app()
        .await?;

    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-unsupported")
        .await?;
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::FailClosed);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::UnsupportedWorkspaceOverride
    );
    Ok(())
}

#[tokio::test]
async fn runtime_kill_switch_wins_over_policy_store_read_error() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_kill_switch(true)
        .with_frontier_runtime_policy_store(Arc::new(FaultyPolicyStore {
            behavior: FaultyPolicyStoreBehavior::ReadError,
        }))
        .build_app()
        .await?;

    let resolved = app
        .resolve_frontier_runtime_policy_for_workspace("workspace-killed-store-error")
        .await?;
    assert_eq!(resolved.configured_mode, FrontierRuntimeMode::Bounded);
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::KillSwitch);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::KillSwitchEnabled
    );
    Ok(())
}

#[tokio::test]
async fn promotion_assessment_does_not_mutate_workspace_override() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        "workspace-assessment".to_owned(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Shadow,
        },
        "operator:assessment".to_owned(),
    )
    .await?;
    let before = app
        .get_workspace_frontier_runtime_policy_override("workspace-assessment")
        .await?;
    let verdict = app.assess_frontier_development_promotion(FrontierDevelopmentPromotionInput {
        focused_scoped_pass: true,
        endurance_pass: true,
        resilience_pass: true,
        rollback_pass: true,
        docs_current: true,
        owner_boundary_visible: true,
    });
    let after = app
        .get_workspace_frontier_runtime_policy_override("workspace-assessment")
        .await?;

    assert_eq!(verdict, FrontierDevelopmentPromotionVerdict::Promote);
    assert_eq!(before, after);
    Ok(())
}

#[tokio::test]
async fn runtime_snapshot_reports_sanitized_frontier_rollout_state() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Shadow)
        .with_frontier_kill_switch(true)
        .build_app()
        .await?;
    let snapshot = app.runtime_options_for_test();

    assert_eq!(
        snapshot.frontier_release_default,
        FrontierRuntimeMode::Shadow
    );
    assert!(snapshot.frontier_kill_switch);
    let encoded = format!("{snapshot:?}");
    assert!(!encoded.contains("prompt_text"));
    assert!(!encoded.contains("tool_output_payload"));
    assert!(!encoded.contains("raw_payload"));
    Ok(())
}
