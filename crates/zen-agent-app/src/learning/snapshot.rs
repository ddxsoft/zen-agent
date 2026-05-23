#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperienceRecordSnapshot {
    pub experience_id: String,
    pub session_id: String,
    pub task_id: String,
    pub outcome: String,
    pub extraction_status: String,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub summary: String,
    pub signals: Vec<String>,
    pub confidence: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentRouteResultSnapshot {
    pub target: String,
    pub target_id: Option<String>,
    pub status: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSnapshot {
    pub learning_intent_id: String,
    pub workspace_id: String,
    pub kind: String,
    pub proposed_content: String,
    pub confidence: u8,
    pub risk_label: String,
    pub dedupe_key: String,
    pub review_state: String,
    pub source_session_id: Option<String>,
    pub source_task_id: Option<String>,
    pub source_goal_id: Option<String>,
    pub source_links: Vec<LearningIntentSourceSnapshot>,
    pub route_result: Option<LearningIntentRouteResultSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFactSnapshot {
    pub profile_fact_id: String,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: String,
    pub scope: String,
    pub state: String,
    pub value: String,
    pub explanation: String,
    pub confidence: u8,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<String>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateContentBlockSnapshot {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSnapshot {
    pub skill_candidate_id: String,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlockSnapshot>,
    pub source_links: Vec<SkillCandidateSourceSnapshot>,
    pub risk_label: String,
    pub state: String,
    pub confidence: u8,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersionSnapshot {
    pub skill_version_id: String,
    pub version: u32,
    pub rollout_state: String,
    pub source_candidate_id: Option<String>,
    pub content_hash: String,
    pub filesystem_provenance_kind: Option<String>,
    pub filesystem_package_name: Option<String>,
    pub filesystem_package_version: Option<String>,
    pub filesystem_package_path: Option<String>,
    pub filesystem_operator_note: Option<String>,
    pub context_titles: Vec<String>,
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRegistryEntrySnapshot {
    pub skill_registry_entry_id: String,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: String,
    pub active_version_id: Option<String>,
    pub source_candidate_id: Option<String>,
    pub versions: Vec<SkillVersionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExportSnapshot {
    pub skill_registry_entry_id: String,
    pub skill_version_id: String,
    pub stable_name: String,
    pub package_dir: String,
    pub skill_md_relative_path: String,
    pub content_hash: String,
    pub operator_note: String,
    pub overwritten: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillLifecycleReadinessEntrySnapshot {
    pub skill_registry_entry_id: String,
    pub stable_name: String,
    pub state: String,
    pub active_version_id: Option<String>,
    pub active_version_count: u32,
    pub inactive_version_count: u32,
    pub rolled_back_version_count: u32,
    pub filesystem_imported_version_count: u32,
    pub rollback_capable: bool,
    pub content_hash_present: bool,
    pub latest_filesystem_provenance_kind: Option<String>,
    pub latest_effectiveness_outcome: Option<String>,
    pub reason_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillLifecycleReadinessSnapshot {
    pub candidate_proposed_count: u32,
    pub candidate_needs_review_count: u32,
    pub candidate_accepted_count: u32,
    pub candidate_rejected_count: u32,
    pub active_entry_count: u32,
    pub disabled_entry_count: u32,
    pub retired_entry_count: u32,
    pub active_version_count: u32,
    pub inactive_version_count: u32,
    pub rolled_back_version_count: u32,
    pub inactive_imported_filesystem_version_count: u32,
    pub rollback_capable_entry_count: u32,
    pub content_hash_present_count: u32,
    pub reason_codes: Vec<String>,
    pub latest_evidence: Option<String>,
    pub entries: Vec<SkillLifecycleReadinessEntrySnapshot>,
    pub evidence_json: String,
}
