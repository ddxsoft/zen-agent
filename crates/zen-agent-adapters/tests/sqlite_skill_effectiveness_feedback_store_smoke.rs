use anyhow::Result;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SkillContextBlock, SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState,
    SkillVersion, SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};
use zen_agent_ports::SkillRegistryStorePort;

#[tokio::test]
async fn schema_creates_four_feedback_tables_without_private_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;

    let feedback_tables = sqlx::query(
        r#"
        SELECT name FROM sqlite_master
        WHERE type = 'table' AND name LIKE 'skill_effectiveness_%'
        ORDER BY name
        "#,
    )
    .fetch_all(&pool)
    .await?
    .into_iter()
    .map(|row| row.get::<String, _>("name"))
    .collect::<Vec<_>>();

    assert_eq!(
        feedback_tables,
        vec![
            "skill_effectiveness_aggregates".to_owned(),
            "skill_effectiveness_evidence".to_owned(),
            "skill_effectiveness_idempotency_keys".to_owned(),
            "skill_effectiveness_reason_counts".to_owned(),
        ]
    );

    let mut all_column_names = Vec::new();
    for table in &feedback_tables {
        let pragma = format!("PRAGMA table_info({table})");
        let columns = sqlx::query(&pragma).fetch_all(&pool).await?;
        all_column_names.extend(
            columns
                .into_iter()
                .map(|row| row.get::<String, _>("name")),
        );
    }

    assert!(!all_column_names.iter().any(|name| matches!(
        name.as_str(),
        "prompt"
            | "transcript"
            | "assistant_response"
            | "tool_input"
            | "tool_output"
            | "path"
            | "secret"
            | "note"
            | "metadata_json"
    )));
    Ok(())
}

#[tokio::test]
async fn schema_reapplication_preserves_legacy_skill_version_effectiveness() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-legacy");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let entry_id = SkillRegistryEntryId(Uuid::new_v4());
    let version_id = SkillVersionId(Uuid::new_v4());
    let expected_effectiveness = SkillVersionEffectiveness {
        usage_count: 9,
        successful_usage_count: 5,
        failed_usage_count: 3,
        operator_correction_count: 1,
        latest_outcome: Some("operator-reviewed".to_owned()),
    };

    store
        .upsert_skill_registry_entry(SkillRegistryEntry {
            skill_registry_entry_id: entry_id.clone(),
            stable_name: "skill.feedback.legacy-preservation".to_owned(),
            display_name: "Legacy preservation".to_owned(),
            description: "Preserves legacy effectiveness counters.".to_owned(),
            state: SkillRegistryEntryState::Active,
            active_version_id: None,
            source_candidate_id: None,
            created_at: now,
            updated_at: now,
        })
        .await?;
    store
        .create_skill_version(SkillVersion {
            skill_version_id: version_id.clone(),
            skill_registry_entry_id: entry_id,
            version: 1,
            source_candidate_id: None,
            content_hash: "sha256:legacy-preservation-v1".to_owned(),
            context_blocks: vec![SkillContextBlock::new(
                "Legacy",
                "Keep lifecycle effectiveness data unchanged.",
            )],
            rollout_state: SkillVersionRolloutState::Inactive,
            rollback_target_version_id: None,
            operator_note: "legacy effectiveness seed".to_owned(),
            filesystem_provenance: None,
            effectiveness: expected_effectiveness.clone(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_skill_version(&version_id)
        .await?
        .expect("seeded skill version");
    assert_eq!(loaded.effectiveness, expected_effectiveness);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
