use anyhow::Result;
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, GatewayBindingStorePort, LearningIntentStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    learning::snapshot::{
        ExperienceRecordSnapshot, LearningIntentSnapshot, ProfileFactSnapshot,
        SkillCandidateSnapshot, SkillLifecycleReadinessSnapshot, SkillPackageExportSnapshot,
        SkillRegistryEntrySnapshot,
    },
    learning::workflow::skill_registry::build_skill_lifecycle_readiness_snapshot_from_snapshots,
    session_runtime::SessionRuntimeAppService,
};

#[derive(Clone, Copy)]
pub struct LearningAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    runtime: &'a SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    LearningAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn new(
        runtime: &'a SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self {
        Self { runtime }
    }

    pub async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> Result<Option<ExperienceRecordSnapshot>> {
        self.runtime.get_experience_record_for_task(task_id).await
    }

    pub async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<ExperienceRecordSnapshot>> {
        self.runtime
            .list_experience_records_for_session(session_id, limit)
            .await
    }

    pub async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<LearningIntentSnapshot>> {
        self.runtime
            .list_learning_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime.get_learning_intent(learning_intent_id).await
    }

    pub async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime
            .review_learning_intent(learning_intent_id, decision, reviewed_by, review_note)
            .await
    }

    pub async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime
            .route_learning_intent(learning_intent_id, operator_id, route_note)
            .await
    }

    pub async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        self.runtime.list_profile_facts(state, limit).await
    }

    pub async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.runtime.get_profile_fact(profile_fact_id).await
    }

    pub async fn explain_profile_fact(&self, profile_fact_id: String) -> Result<Option<String>> {
        self.runtime.explain_profile_fact(profile_fact_id).await
    }

    pub async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.runtime
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    pub async fn reset_profile_facts(&self) -> Result<u64> {
        self.runtime.reset_profile_facts().await
    }

    pub async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>> {
        self.runtime.list_skill_candidates(state, limit).await
    }

    pub async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime.get_skill_candidate(skill_candidate_id).await
    }

    pub async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime
            .accept_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime
            .reject_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime
            .archive_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .import_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .import_filesystem_skill_package(skill_name, operator_note)
            .await
    }

    pub async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>> {
        self.runtime.list_skill_registry_entries(state, limit).await
    }

    pub async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .get_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .activate_skill_version(skill_registry_entry_id, skill_version_id)
            .await
    }

    pub async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .disable_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
            .retire_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime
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
        self.runtime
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
        let candidates = self.runtime.list_skill_candidates(None, 500).await?;
        let entries = self.runtime.list_skill_registry_entries(None, 500).await?;
        Ok(build_skill_lifecycle_readiness_snapshot_from_snapshots(
            candidates, entries,
        ))
    }
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn learning(
        &self,
    ) -> LearningAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        LearningAppService::new(self)
    }
}
