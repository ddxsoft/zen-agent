use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillFilesystemProvenance, SkillFilesystemProvenanceKind,
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};

#[test]
fn skill_lifecycle_entry_validates_versioned_inactive_import_contract() {
    let now = OffsetDateTime::now_utc();
    let entry = SkillRegistryEntry {
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise implementation plans with focused validation.".to_owned(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: Some(SkillCandidateId(Uuid::new_v4())),
        created_at: now,
        updated_at: now,
    };
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry.skill_registry_entry_id.clone(),
        version: 1,
        source_candidate_id: entry.source_candidate_id.clone(),
        content_hash: "sha256:concise-planning-v1".to_owned(),
        context_blocks: vec![SkillContextBlock::new(
            "Planning workflow",
            "Prefer concise implementation plans with focused validation commands.",
        )],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "Imported from accepted M3 candidate.".to_owned(),
        filesystem_provenance: None,
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    entry.validate().expect("entry should be valid");
    version.validate().expect("version should be valid");
    assert_eq!(entry.state.as_str(), "ACTIVE");
    assert_eq!(version.rollout_state.as_str(), "INACTIVE");
}

#[test]
fn active_version_requires_context_blocks_and_hash() {
    let now = OffsetDateTime::now_utc();
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        version: 1,
        source_candidate_id: None,
        content_hash: String::new(),
        context_blocks: Vec::new(),
        rollout_state: SkillVersionRolloutState::Active,
        rollback_target_version_id: None,
        operator_note: "bad".to_owned(),
        filesystem_provenance: None,
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    assert!(version.validate().is_err());
}

#[test]
fn skill_version_accepts_imported_filesystem_provenance() {
    let now = OffsetDateTime::now_utc();
    let provenance = SkillFilesystemProvenance {
        kind: SkillFilesystemProvenanceKind::ImportedPackage,
        package_name: "planner".to_owned(),
        package_version: "1.2.3".to_owned(),
        source_package_path: Some("workspace/planner".to_owned()),
        exported_package_path: None,
        content_hash: "sha256:planner".to_owned(),
        operator_note: "Imported package for lifecycle review.".to_owned(),
        recorded_at: now,
    };
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        version: 1,
        source_candidate_id: None,
        content_hash: "sha256:planner".to_owned(),
        context_blocks: vec![SkillContextBlock::new("Planner", "Use concise planning.")],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "Imported package for lifecycle review.".to_owned(),
        filesystem_provenance: Some(provenance),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    version
        .validate()
        .expect("imported provenance should be valid");
}

#[test]
fn skill_version_rejects_invalid_filesystem_provenance() {
    let now = OffsetDateTime::now_utc();
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        version: 1,
        source_candidate_id: None,
        content_hash: "sha256:planner".to_owned(),
        context_blocks: vec![SkillContextBlock::new("Planner", "Use concise planning.")],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "Imported package for lifecycle review.".to_owned(),
        filesystem_provenance: Some(SkillFilesystemProvenance {
            kind: SkillFilesystemProvenanceKind::ExportedPackage,
            package_name: "planner".to_owned(),
            package_version: "1.2.3".to_owned(),
            source_package_path: None,
            exported_package_path: None,
            content_hash: "sha256:planner".to_owned(),
            operator_note: "Exported package for operator handoff.".to_owned(),
            recorded_at: now,
        }),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    assert!(version.validate().is_err());
}

#[test]
fn skill_lifecycle_readiness_reason_code_strings_are_stable() {
    use zen_agent_domain::SkillLifecycleReadinessReasonCode;

    assert_eq!(
        SkillLifecycleReadinessReasonCode::Ready.as_str(),
        "skill.lifecycle.ready"
    );
    assert_eq!(
        SkillLifecycleReadinessReasonCode::NoActiveVersions.as_str(),
        "skill.lifecycle.no_active_versions"
    );
    assert_eq!(
        SkillLifecycleReadinessReasonCode::RollbackAvailable.as_str(),
        "skill.lifecycle.rollback_available"
    );
    assert_eq!(
        SkillLifecycleReadinessReasonCode::ReviewNeeded.as_str(),
        "skill.lifecycle.review_needed"
    );
}
