use anyhow::Result;

use crate::{
    app::services::learning::LearningService,
    learning::snapshot::{
        ExperienceRecordSnapshot, LearningIntentSnapshot, ProfileFactSnapshot,
        SkillCandidateSnapshot, SkillLifecycleReadinessSnapshot, SkillPackageExportSnapshot,
        SkillRegistryEntrySnapshot,
    },
};

#[derive(Clone, Copy)]
pub struct LearningAppService<'a> {
    service: &'a LearningService,
}

impl<'a> LearningAppService<'a> {
    pub(crate) fn new(service: &'a LearningService) -> Self {
        Self { service }
    }

    pub async fn record_explicit_skill_feedback(
        &self,
        request: crate::ExplicitSkillFeedbackRequest,
    ) -> Result<zen_agent_ports::ApplySkillFeedbackSignalResult, crate::ExplicitSkillFeedbackError>
    {
        self.service.record_explicit_skill_feedback(request).await
    }

    pub async fn get_skill_effectiveness_feedback(
        &self,
        request: crate::GetSkillEffectivenessFeedbackRequest,
    ) -> Result<
        zen_agent_domain::SkillEffectivenessFeedbackSnapshot,
        crate::SkillEffectivenessFeedbackReadError,
    > {
        self.service.get_skill_effectiveness_feedback(request).await
    }

    pub fn inspect_skill_feedback_diagnostics(&self) -> Vec<crate::SkillFeedbackDiagnostic> {
        self.service.inspect_skill_feedback_diagnostics()
    }

    pub async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> Result<Option<ExperienceRecordSnapshot>> {
        self.service.get_experience_record_for_task(task_id).await
    }

    pub async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<ExperienceRecordSnapshot>> {
        self.service
            .list_experience_records_for_session(session_id, limit)
            .await
    }

    pub async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<LearningIntentSnapshot>> {
        self.service
            .list_learning_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.service.get_learning_intent(learning_intent_id).await
    }

    pub async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.service
            .review_learning_intent(learning_intent_id, decision, reviewed_by, review_note)
            .await
    }

    pub async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.service
            .route_learning_intent(learning_intent_id, operator_id, route_note)
            .await
    }

    pub async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        self.service.list_profile_facts(state, limit).await
    }

    pub async fn list_profile_facts_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        self.service
            .list_profile_facts_for_owner(owner_id, state, limit)
            .await
    }

    pub async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.service.get_profile_fact(profile_fact_id).await
    }

    pub async fn get_profile_fact_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.service
            .get_profile_fact_for_owner(owner_id, profile_fact_id)
            .await
    }

    pub async fn explain_profile_fact(&self, profile_fact_id: String) -> Result<Option<String>> {
        self.service.explain_profile_fact(profile_fact_id).await
    }

    pub async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.service
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    pub async fn disable_profile_fact_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.service
            .disable_profile_fact_for_owner(owner_id, profile_fact_id, reason)
            .await
    }

    pub async fn reset_profile_facts(&self) -> Result<u64> {
        self.service.reset_profile_facts().await
    }

    pub async fn reset_profile_facts_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
    ) -> Result<u64> {
        self.service.reset_profile_facts_for_owner(owner_id).await
    }

    pub async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>> {
        self.service.list_skill_candidates(state, limit).await
    }

    pub async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.service.get_skill_candidate(skill_candidate_id).await
    }

    pub async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.service
            .accept_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.service
            .reject_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.service
            .archive_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .import_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .import_filesystem_skill_package(skill_name, operator_note)
            .await
    }

    pub async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>> {
        self.service.list_skill_registry_entries(state, limit).await
    }

    pub async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .get_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .activate_skill_version(skill_registry_entry_id, skill_version_id)
            .await
    }

    pub async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .disable_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .retire_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.service
            .rollback_skill_registry_entry(skill_registry_entry_id, target_skill_version_id)
            .await
    }

    pub async fn export_active_skill_version(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> Result<Option<SkillPackageExportSnapshot>> {
        self.service
            .export_active_skill_version(
                skill_registry_entry_id,
                target_package_dir,
                overwrite,
                operator_note,
            )
            .await
    }

    pub async fn inspect_skill_lifecycle_readiness(
        &self,
    ) -> Result<SkillLifecycleReadinessSnapshot> {
        self.service.inspect_skill_lifecycle_readiness().await
    }
}
