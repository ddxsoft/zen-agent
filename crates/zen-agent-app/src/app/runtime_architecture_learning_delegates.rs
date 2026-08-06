#[allow(dead_code)] // learning operator façade retained for grpc/tui + architecture smoke
impl RuntimeArchitecture {
    pub(crate) async fn record_explicit_skill_feedback(
        &self,
        request: crate::ExplicitSkillFeedbackRequest,
    ) -> Result<
        zen_agent_ports::ApplySkillFeedbackSignalResult,
        crate::ExplicitSkillFeedbackError,
    > {
        self.services
            .learning
            .record_explicit_skill_feedback(request)
            .await
    }

    pub(crate) fn inspect_skill_feedback_diagnostics(
        &self,
    ) -> Vec<crate::SkillFeedbackDiagnostic> {
        self.services.learning.inspect_skill_feedback_diagnostics()
    }

    pub(crate) async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::ExperienceRecordSnapshot>> {
        self.services
            .learning
            .get_experience_record_for_task(task_id)
            .await
    }

    pub(crate) async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::learning::snapshot::ExperienceRecordSnapshot>> {
        self.services
            .learning
            .list_experience_records_for_session(session_id, limit)
            .await
    }

    pub(crate) async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::learning::snapshot::LearningIntentSnapshot>> {
        self.services
            .learning
            .list_learning_intents(workspace_id, state, limit)
            .await
    }

    pub(crate) async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::LearningIntentSnapshot>> {
        self.services
            .learning
            .get_learning_intent(learning_intent_id)
            .await
    }

    pub(crate) async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::LearningIntentSnapshot>> {
        self.services
            .learning
            .review_learning_intent(learning_intent_id, decision, reviewed_by, review_note)
            .await
    }

    pub(crate) async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::LearningIntentSnapshot>> {
        self.services
            .learning
            .route_learning_intent(learning_intent_id, operator_id, route_note)
            .await
    }

    pub(crate) async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::learning::snapshot::ProfileFactSnapshot>> {
        self.services.learning.list_profile_facts(state, limit).await
    }

    pub(crate) async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::ProfileFactSnapshot>> {
        self.services
            .learning
            .get_profile_fact(profile_fact_id)
            .await
    }

    pub(crate) async fn explain_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> anyhow::Result<Option<String>> {
        self.services
            .learning
            .explain_profile_fact(profile_fact_id)
            .await
    }

    pub(crate) async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::ProfileFactSnapshot>> {
        self.services
            .learning
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    pub(crate) async fn reset_profile_facts(&self) -> anyhow::Result<u64> {
        self.services.learning.reset_profile_facts().await
    }

    pub(crate) async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::learning::snapshot::SkillCandidateSnapshot>> {
        self.services
            .learning
            .list_skill_candidates(state, limit)
            .await
    }

    pub(crate) async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillCandidateSnapshot>> {
        self.services
            .learning
            .get_skill_candidate(skill_candidate_id)
            .await
    }

    pub(crate) async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillCandidateSnapshot>> {
        self.services
            .learning
            .accept_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub(crate) async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillCandidateSnapshot>> {
        self.services
            .learning
            .reject_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub(crate) async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillCandidateSnapshot>> {
        self.services
            .learning
            .archive_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub(crate) async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .import_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub(crate) async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .import_filesystem_skill_package(skill_name, operator_note)
            .await
    }

    pub(crate) async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .list_skill_registry_entries(state, limit)
            .await
    }

    pub(crate) async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .get_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub(crate) async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .activate_skill_version(skill_registry_entry_id, skill_version_id)
            .await
    }

    pub(crate) async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .disable_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub(crate) async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .retire_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub(crate) async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillRegistryEntrySnapshot>> {
        self.services
            .learning
            .rollback_skill_registry_entry(skill_registry_entry_id, target_skill_version_id)
            .await
    }

    pub(crate) async fn export_active_skill_version(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> anyhow::Result<Option<crate::learning::snapshot::SkillPackageExportSnapshot>> {
        self.services
            .learning
            .export_active_skill_version(
                skill_registry_entry_id,
                target_package_dir,
                overwrite,
                operator_note,
            )
            .await
    }

    pub(crate) async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    pub(crate) async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .link_experience_to_goal_memory(goal_id, experience_id, source_description)
            .await
    }

    pub(crate) async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    pub(crate) async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    pub(crate) async fn project_terminal_experience_for_task(
        &self,
        task: &zen_agent_domain::TaskRecord,
    ) -> anyhow::Result<()> {
        self.services
            .learning
            .project_terminal_experience_for_task(task)
            .await
    }

    pub(crate) async fn observe_terminal_task(
        &self,
        task: &zen_agent_domain::TaskRecord,
    ) -> anyhow::Result<()> {
        self.services.learning.observe_terminal_task(task).await
    }
}
