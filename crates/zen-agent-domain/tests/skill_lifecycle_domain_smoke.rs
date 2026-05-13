use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillRegistryEntry, SkillRegistryEntryId,
    SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness, SkillVersionId,
    SkillVersionRolloutState,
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
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    assert!(version.validate().is_err());
}
