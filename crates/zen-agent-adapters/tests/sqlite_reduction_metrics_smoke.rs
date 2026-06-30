use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_ports::ReductionMetricsStorePort;

#[tokio::test]
async fn reduction_metrics_samples_round_trip_and_rollup() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("reduction-metrics")).await?;

    let key = sample_key(
        "workspace-a",
        zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
    );
    for index in 0..50 {
        store
            .append_reduction_invocation_metric_sample(sample_metric(&key, index))
            .await?;
    }

    let rollup = store
        .get_reduction_metrics_rollup(
            key.clone(),
            zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 100,
            },
        )
        .await?;

    assert_eq!(rollup.eligible_invocation_count, 50);
    assert_eq!(rollup.comparability_key, key);
    assert!(!rollup.insufficient_data);
    assert!(format!("{rollup:?}").contains("workspace-a"));
    assert!(!format!("{rollup:?}").contains("raw prompt sentinel"));
    Ok(())
}

#[tokio::test]
async fn reduction_metrics_rollup_marks_incomparable_windows_insufficient_data() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "reduction-metrics-incomparable",
    ))
    .await?;
    let baseline = sample_key(
        "workspace-a",
        zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
    );
    let mut canary = baseline.clone();
    canary.policy_source = zen_agent_domain::ContextPolicySource::WorkspaceOverride;
    canary.policy_digest = "sha256:canary".to_owned();

    for index in 0..50 {
        store
            .append_reduction_invocation_metric_sample(sample_metric(&baseline, index))
            .await?;
    }

    let rollup = store
        .get_reduction_metrics_rollup(
            canary,
            zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 100,
            },
        )
        .await?;

    assert_eq!(rollup.eligible_invocation_count, 0);
    assert!(rollup.insufficient_data);
    assert_eq!(
        rollup.insufficient_data_reason.as_deref(),
        Some("eligible_count_below_50")
    );
    Ok(())
}

fn sample_key(
    workspace_id: &str,
    invocation_kind: zen_agent_domain::ReductionInvocationKind,
) -> zen_agent_domain::ReductionMetricsComparabilityKey {
    zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: workspace_id.to_owned(),
        policy_digest: "sha256:policy".to_owned(),
        policy_source: zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 8_000,
        invocation_kind,
        sample_schema_revision: 1,
    }
}

fn sample_metric(
    key: &zen_agent_domain::ReductionMetricsComparabilityKey,
    index: i64,
) -> zen_agent_domain::ReductionInvocationMetricSample {
    zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: format!("sample-{index}"),
        task_id: Some(format!("task-{index}")),
        session_id: format!("session-{index}"),
        comparability_key: key.clone(),
        effective_units_before: 7_200,
        effective_units_after: 4_100,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::InPlaceMutate,
        reduction_outcome: "applied".to_owned(),
        reduction_stage: "microcompact".to_owned(),
        context_exhausted: false,
        compaction_disabled: false,
        replay_baseline_skipped: false,
        degraded_reason: None,
        recorded_at_unix_secs: index,
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path =
        std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.display())
}
