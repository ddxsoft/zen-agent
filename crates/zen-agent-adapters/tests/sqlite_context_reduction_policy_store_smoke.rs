use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ContextReductionLlmCanaryOverride, ContextReductionPolicy, ContextReductionPolicyOverride,
    ContextReductionPolicyResolutionInput,
};
use zen_agent_ports::WorkspaceReductionPolicyStorePort;

#[tokio::test]
async fn workspace_override_round_trip_replace_and_clear() -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = format!("workspace-{}", Uuid::new_v4());
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    assert!(store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .is_none());

    let first = ContextReductionPolicyOverride {
        new_reduction_stages_enabled: Some(true),
        microcompact_enabled: Some(true),
        deterministic_autocompact_enabled: Some(false),
        compaction_trigger_percent: Some(60),
        hard_limit_percent: Some(90),
        max_consecutive_compaction_failures: Some(3),
        ..Default::default()
    };
    store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            first.clone(),
            "operator:test".to_owned(),
            now,
        )
        .await?;

    let loaded = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("override");
    assert_eq!(loaded.override_policy, first);
    assert_eq!(loaded.workspace_id, workspace_id);
    assert_eq!(loaded.rollback_owner_note, "operator:test");
    assert!(loaded.policy_digest.starts_with("sha256:"));

    let replacement = ContextReductionPolicyOverride {
        deterministic_autocompact_enabled: Some(true),
        ..first
    };
    store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            replacement.clone(),
            "operator:replace".to_owned(),
            now + time::Duration::seconds(1),
        )
        .await?;
    let replaced = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("replacement");
    assert_eq!(replaced.override_policy, replacement);
    assert_eq!(replaced.rollback_owner_note, "operator:replace");
    assert_ne!(loaded.policy_digest, replaced.policy_digest);

    store
        .clear_workspace_reduction_policy_override(&workspace_id)
        .await?;
    assert!(store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn workspace_override_round_trips_llm_child_and_clear() -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy-llm");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = format!("workspace-{}", Uuid::new_v4());
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    let with_tool_llm = ContextReductionPolicyOverride {
        new_reduction_stages_enabled: Some(true),
        microcompact_enabled: Some(true),
        deterministic_autocompact_enabled: Some(false),
        compaction_trigger_percent: Some(60),
        hard_limit_percent: Some(90),
        max_consecutive_compaction_failures: Some(3),
        llm: Some(ContextReductionLlmCanaryOverride {
            tool_llm_summarizer_enabled: Some(true),
            transcript_llm_autocompact_enabled: Some(false),
        }),
        planning: None,
    };
    let inserted = store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            with_tool_llm.clone(),
            "operator:llm".to_owned(),
            now,
        )
        .await?;
    let loaded = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("llm override");

    assert_eq!(loaded.override_policy, with_tool_llm);
    assert_eq!(loaded.policy_digest, inserted.policy_digest);

    let with_transcript_llm = ContextReductionPolicyOverride {
        llm: Some(ContextReductionLlmCanaryOverride {
            tool_llm_summarizer_enabled: Some(false),
            transcript_llm_autocompact_enabled: Some(true),
        }),
        ..loaded.override_policy.clone()
    };
    let replaced = store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            with_transcript_llm.clone(),
            "operator:llm-replace".to_owned(),
            now + time::Duration::seconds(1),
        )
        .await?;

    assert_eq!(replaced.override_policy, with_transcript_llm);
    assert_ne!(loaded.policy_digest, replaced.policy_digest);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('workspace_reduction_policy_overrides')",
    )
    .fetch_all(&pool)
    .await?;
    assert!(columns.contains(&"override_json".to_owned()));
    assert!(!columns
        .iter()
        .any(|name| name.contains("llm") || name.contains("summarizer") || name.contains("model")));

    let legacy_workspace_id = format!("workspace-legacy-{}", Uuid::new_v4());
    let legacy_json = r#"{
  "new_reduction_stages_enabled": true,
  "microcompact_enabled": true,
  "deterministic_autocompact_enabled": false,
  "compaction_trigger_percent": 60,
  "hard_limit_percent": 90,
  "max_consecutive_compaction_failures": 3
}"#;
    sqlx::query(
        r#"
        INSERT INTO workspace_reduction_policy_overrides (
            workspace_id,
            override_json,
            policy_digest,
            rollback_owner_note,
            updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5)
        "#,
    )
    .bind(&legacy_workspace_id)
    .bind(legacy_json)
    .bind("sha256:legacy")
    .bind("operator:legacy")
    .bind("2026-07-02T00:00:00Z")
    .execute(&pool)
    .await?;

    let legacy = store
        .get_workspace_reduction_policy_override(&legacy_workspace_id)
        .await?
        .expect("legacy override");
    assert_eq!(legacy.override_policy.llm, None);
    assert_eq!(
        legacy.override_policy.new_reduction_stages_enabled,
        Some(true)
    );

    store
        .clear_workspace_reduction_policy_override(&workspace_id)
        .await?;
    assert!(store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn m4_old_reduction_override_json_defaults_planning_controls_absent_without_rewrite(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy-old-planning");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = format!("workspace-old-planning-{}", Uuid::new_v4());
    let raw_json = r#"{"new_reduction_stages_enabled":true}"#;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        r#"
        INSERT INTO workspace_reduction_policy_overrides (
            workspace_id, override_json, policy_digest, rollback_owner_note, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5)
        "#,
    )
    .bind(&workspace_id)
    .bind(raw_json)
    .bind("sha256:old-planning")
    .bind("operator:compatibility")
    .bind("2026-08-25T00:00:00Z")
    .execute(&pool)
    .await?;

    let loaded = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("old override");
    assert_eq!(loaded.override_policy.planning, None);
    let resolved = ContextReductionPolicy::resolve(ContextReductionPolicyResolutionInput {
        release_default: ContextReductionPolicy::default(),
        workspace_override: Some(loaded.override_policy),
    });
    assert_eq!(resolved.normalization_reason, None);

    let stored: (String, String, String) = sqlx::query_as(
        "SELECT override_json, policy_digest, updated_at \
         FROM workspace_reduction_policy_overrides WHERE workspace_id = ?1",
    )
    .bind(&workspace_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(stored.0, raw_json);
    assert_eq!(stored.1, "sha256:old-planning");
    assert_eq!(stored.2, "2026-08-25T00:00:00Z");
    Ok(())
}

#[tokio::test]
async fn workspace_override_schema_excludes_llm_stage_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('workspace_reduction_policy_overrides')",
    )
    .fetch_all(&pool)
    .await?;

    assert!(columns.contains(&"workspace_id".to_owned()));
    assert!(columns.contains(&"override_json".to_owned()));
    assert!(columns.contains(&"policy_digest".to_owned()));
    assert!(!columns
        .iter()
        .any(|name| name.contains("llm") || name.contains("summarizer") || name.contains("model")));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
