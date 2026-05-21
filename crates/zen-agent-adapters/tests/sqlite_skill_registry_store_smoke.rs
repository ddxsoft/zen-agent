use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillFilesystemProvenance, SkillFilesystemProvenanceKind,
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};
use zen_agent_ports::SkillRegistryStorePort;

#[tokio::test]
async fn sqlite_skill_registry_store_versions_activation_and_rollback() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("skill-registry")).await?;
    let now = OffsetDateTime::now_utc();
    let entry_id = SkillRegistryEntryId(Uuid::new_v4());
    let candidate_id = SkillCandidateId(Uuid::new_v4());
    let entry = SkillRegistryEntry {
        skill_registry_entry_id: entry_id.clone(),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise implementation plans.".to_owned(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: Some(candidate_id.clone()),
        created_at: now,
        updated_at: now,
    };
    let version1 = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry_id.clone(),
        version: 1,
        source_candidate_id: Some(candidate_id),
        content_hash: "sha256:v1".to_owned(),
        context_blocks: vec![SkillContextBlock::new("Workflow", "Prefer concise plans.")],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "candidate import".to_owned(),
        filesystem_provenance: None,
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };
    let version2 = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        version: 2,
        content_hash: "sha256:v2".to_owned(),
        operator_note: "manual test second version".to_owned(),
        ..version1.clone()
    };

    store.upsert_skill_registry_entry(entry.clone()).await?;
    store.create_skill_version(version1.clone()).await?;
    store.create_skill_version(version2.clone()).await?;

    let active = store
        .set_active_skill_version(&entry_id, &version2.skill_version_id)
        .await?
        .expect("active version");
    assert_eq!(active.rollout_state, SkillVersionRolloutState::Active);

    let active_versions = store.list_active_skill_versions().await?;
    assert_eq!(active_versions.len(), 1);
    assert_eq!(
        active_versions[0].skill_version_id,
        version2.skill_version_id
    );

    store
        .mark_skill_version_rolled_back(&version2.skill_version_id, &version1.skill_version_id)
        .await?
        .expect("rolled back from version");
    let rolled_back = store
        .get_skill_version(&version2.skill_version_id)
        .await?
        .expect("version 2");
    assert_eq!(
        rolled_back.rollout_state,
        SkillVersionRolloutState::RolledBack
    );
    assert_eq!(
        rolled_back.rollback_target_version_id,
        Some(version1.skill_version_id)
    );
    assert_eq!(store.list_skill_versions(&entry_id).await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn sqlite_skill_registry_store_roundtrips_filesystem_provenance() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "skill-registry-filesystem-provenance",
    ))
    .await?;
    let now = OffsetDateTime::now_utc();
    let entry_id = SkillRegistryEntryId(Uuid::new_v4());
    let entry = SkillRegistryEntry {
        skill_registry_entry_id: entry_id.clone(),
        stable_name: "skill.package.planner".to_owned(),
        display_name: "Planner".to_owned(),
        description: "Directory-backed planning package.".to_owned(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: None,
        created_at: now,
        updated_at: now,
    };
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry_id.clone(),
        version: 1,
        source_candidate_id: None,
        content_hash: "sha256:planner-v1".to_owned(),
        context_blocks: vec![SkillContextBlock::new("Planner", "Prefer concise plans.")],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "Imported package for lifecycle review.".to_owned(),
        filesystem_provenance: Some(SkillFilesystemProvenance {
            kind: SkillFilesystemProvenanceKind::ImportedPackage,
            package_name: "planner".to_owned(),
            package_version: "1.0.0".to_owned(),
            source_package_path: Some("workspace/planner".to_owned()),
            exported_package_path: None,
            content_hash: "sha256:planner-v1".to_owned(),
            operator_note: "Imported package for lifecycle review.".to_owned(),
            recorded_at: now,
        }),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    store.upsert_skill_registry_entry(entry).await?;
    store.create_skill_version(version.clone()).await?;

    let loaded = store
        .get_skill_version(&version.skill_version_id)
        .await?
        .expect("version should exist");
    assert_eq!(loaded.filesystem_provenance, version.filesystem_provenance);
    let versions = store.list_skill_versions(&entry_id).await?;
    assert_eq!(
        versions[0].filesystem_provenance,
        version.filesystem_provenance
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
