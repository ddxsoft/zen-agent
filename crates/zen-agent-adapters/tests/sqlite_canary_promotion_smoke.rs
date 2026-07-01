use anyhow::Result;
use sqlx::Row;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_ports::CanaryPromotionStorePort;

#[tokio::test]
async fn canary_promotion_record_persists_slo_verdict() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("canary-promotion")).await?;
    let record = sample_record("record-1", "workspace-a", 1_700_000_000);

    store.append_canary_promotion_record(record.clone()).await?;

    let loaded = store
        .get_canary_promotion_record("record-1".to_owned())
        .await?
        .expect("record should exist");
    assert_eq!(loaded.record_id, record.record_id);
    assert_eq!(loaded.slo_verdict, zen_agent_domain::CanarySloVerdict::Pass);
    assert_eq!(loaded.pressure_improvement_x100, Some(600));
    assert_eq!(loaded.baseline_llm_attempt_count, 8);
    assert_eq!(loaded.canary_llm_attempt_count, 13);
    assert_eq!(loaded.baseline_llm_breaker_open_count, 0);
    assert_eq!(loaded.canary_llm_breaker_open_count, 0);
    assert_eq!(loaded.baseline_llm_validation_failure_count, 0);
    assert_eq!(loaded.canary_llm_validation_failure_count, 0);
    assert_eq!(loaded.baseline_llm_provider_timeout_count, 0);
    assert_eq!(loaded.canary_llm_provider_timeout_count, 0);
    assert_eq!(loaded.rollback_owner, "ops@example");
    Ok(())
}

#[tokio::test]
async fn canary_promotion_record_lists_workspace_records_newest_first() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("canary-promotion-list"))
            .await?;
    store
        .append_canary_promotion_record(sample_record("old", "workspace-a", 1_700_000_000))
        .await?;
    store
        .append_canary_promotion_record(sample_record("other", "workspace-b", 1_700_000_002))
        .await?;
    store
        .append_canary_promotion_record(sample_record("new", "workspace-a", 1_700_000_003))
        .await?;

    let records = store
        .list_canary_promotion_records_for_workspace("workspace-a".to_owned(), 20)
        .await?;

    assert_eq!(
        records
            .iter()
            .map(|record| record.record_id.as_str())
            .collect::<Vec<_>>(),
        vec!["new", "old"]
    );
    Ok(())
}

#[tokio::test]
async fn canary_promotion_record_schema_excludes_raw_payload_fields() -> Result<()> {
    let database_url = temp_sqlite_database_url("canary-promotion-schema");
    let _store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let pool = sqlx::SqlitePool::connect(&database_url).await?;

    let rows = sqlx::query("PRAGMA table_info(canary_promotion_records)")
        .fetch_all(&pool)
        .await?;
    let columns = rows
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect::<Vec<_>>();

    assert!(columns.contains(&"slo_verdict".to_owned()));
    for forbidden in [
        "raw_prompt",
        "raw_tool",
        "prompt_text",
        "output_json",
        "message_content",
        "summarizer",
        "embedding_vector",
        "query_vector",
        "secret",
        "credential",
    ] {
        assert!(
            !columns.iter().any(|column| column.contains(forbidden)),
            "schema should not contain raw payload field {forbidden}"
        );
    }
    Ok(())
}

fn sample_record(
    record_id: &str,
    workspace_id: &str,
    recorded_at_unix_secs: i64,
) -> zen_agent_domain::CanaryPromotionRecord {
    let mut baseline = sample_rollup(
        workspace_id,
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        8_000,
    );
    baseline.llm_attempt_count = 8;
    let mut canary = sample_rollup(
        workspace_id,
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        7_400,
    );
    canary.llm_attempt_count = 13;
    zen_agent_domain::CanaryPromotionRecord::assess(
        record_id.to_owned(),
        baseline,
        canary,
        "ops@example".to_owned(),
        Some("manual canary assessment".to_owned()),
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        recorded_at_unix_secs,
    )
}

fn sample_rollup(
    workspace_id: &str,
    policy_digest: &str,
    policy_source: zen_agent_domain::ContextPolicySource,
    pressure_p95_x100: u32,
) -> zen_agent_domain::ReductionMetricsRollup {
    zen_agent_domain::ReductionMetricsRollup {
        window: zen_agent_domain::ReductionMetricsWindow {
            start_unix_secs: 0,
            end_unix_secs: 60,
        },
        comparability_key: zen_agent_domain::ReductionMetricsComparabilityKey {
            workspace_id: workspace_id.to_owned(),
            policy_digest: policy_digest.to_owned(),
            policy_source,
            provider: "test".to_owned(),
            model: "model-a".to_owned(),
            effective_max_context_units: 10_000,
            invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
            sample_schema_revision: 1,
        },
        eligible_invocation_count: 50,
        apply_success_count: 50,
        noop_count: 0,
        context_exhausted_count: 0,
        compaction_disabled_count: 0,
        replay_baseline_skip_count: 0,
        degraded_reason_nonzero_count: 0,
        llm_attempt_count: 0,
        llm_breaker_open_count: 0,
        llm_validation_failure_count: 0,
        llm_provider_timeout_count: 0,
        effective_units_ratio_p95_x100: Some(pressure_p95_x100),
        insufficient_data: false,
        insufficient_data_reason: None,
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path =
        std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.display())
}
